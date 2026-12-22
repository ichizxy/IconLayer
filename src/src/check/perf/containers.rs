//! Opt-in, non-input desktop. From the project root in PowerShell:
//! $env:ICON_LAYER_SHELF_FRAMES='1'
//! cargo test --manifest-path src/Cargo.toml --target-dir target --offline --locked -j3 check::perf::containers::layered_motion -- --exact --nocapture --test-threads=1
//! Timings end at successful UpdateLayeredWindow, not DWM presentation.
//! Measure-Motion.ps1 also offers a single-work-area layout ("adaptive").
mod glass;
mod reopen;

use super::{
    AppResult, Bound, File, Probe, fixture, fs,
    measure::{Event, event, pump_timer, wait},
    process,
};
use crate::{
    check::center,
    model::{
        Point, Rect,
        board::{HintKind, PanelFrame},
    },
    pixels::{Image, over},
    screens,
    shelf::{Layout, PanelId, Placement, Workspace},
    shell::Kind,
    window::{
        Window,
        metrics::{Frame, frame, us},
    },
};
use std::{
    fmt::Write,
    path::Path,
    time::{Duration, Instant},
};
use windows::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
    Input::KeyboardAndMouse::GetCapture,
    WindowsAndMessaging::*,
};

const COUNT: usize = 91;
const FRAME_TIMER: usize = 0x5348; // window::containers::FRAME_TIMER

#[derive(Clone, Copy)]
enum Study {
    Motion,
    Glass,
    Reopen,
}

#[test]
fn layered_motion() -> AppResult<()> {
    let adaptive = match std::env::var("ICON_LAYER_SHELF_FRAMES").as_deref() {
        Ok("1") => false,
        Ok("adaptive") => true,
        _ => return Ok(()),
    };
    fixture::project_target()?;
    process::private_test(|| exercise(adaptive, Study::Motion))
}

fn samples(root: &Path, count: usize) -> AppResult<Vec<File>> {
    let mut pins = vec![Bound::directory(root)?.lock_directory()?];
    for folder in ["primary", "public"] {
        let path = root.join(folder);
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        pins.push(Bound::directory(&path)?.lock_directory()?);
    }
    for id in 0..count {
        let dir = root.join(if id % 2 == 0 { "primary" } else { "public" });
        match id % 6 {
            0 => fs::create_dir(dir.join(format!("{id:02} 项目"))),
            1 | 4 => {
                let file = File::create_new(dir.join(format!("{id:02} 风景.png")))
                    .map_err(|e| e.to_string())?;
                fixture::landscape([2, 6, 8][id / 3 % 3]).write(file)?;
                Ok(())
            }
            _ => std::io::Write::write_all(
                &mut File::create_new(dir.join(format!("{id:02} 随笔.txt")))
                    .map_err(|e| e.to_string())?,
                b"Shelf motion fixture",
            ),
        }
        .map_err(|e| e.to_string())?;
    }
    Ok(pins)
}

fn install(
    p: &Probe,
    adaptive: bool,
    count: usize,
    design: ui_core::Design,
) -> AppResult<([PanelId; 3], Point)> {
    let layout = screens::Layout::physical()?;
    let monitors = &layout.monitors;
    let mut s = p.window.state.borrow_mut();
    let size = (s.canvas.dib.w, s.canvas.dib.h);
    println!("surface={size:?}, items={}", s.items().len());
    verify!(s.items().len() == count);
    let bounds = s.canvas.bounds;
    let (screen, [a, b, d], y, blank) = if adaptive {
        // Keep both grids, the bottom Dock and a blank strip on one display.
        // Reserve >= 450 DIP of travel so the first of 100 moves starts a drag.
        let (i, width, work) = monitors
            .iter()
            .enumerate()
            .find_map(|(i, m)| {
                let work = m.work;
                let dip = |pixels: i32| pixels * 96 / m.dpi.max(1) as i32;
                let width = dip(work.right - work.left);
                (width >= 864 && dip(work.bottom - work.top) >= 480).then_some((i, width, work))
            })
            .ok_or("Adaptive motion requires one work area of at least 864 x 480 DIP")?;
        if size.0 > i16::MAX.into() || size.1 > i16::MAX.into() {
            return Err("Virtual desktop exceeds signed mouse coordinates".into());
        }
        let blank = Point {
            x: work.right - 64,
            y: work.top + 12,
        };
        (i, [16, width - 396, (width - 720) / 2], 36, blank)
    } else {
        verify!(size == (5120, 1440) && s.items().len() == COUNT);
        verify!(
            monitors.len() == 2
                && monitors
                    .iter()
                    .enumerate()
                    .all(|(i, m)| m.dpi == 144 && m.work.left == i as i32 * 2560)
        );
        verify!(bounds.left == 0 && bounds.top == 0);
        let blank = Point {
            x: bounds.right - 64,
            y: bounds.top + 64,
        };
        (1, [936, 570, 400], 165, blank)
    };
    println!(
        "monitors={} target_dpi={}",
        monitors.len(),
        monitors[screen].dpi
    );
    let mut ws = Workspace::default();
    let mut add = |name: &str, screen: usize, x, range: std::ops::Range<usize>, shape| {
        let (width, height) = if shape == Layout::Dock {
            (720, 94)
        } else {
            (380, 310)
        };
        let id = ws.create(
            shape,
            name,
            Placement {
                screen: monitors[screen].id.clone(),
                x,
                y,
                width,
                height,
            },
        )?;
        let tab = ws.panel(id).unwrap().active;
        ws.move_items(
            s.desktop.layout_items(),
            &range.collect::<Vec<_>>(),
            Some(tab),
            0,
        )?;
        Ok::<_, String>(id)
    };
    let ids = [
        add(
            "灵感",
            if adaptive { screen } else { 0 },
            a,
            0..12,
            Layout::Grid,
        )?,
        add("工作", screen, b, 12..24, Layout::Grid)?,
        add("常用", screen, d, 24..34, Layout::Dock)?,
    ];
    s.install_test_shelf(p.dir, ws, true)?;
    s.desktop.board.set_design(design);
    s.desktop.sync_board();
    verify!(s.desktop.board.design() == design);
    println!("design={:?}", s.desktop.board.design());
    Ok((ids, blank))
}

fn panel(p: &Probe, id: PanelId) -> PanelFrame {
    p.window
        .state
        .borrow()
        .desktop
        .board
        .frames()
        .iter()
        .find(|f| f.id == id)
        .unwrap()
        .clone()
}

fn capture(p: &Probe, name: &str, region: Rect) -> AppResult<()> {
    // Read the very DIB submitted by Surface::paint; no desktop capture.
    let mut s = p.window.state.borrow_mut();
    let f = frame()?;
    verify!(f.generation == s.sync_status().0 && f.bitmap == s.canvas.dib.bitmap.0 as usize);
    let origin = s.canvas.bounds;
    let dib = &mut s.canvas.dib;
    let (l, t) = (
        (region.left - origin.left - 36).max(0),
        (region.top - origin.top - 36).max(0),
    );
    let (r, b) = (
        (region.right - origin.left + 36).min(dib.w),
        (region.bottom - origin.top + 36).min(dib.h),
    );
    let stride = dib.w as usize;
    let bits = dib.pixels();
    let mut data = Vec::with_capacity(((r - l) * (b - t)) as usize);
    for y in t..b {
        let row = &bits[y as usize * stride..];
        data.extend_from_slice(&row[l as usize..r as usize]);
    }
    verify!(data.iter().any(|&v| v >> 24 > 128));
    for pixel in &mut data {
        *pixel = over(0xff204b68, *pixel);
    }
    println!("{name}.png frame={} origin=({l},{t})", f.id);
    Image {
        w: r - l,
        h: b - t,
        data,
    }
    .write(File::create_new(p.dir.join(format!("{name}.png"))).map_err(|e| e.to_string())?)
}

struct Trace {
    origin: Instant,
    rows: String,
    wakes: [usize; 2],
}

// The physical cursor can never be over a non-input desktop. Win32
// immediately queues a leave in response to TrackMouseEvent. Keep our
// own hover alive until the next scripted move or explicit leave.
fn move_pointer(p: &Probe, at: Point) -> bool {
    p.mouse(WM_MOUSEMOVE, at, 0);
    unsafe {
        PeekMessageW(
            &mut MSG::default(),
            Some(p.window.hwnd),
            WM_MOUSELEAVE,
            WM_MOUSELEAVE,
            PM_REMOVE,
        )
    }
    .as_bool()
}

impl Trace {
    fn hover(&mut self, p: &Probe, scene: &str, run: usize, at: Point) -> AppResult<()> {
        let start = Instant::now();
        let left = move_pointer(p, at);
        let f = wait(p, 1, |f| f.draw >= start)?;
        writeln!(
            self.rows,
            "{scene},{run},send,{},{},{},,{},{},{}",
            f.id,
            us(f.at - self.origin),
            us(f.at - start),
            us(f.draw - start),
            us(f.submit - f.draw),
            us(f.at - f.submit)
        )
        .unwrap();
        println!("{scene}/{run}: immediate_non_input_leave={left}");
        Ok(())
    }

    fn input(
        &mut self,
        p: &Probe,
        scene: &str,
        run: usize,
        msg: u32,
        at: Point,
        flags: usize,
    ) -> AppResult<Event> {
        let origin = p.window.state.borrow().canvas.bounds;
        let packed = (at.x - origin.left) | ((at.y - origin.top) << 16);
        let e = event(p, msg, flags, packed as isize)?;
        let [total, queue, pre, draw, ulw] = e.us;
        writeln!(
            self.rows,
            "{scene},{run},input,{},{},{total},{queue},{pre},{draw},{ulw}",
            e.frame.id,
            us(e.frame.at - self.origin)
        )
        .unwrap();
        Ok(e)
    }

    // Pump the real queue for a fixed wall-time window. Record even timer
    // wakes without a subsequent paint (e.g. a subpixel animation tail).
    fn observe(&mut self, p: &Probe, scene: &str, run: usize, ms: u64) -> AppResult<usize> {
        let deadline = Instant::now() + Duration::from_millis(ms);
        self.observe_until(p, scene, run, deadline, |_| {})
    }

    fn observe_until(
        &mut self,
        p: &Probe,
        scene: &str,
        run: usize,
        deadline: Instant,
        mut submitted: impl FnMut(Frame),
    ) -> AppResult<usize> {
        let mut last = frame()?;
        let mut pending = None;
        let mut ticks = 0;
        while Instant::now() < deadline {
            if let Some((FRAME_TIMER, message, at)) = pump_timer(p, deadline)? {
                self.wakes[usize::from(message == WM_TIMER)] += 1;
                ticks += 1;
                pending = Some(at);
                writeln!(
                    self.rows,
                    "{scene},{run},tick,,{},,,,,",
                    us(at - self.origin)
                )
                .unwrap();
            }
            let f = frame()?;
            if f.id == last.id {
                continue;
            }
            verify!(f.id == last.id + 1);
            submitted(f);
            let (source, start) = match pending.take() {
                Some(at) if at <= f.draw => ("timer", at),
                _ => ("other", f.draw),
            };
            writeln!(
                self.rows,
                "{scene},{run},{source},{},{},{},,{},{},{}",
                f.id,
                us(f.at - self.origin),
                us(f.at - start),
                us(f.draw - start),
                us(f.submit - f.draw),
                us(f.at - f.submit)
            )
            .unwrap();
            last = f;
        }
        Ok(ticks)
    }

    fn settle(&mut self, p: &Probe, scene: &str, run: usize) -> AppResult<()> {
        if self.observe(p, scene, run, 300)? == 0 {
            return Err(format!("{scene}/{run}: no animation timer observed"));
        }
        verify!(!p.window.state.borrow().desktop.board.animating());
        Ok(())
    }
}

fn drag(
    p: &Probe,
    trace: &mut Trace,
    source: PanelId,
    target: PanelId,
    adaptive: bool,
) -> AppResult<()> {
    let a = panel(p, source);
    let from = center(a.grip);
    let to = center(panel(p, target).grip);
    p.mouse(WM_LBUTTONDOWN, from, 1);
    verify!(unsafe { GetCapture() } == p.window.hwnd);
    for i in 1..=100 {
        let at = Point {
            x: from.x + (to.x - from.x) * i / 100,
            y: from.y,
        };
        trace.input(p, "drag", 0, WM_MOUSEMOVE, at, 1)?;
        let r = panel(p, source).bounds;
        verify!(r.left - a.bounds.left == at.x - from.x && r.top == a.bounds.top);
        if i == 44 && !adaptive {
            verify!(r.left < 2560 && r.right > 2560);
            capture(p, "seam", r)?;
        }
    }
    verify!(
        p.window
            .state
            .borrow()
            .desktop
            .board
            .hint()
            .is_some_and(|h| h.kind == HintKind::Merge)
    );
    trace.input(p, "merge", 0, WM_LBUTTONUP, to, 0)?;
    verify!(unsafe { GetCapture() } != p.window.hwnd);
    trace.settle(p, "merge", 0)?;
    verify!(p.window.state.borrow().desktop.board.frames().len() == 2);
    let joined = panel(p, target);
    verify!(joined.tabs.len() == 2 && joined.slots.len() == 12);
    capture(p, "tabs", joined.bounds)
}

fn pages(p: &Probe, trace: &mut Trace, id: PanelId) -> AppResult<()> {
    for run in 0..6 {
        let f = panel(p, id);
        let tab = f.tabs.iter().find(|t| t.id != f.active).unwrap();
        let point = center(tab.bounds);
        p.mouse(WM_LBUTTONDOWN, point, 1);
        trace.input(p, "page", run, WM_LBUTTONUP, point, 0)?;
        trace.settle(p, "page", run)?;
        let next = panel(p, id);
        verify!(
            next.active == tab.id && next.slots.len() == 12 && next.slots[0].id != f.slots[0].id
        );
    }
    for run in 0..6 {
        let f = panel(p, id);
        let scene = if f.collapsed { "open" } else { "fold" };
        let point = center(f.fold.unwrap());
        p.mouse(WM_LBUTTONDOWN, point, 1);
        trace.input(p, scene, run, WM_LBUTTONUP, point, 0)?;
        trace.settle(p, scene, run)?;
        let next = panel(p, id);
        verify!(next.collapsed != f.collapsed && next.collapsed == next.slots.is_empty());
        if run == 0 {
            capture(p, "fold", next.bounds)?;
        }
    }
    Ok(())
}

fn widths(p: &Probe, id: PanelId) -> Vec<i32> {
    panel(p, id)
        .slots
        .iter()
        .map(|s| s.icon.right - s.icon.left)
        .collect()
}

fn dock(p: &Probe, trace: &mut Trace, id: PanelId) -> AppResult<()> {
    let rest = panel(p, id);
    verify!(rest.slots.len() == 10);
    let sizes = || widths(p, id);
    let base = sizes();
    for (run, index) in [1, 4, 8, 3, 6].into_iter().enumerate() {
        let at = center(rest.slots[index].icon);
        trace.hover(p, "dock", run, at)?;
        trace.settle(p, "dock", run)?;
        let now = sizes();
        verify!(
            now[index] > base[index]
                && now[index - 1] > base[index - 1]
                && now[index + 1] > base[index + 1]
        );
    }
    capture(p, "dock", panel(p, id).bounds)?;
    let before = sizes();
    trace.hover(p, "reverse", 0, center(rest.slots[1].icon))?;
    verify!(trace.observe(p, "reverse", 0, 35)? > 0);
    let mid = sizes();
    verify!(p.window.state.borrow().desktop.board.animating() && mid[1] > before[1]);
    trace.hover(p, "reverse", 1, center(rest.slots[6].icon))?;
    let takeover = sizes();
    verify!(mid == takeover);
    trace.settle(p, "reverse", 1)?;
    let end = sizes();
    println!("dock widths before={before:?}, mid={mid:?}, takeover={takeover:?}, after={end:?}");
    verify!(end == before);
    p.send(WM_MOUSELEAVE, 0, 0);
    trace.settle(p, "leave", 0)?;
    verify!(sizes() == base);
    Ok(())
}

fn exercise(adaptive: bool, study: Study) -> AppResult<()> {
    // libtest does not run main's DPI initialization. This STA belongs to
    // the isolated child only; no thread or process settings of the caller.
    let prior = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    verify!(!prior.0.is_null());
    let root = fixture::fresh_dir(match study {
        Study::Motion => "sync-shelf-frames",
        Study::Glass => "sync-motion-glass",
        Study::Reopen => "sync-motion-reopen",
    })?;
    println!("fixture={}", fixture::evidence(&root));
    // All 34 panel items; omit only the reference layout's loose desktop items.
    let count = if adaptive { 34 } else { COUNT };
    let _pins = samples(&root, count)?;
    let p = Probe {
        window: Window::check_layer(&root.join("primary"), &root.join("public"))?,
        dir: &root,
    };
    let design = match study {
        Study::Motion | Study::Reopen => crate::check::motion_design()?,
        Study::Glass => {
            p.window.test_frost()?;
            ui_core::Design::Day
        }
    };
    let ([a, b, d], blank) = install(&p, adaptive, count, design)?;
    p.show()?;
    let mut kinds = [0; 2];
    wait(&p, 10, |_| {
        let state = p.window.state.borrow();
        let frames = state.desktop.frames();
        kinds.fill(0);
        frames.len() == count
            && frames.iter().all(|f| {
                match state.images.kind(f.id, f.image_size) {
                    Some(Kind::Icon) => kinds[0] += 1,
                    Some(Kind::Thumbnail) => kinds[1] += 1,
                    _ => return false,
                }
                true
            })
    })?;
    println!("icons={} thumbnails={}", kinds[0], kinds[1]);
    if let Study::Glass = study {
        return glass::compare(&p, d, a);
    }
    let mut trace = Trace {
        origin: Instant::now(),
        wakes: [0; 2],
        rows: "scene,run,source,frame,at_us,total_us,queue_us,pre_draw_us,draw_us,ulw_us\n".into(),
    };
    trace.hover(&p, "warm", 0, center(panel(&p, a).grip))?;
    trace.observe(&p, "warm", 0, 300)?;
    if let Study::Reopen = study {
        return reopen::repeat(&p, &mut trace, a);
    }
    let bounds = p.window.state.borrow().canvas.bounds;
    capture(&p, "ready", bounds)?;
    let result = (|| {
        drag(&p, &mut trace, a, b, adaptive)?;
        pages(&p, &mut trace, b)?;
        dock(&p, &mut trace, d)?;
        let initial = frame()?.id;
        let start = Instant::now();
        let ticks = trace.observe(&p, "idle", 0, 3100)?;
        let submitted = frame()?.id - initial;
        println!(
            "idle_us={} animation_ticks={ticks} submitted={submitted}",
            us(start.elapsed())
        );
        verify!(ticks == 0 && submitted == 0);
        let initial = frame()?.id;
        for i in 0..24 {
            let at = Point {
                x: blank.x - i * 8,
                y: blank.y,
            };
            {
                let s = p.window.state.borrow();
                verify!(
                    s.desktop.in_work_area(at)
                        && s.desktop.hit(at).is_none()
                        && s.desktop.board.hit(at).is_none()
                );
            }
            move_pointer(&p, at);
            trace.observe(&p, "blank", i as usize, 16)?;
        }
        let submitted = frame()?.id - initial;
        println!("blank_moves=24 submitted={submitted}");
        verify!(submitted == 0);
        p.window.check_error()
    })();
    let [precise, fallback] = trace.wakes;
    println!("observed_wakes_including_warmup: high_resolution={precise} wm_timer={fallback}");
    fs::write(root.join("frames.csv"), trace.rows).map_err(|e| e.to_string())?;
    result
}

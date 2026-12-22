use super::{
    AppResult, BURST, Probe, Report, generate,
    measure::{self, Trend, event, wait},
    sample,
};
use crate::{
    check::center,
    model::{IconSize, Point, Rect},
    pixels::over,
    screens::Layout,
    shell::Kind,
    snapshot,
    window::{
        State, Window,
        metrics::{Frame, frame, us},
    },
};
use std::{collections::HashSet, fs::File, path::Path, time::Instant};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{GetCapture, GetFocus, VK_HOME},
    WindowsAndMessaging::*,
};

fn inspect(p: &Probe, submission: Frame, patches: &[Rect]) -> AppResult<usize> {
    // Always after the ULW timestamp. A stale buffer must not pass just
    // because the model and the latest non-empty DIB both exist.
    let mut state = p.window.state.borrow_mut();
    verify!(
        submission.id == frame()?.id
            && submission.generation == state.sync_status().0
            && submission.bitmap != 0
            && submission.bitmap == state.canvas.dib.bitmap.0 as usize
    );
    let State {
        desktop,
        images,
        canvas,
        ..
    } = &mut *state;
    let focused = unsafe { GetFocus() } == p.window.hwnd;
    let n = canvas.check_patches(desktop, images, focused, patches)?;
    verify!(n > 0);
    Ok(n)
}

fn save(p: &Probe, name: &str) -> AppResult<()> {
    // Read the actual premultiplied buffer submitted to ULW. Composite on
    // a fixed blue matte for the evidence PNG, never read screen pixels.
    let mut img = p.window.state.borrow_mut().canvas.dib.image();
    verify!(img.data.iter().any(|&v| v >> 24 > 128));
    for pixel in &mut img.data {
        *pixel = over(0xff204b68, *pixel);
    }
    img.write(File::create_new(p.dir.join(name)).map_err(|_| "证据图不可写")?)
}

fn layout(p: &Probe, report: &mut Report, screens: &Layout, first: bool) -> AppResult<()> {
    let n = report.job.tier.count + if first { 0 } else { BURST };
    let s = p.window.state.borrow();
    let frames = s.desktop.frames();
    let mut names: HashSet<_> = (0..n).map(|i| sample(p.dir, i).into_os_string()).collect();
    let mut ids = HashSet::new();
    let mut hits = 0;
    let mut inside = 0;
    let mut overlap = 0;
    let mut matches = 0;
    let dpi = frames.first().ok_or("无初始项目")?.dpi;
    for (index, f) in frames.iter().enumerate() {
        let item = &s.items()[f.id];
        let stamp = snapshot::stamp(&item.source);
        if names.remove(&item.source)
            && stamp.is_some()
            && s.bind(f.id).version == stamp
            && ids.insert(f.id)
            && !f.ghost
        {
            matches += 1;
        }
        hits += usize::from(s.desktop.hit(center(f.icon)) == Some(f.id));
        let b = f.bounds;
        inside += usize::from(
            f.dpi == dpi
                && screens.monitors.iter().any(|m| {
                    b.left >= m.work.left
                        && b.top >= m.work.top
                        && b.right <= m.work.right
                        && b.bottom <= m.work.bottom
                }),
        );
        overlap += frames[..index]
            .iter()
            .filter(|other| {
                let a = other.bounds;
                a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
            })
            .count();
    }
    let degraded = dpi < 144;
    let expected_degraded = report.job.tier.count > 96;
    let picture = if first { "ready.png" } else { "final.png" };
    report.record(if first { "initial_layout" } else { "final_layout" },
        format!(r#"{{"identities_and_hits":{n},"overlap":0,"reduced_dpi":{expected_degraded}}}"#),
        format!(r#"{{"items":{},"identity_matches":{matches},"hits":{hits},"in_bounds":{inside},"overlap":{overlap},"physical_dpi":144,"effective_dpi":{dpi},"icon_px":{},"picture":"{picture}"}}"#, s.items().len(),frames[0].icon.right-frames[0].icon.left),
        s.items().len() == n && frames.len() == n && names.is_empty() && matches == n && inside == n && hits == n && overlap == 0 && degraded == expected_degraded && !s.sync_status().1);
    drop(s);
    save(p, picture)
}

fn images(p: &Probe) -> AppResult<(Instant, [usize; 3])> {
    let mut previous = 0;
    let mut kinds = [0; 3];
    let ready = wait(p, 100, |f| {
        if previous == f.id {
            return false;
        }
        previous = f.id;
        let state = p.window.state.borrow();
        kinds.fill(0);
        state.desktop.frames().iter().all(|item| {
            let png = Path::new(&state.items()[item.id].source)
                .extension()
                .is_some_and(|e| e == "png");
            let slot = match state.images.kind(item.id, item.icon.right - item.icon.left) {
                Some(Kind::Icon) if !png => 0,
                Some(Kind::Thumbnail) if png => 1,
                Some(Kind::Icon | Kind::Thumbnail) => 2,
                Some(Kind::Fallback) => 2,
                None => return false,
            };
            kinds[slot] += 1;
            true
        })
    })?;
    Ok((ready.at, kinds))
}

fn startup(p: &Probe, report: &mut Report, birth: Instant, trend: &mut Trend) -> AppResult<Layout> {
    let t = report.job.tier;
    let first = frame()?;
    // Sample the first fallback before showing the surface. No extra
    // window paint or reference raster is inserted on the startup path.
    {
        let mut s = p.window.state.borrow_mut();
        let r = s.desktop.icon_frame(0).icon;
        let w = s.canvas.dib.w as usize;
        verify!(first.bitmap == s.canvas.dib.bitmap.0 as usize);
        let bits = s.canvas.dib.pixels();
        verify!(
            (r.top..r.bottom)
                .any(|y| (r.left..r.right).any(|x| bits[y as usize * w + x as usize] >> 24 > 128))
        );
    }
    p.show()?;
    verify!(p.selected().is_empty());
    let home = event(p, WM_KEYDOWN, VK_HOME.0 as usize, 1)?;
    let selected = p.selected();
    verify!(selected.len() == 1 && p.window.state.borrow().desktop.focus() == Some(selected[0]));
    verify!(unsafe { GetFocus() } == p.window.hwnd && home.frame.id > first.id);
    let first_us = us(first.at - birth);
    let interactive = us(home.frame.at - birth);
    let pixels = inspect(p, home.frame, &[p.frame(selected[0]).bounds])?;
    report.record_metrics(
        "first_frame",
        format!(r#"{{"max_ms":{}}}"#, t.frame_ms),
        format!(
            r#"{{"us":{first_us},"draw_us":{},"ulw_us":{},"frame":{}}}"#,
            us(first.submit - first.draw),
            us(first.at - first.submit),
            first.id
        ),
        first.id == 1,
        &[super::Limit::AtMost(t.frame_ms * 1000).check("us", first_us)],
    );
    report.record_metrics(
        "interactive",
        format!(r#"{{"max_ms":{},"selected":1}}"#, t.interactive_ms),
        format!(
            r#"{{"us":{interactive},"home_to_ulw_us":{},"selected_id":{},"frame":{},"checked_pixels":{pixels}}}"#,
            home.us[0], selected[0], home.frame.id
        ),
        true,
        &[super::Limit::AtMost(t.interactive_ms * 1000).check("us", interactive)],
    );
    trend.checkpoint("interactive")?;

    let screens = Layout::physical()?;
    let bound = screens.bounds;
    let locked = screens.monitors.len() == 2
        && bound.left == 0
        && bound.top == 0
        && bound.right == 5120
        && bound.bottom == 1440
        && screens
            .monitors
            .iter()
            .enumerate()
            .all(|(i, m)| m.dpi == 144 && m.work.left == i as i32 * 2560);
    let work: Vec<_> = screens
        .monitors
        .iter()
        .map(|m| {
            [
                m.work.left,
                m.work.top,
                m.work.right,
                m.work.bottom,
                m.dpi as i32,
            ]
        })
        .collect();
    report.record(
        "environment",
        r#"{"size":[5120,1440],"monitors":2,"dpi":144}"#.into(),
        format!(
            r#"{{"work_and_dpi":{work:?},"logical_cpus":{},"size":[{},{}]}}"#,
            std::thread::available_parallelism().map_or(0, |v| v.get()),
            bound.right - bound.left,
            bound.bottom - bound.top
        ),
        locked,
    );
    verify!(locked && p.window.check_watch_ready());
    let (all, [icons, thumbnails, fallback]) = images(p)?;
    let complete = us(all - birth);
    let png = t.count.div_ceil(16);
    report.record_metrics(
        "images",
        format!(
            r#"{{"max_s":{},"resolved":{},"icons":{},"thumbnails":{png},"fallback":0}}"#,
            t.images_s,
            t.count,
            t.count - png
        ),
        format!(
            r#"{{"us":{complete},"icons":{icons},"thumbnails":{thumbnails},"fallback":{fallback}}}"#
        ),
        [icons, thumbnails, fallback] == [t.count - png, png, 0],
        &[super::Limit::AtMost(t.images_s * 1_000_000).check("us", complete)],
    );
    trend.checkpoint("images")?;
    layout(p, report, &screens, true)?;
    Ok(screens)
}

fn motion(p: &Probe, report: &mut Report, trend: &mut Trend, drag: bool) -> AppResult<()> {
    let name = if drag { "drag" } else { "marquee" };
    let first = p.frame(0);
    let origin = if drag {
        center(first.icon)
    } else {
        // Grid gutters stay unoccupied at all effective DPIs.
        Point {
            x: first.bounds.right,
            y: first.bounds.top + 2,
        }
    };
    let hit = p.window.state.borrow().desktop.hit(origin);
    verify!(hit == drag.then_some(0));
    p.mouse(WM_LBUTTONDOWN, origin, 1);
    verify!(unsafe { GetCapture() } == p.window.hwnd);
    let mut positions = HashSet::new();
    let mut selected = 0;
    let mut previous = None;
    let mut pixels = 0;
    trend.series(report, name, 60, |i| {
        // Same deterministic physical route in all three tiers.
        let x = 320 + i as i32 * 72;
        let y = 220 + (i as i32 % 16) * 48;
        let e = event(p, WM_MOUSEMOVE, 1, (x | (y << 16)) as isize)?;
        let s = p.window.state.borrow();
        let patch = if drag {
            verify!(s.desktop.dragging());
            let ghosts: Vec<_> = s.desktop.frames().into_iter().filter(|f| f.ghost).collect();
            verify!(ghosts.len() == 1 && ghosts[0].id == 0);
            positions.insert((ghosts[0].icon.left, ghosts[0].icon.top));
            ghosts[0].bounds
        } else {
            verify!(
                s.desktop.marquee()
                    == Some(Rect {
                        left: origin.x,
                        top: origin.y,
                        right: x,
                        bottom: y
                    })
            );
            selected = s.desktop.selection().count();
            verify!(selected > 0);
            positions.insert((x, y));
            Rect {
                left: x - 6,
                right: x + 5,
                top: y - 6,
                bottom: y + 5,
            }
        };
        drop(s);
        pixels += inspect(p, e.frame, &[patch, previous.unwrap_or(patch)])?;
        previous = Some(patch);
        Ok(e)
    })?;
    verify!(positions.len() >= 30);
    let picture = if drag { "drag.png" } else { "marquee.png" };
    save(p, picture)?;
    println!(
        r#"{{"gesture":"{name}","positions":{},"selection":{},"picture":"{picture}","checked_pixels":{pixels},"frames_verified":60}}"#,
        positions.len(),
        if drag { 1 } else { selected }
    );
    // Never release a drag over a file. The private desktop receives no
    // physical input; cancellation must leave neither capture nor a ghost.
    p.send(WM_CANCELMODE, 0, 0);
    verify!(unsafe { GetCapture() } != p.window.hwnd);
    verify!(
        !p.window.state.borrow().desktop.dragging()
            && p.window.state.borrow().desktop.marquee().is_none()
    );
    let reset = event(p, WM_KEYDOWN, VK_HOME.0 as usize, 1)?;
    inspect(p, reset.frame, &[previous.ok_or("无手势帧")?, first.bounds])?;
    verify!(p.selected() == [0]);
    Ok(())
}

fn zoom(p: &Probe, report: &mut Report, trend: &mut Trend) -> AppResult<()> {
    let mut width = p.frame(0).icon.right - p.frame(0).icon.left;
    let mut pixels = 0;
    trend.series(report, "zoom", 24, |i| {
        let (delta, size) = if i % 2 == 0 {
            (-120_i16, IconSize::Small)
        } else {
            (120, IconSize::Medium)
        };
        let e = event(p, WM_MOUSEWHEEL, 8 | ((delta as u16 as usize) << 16), 0)?;
        let s = p.window.state.borrow();
        let icon = s.desktop.icon_frame(0).icon;
        verify!(
            s.desktop.view().size == size
                && icon.right - icon.left != width
                && s.desktop.hit(center(icon)) == Some(0)
        );
        width = icon.right - icon.left;
        let patches = [
            s.desktop.icon_frame(0).bounds,
            s.desktop.icon_frame(s.items().len() - 1).bounds,
        ];
        drop(s);
        pixels += inspect(p, e.frame, &patches)?;
        Ok(e)
    })?;
    println!(r#"{{"gesture":"zoom","checked_pixels":{pixels},"frames_verified":24}}"#);
    save(p, "zoom.png")
}

fn burst(p: &Probe, report: &mut Report, trend: &mut Trend) -> AppResult<()> {
    let t = report.job.tier;
    let before = p.window.state.borrow().sync_status().0;
    let started = Instant::now();
    generate(p.dir, t.count..t.count + BURST)?;
    let written = Instant::now();
    let after = wait(p, 30, |f| {
        f.generation > before && p.window.state.borrow().items().len() == t.count + BURST
    })?;
    let elapsed = us(after.at - started);
    let added: Vec<_> = (t.count..t.count + BURST)
        .map(|id| p.frame(id).bounds)
        .collect();
    let pixels = inspect(p, after, &added)?;
    let (ready, [icons, thumbnails, fallback]) = images(p)?;
    let settled = inspect(p, frame()?, &added)?;
    let count = t.count + BURST;
    let png = count.div_ceil(16);
    report.record_metrics(
        "burst",
        format!(r#"{{"max_ms":{},"add_per_root":16,"icons":{},"thumbnails":{png},"fallback":0}}"#, t.burst_ms,count-png),
        format!(
            r#"{{"us":{elapsed},"writes_us":{},"after_write_us":{},"generation":{},"items":{},"icons":{icons},"thumbnails":{thumbnails},"fallback":{fallback},"complete_us":{},"checked_pixels":[{pixels},{settled}]}}"#,
            us(written - started),
            us(after.at - written),
            after.generation,
            count, us(ready-started)
        ),
        [icons,thumbnails,fallback] == [count-png,png,0],
        &[super::Limit::AtMost(t.burst_ms * 1000).check("us", elapsed)],
    );
    trend.checkpoint("burst")?;
    verify!(p.selected() == [0] && p.window.state.borrow().desktop.focus() == Some(0));
    Ok(())
}

pub(super) fn exercise(report: &mut Report, root: &Path) -> AppResult<()> {
    let birth = measure::birth()?;
    let p = Probe {
        window: Window::check_layer(&root.join("primary"), &root.join("public"))?,
        dir: root,
    };
    let mut trend = Trend::default();
    let screens = startup(&p, report, birth, &mut trend)?;
    motion(&p, report, &mut trend, false)?;
    motion(&p, report, &mut trend, true)?;
    zoom(&p, report, &mut trend)?;
    burst(&p, report, &mut trend)?;
    layout(&p, report, &screens, false)?;
    trend.checkpoint("settled")?;
    trend.idle(&p, report)?;
    verify!(p.window.state.borrow().items().len() == report.job.tier.count + BURST);
    p.window.check_error()
}

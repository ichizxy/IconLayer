//! End-to-end checks send messages only to an owned preview HWND. Screenshots
//! come from its WM_PRINTCLIENT, never from a desktop or monitor capture.
use crate::{
    AppResult, Item,
    fixture::{MISSING, PHOTO},
    model::{Frame, Point, Rect},
    pixels::Dib,
    screens::{Layout, Monitor},
    session::isolated,
    shell::Kind,
    window::Window,
};
use std::{
    collections::BTreeSet,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::*,
    UI::{
        Input::KeyboardAndMouse::{GetCapture, VK_DOWN, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

macro_rules! verify {
    ($condition:expr) => {
        if !$condition {
            return Err(format!(
                "HWND check failed at line {}: {}",
                line!(),
                stringify!($condition)
            ));
        }
    };
}

pub(crate) mod accessibility;
pub mod actions;
pub(crate) mod capacity;
pub mod cross;
pub(crate) mod entry;
mod explorer_probe;
mod extension_probe;
pub(crate) mod input;
pub(crate) mod layout;
pub mod menu_integration;
pub mod menus;
pub mod operations;
pub(crate) mod perf;
mod reference;
pub mod shell_view;
pub mod sync;
mod view_host;
pub(crate) mod visual;

// Test windows are not interactive previews. Consume a one-shot permit at the
// start of dispatch, before any callback or modal loop can re-enter the owner.
thread_local! {
    static INPUT: std::cell::Cell<Option<(HWND, u32, WPARAM, LPARAM)>> = const { std::cell::Cell::new(None) };
}

/// Pin measurements to a fixed scheme unless a probe specifies a theme.
#[cfg(test)]
pub(crate) fn motion_design() -> AppResult<ui_core::Design> {
    use ui_core::Design;
    match std::env::var("ICON_LAYER_MOTION_DESIGN") {
        Err(std::env::VarError::NotPresent) => Ok(Design::INITIAL),
        Ok(id) if let Some(design) = Design::from_id(&id) => Ok(design),
        _ => Err("Invalid ICON_LAYER_MOTION_DESIGN".into()),
    }
}

/// No TrackPopup or InvokeCommand. Observe two fresh background menu
/// objects against one newly created, locked directory on the private STA.
pub fn probe_source() -> AppResult<()> {
    use crate::{
        fixture::fixed,
        menu::{self, Request},
        snapshot::Bound,
    };
    use std::io::Write;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
    verify!(isolated());
    let base = crate::fixture::target()?.join("menu-integration-20261213");
    if let Err(e) = std::fs::create_dir(&base)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err("检查目录创建失败".into());
    }
    let _base = fixed::chain(&base).map_err(|_| "检查归档目录不可用")?;
    let stamp = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(|_| "时间不可用")?
        .as_nanos();
    let dir = base.join(format!("Source-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|_| "隔离目录创建失败")?;
    let root = Bound::directory(&dir)?;
    let _lock = root.lock_directory()?;
    let mut files = Vec::new();
    let mut items = Vec::new();
    for (name, body) in fixed::FILES {
        let path = dir.join(name);
        let mut file = std::fs::File::create_new(&path).map_err(|_| "检查样本创建失败")?;
        file.write_all(body).map_err(|_| "检查样本写入失败")?;
        drop(file);
        files.push(fixed::read_lease(&path).map_err(|_| "样本不可锁定")?);
        items.push(Item {
            name: name.into(),
            source: path.into(),
        });
    }
    let p = Probe {
        window: Window::new(items, false)?,
        dir: &dir,
    };
    let owner = p.window.hwnd;
    p.show()?;
    verify!(unsafe { IsWindowVisible(owner) }.as_bool() && unsafe { GetFocus() } == owner);
    menu::probe::compare(&Request {
        owner,
        items: &[],
        dir: &root,
        layer: false,
        at: POINT::default(),
        keys: Default::default(),
        mode: menu::Mode::Native,
    })?;
    root.validate()?;
    p.window.check_error()?;
    verify!(unsafe { GetFocus() } == owner);
    println!(r#"{{"source":"complete","menus_shown":0,"commands":0,"focus_unchanged":true}}"#);
    Ok(())
}

pub fn accept(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> bool {
    !isolated() || INPUT.take() == Some((hwnd, msg, w, l))
}

pub(crate) fn send_owned(hwnd: HWND, msg: u32, w: usize, l: isize) {
    INPUT.set(Some((hwnd, msg, WPARAM(w), LPARAM(l))));
    unsafe {
        SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l)));
    }
    INPUT.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_input_and_one_shot_private_permits_are_distinct() {
        let hwnd = HWND::default();
        let event = (hwnd, WM_KEYDOWN, WPARAM(1), LPARAM(2));
        let authorized = || accept(event.0, event.1, event.2, event.3);
        assert!(authorized());
        crate::session::isolate();
        assert!(!authorized());
        INPUT.set(Some(event));
        assert!(!accept(hwnd, event.1, event.2, LPARAM(3)));
        assert!(!authorized());
        INPUT.set(Some(event));
        assert!(authorized());
        assert!(!authorized());
        assert!(crate::operations::Operations::new(hwnd, true).is_err());
    }
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

struct Probe<'a> {
    window: Window,
    dir: &'a Path,
}

impl Probe<'_> {
    fn send(&self, msg: u32, w: usize, l: isize) {
        send_owned(self.window.hwnd, msg, w, l);
    }
    fn mouse(&self, msg: u32, p: Point, flags: usize) {
        let origin = self.window.state.borrow().canvas.bounds;
        let x = (p.x - origin.left) as u16 as u32;
        let y = (p.y - origin.top) as u16 as u32;
        self.send(msg, flags, (x | (y << 16)) as isize);
    }
    fn click(&self, id: usize, flags: usize) {
        let p = center(self.frame(id).icon);
        self.mouse(WM_LBUTTONDOWN, p, flags | 1);
        self.mouse(WM_LBUTTONUP, p, flags);
    }
    fn frames(&self) -> Vec<Frame> {
        self.window.state.borrow().desktop.frames()
    }
    fn frame(&self, id: usize) -> Frame {
        self.frames()
            .into_iter()
            .find(|f| f.id == id && !f.ghost)
            .expect("sample frame")
    }
    fn selected(&self) -> Vec<usize> {
        let mut ids: Vec<_> = self
            .frames()
            .iter()
            .filter(|f| f.selected && !f.ghost)
            .map(|f| f.id)
            .collect();
        ids.sort();
        ids
    }
    fn capture(&self, name: &str) -> AppResult<()> {
        let (w, h) = {
            let app = self.window.state.borrow();
            (app.canvas.dib.w, app.canvas.dib.h)
        };
        let mut dib = Dib::new(w, h)?;
        self.send(WM_PRINTCLIENT, dib.dc.0 as usize, PRF_CLIENT as isize);
        self.window.check_error()?;
        let image = dib.image();
        verify!(image.data.iter().any(|&p| p != image.data[0]));
        image.save(&self.dir.join(name))
    }
    fn ready(&self) -> AppResult<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut app = self.window.state.borrow_mut();
        let requests: Vec<_> = app
            .desktop
            .frames()
            .iter()
            .map(|f| (f.id, f.icon.right - f.icon.left))
            .collect();
        for &(id, size) in &requests {
            app.images.get(id, size);
        }
        loop {
            app.images.poll();
            if requests
                .iter()
                .all(|&(id, px)| app.images.kind(id, px).is_some())
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("Shell images timed out".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn relayout(&self, layout: Layout) -> AppResult<()> {
        let selected = self.selected();
        let mut app = self.window.state.borrow_mut();
        app.resize(layout.clone())?;
        let frames = app.desktop.frames();
        let ids: BTreeSet<_> = frames.iter().map(|f| f.id).collect();
        verify!(frames.len() == app.items().len() && ids.len() == app.items().len());
        for f in &frames {
            let b = f.bounds;
            verify!(layout.monitors.iter().any(|m| b.left >= m.work.left
                && b.top >= m.work.top
                && b.right <= m.work.right
                && b.bottom <= m.work.bottom));
            verify!(app.desktop.hit(center(f.icon)) == Some(f.id));
        }
        drop(app);
        verify!(self.selected() == selected);
        Ok(())
    }

    fn input(&self) -> AppResult<()> {
        self.ready()?;
        let first = self.frame(0);
        let size = first.icon.right - first.icon.left;
        {
            let state = self.window.state.borrow();
            let kinds: Vec<_> = (0..state.items().len())
                .map(|i| state.images.kind(i, size))
                .collect();
            println!("Shell @ {size}px: {kinds:?}");
            verify!(kinds[PHOTO] == Some(Kind::Thumbnail));
            verify!(kinds[MISSING] == Some(Kind::Fallback));
            verify!(kinds.contains(&Some(Kind::Icon)));
        }
        self.capture("preview.png")?;
        self.mouse(WM_MOUSEMOVE, center(first.icon), 0);
        verify!(self.frame(0).hot && self.frame(0).checkbox.is_some());
        let check = center(self.frame(0).checkbox.unwrap());
        self.mouse(WM_LBUTTONDOWN, check, 1);
        self.mouse(WM_LBUTTONUP, check, 0);
        verify!(self.selected() == [0]);
        self.send(WM_KEYDOWN, VK_DOWN.0 as usize, 0);
        verify!(self.selected() == [1] && self.frame(1).focused);
        let long = self.frame(1);
        verify!(long.lines.len() > 2 && long.lines.concat() == crate::fixture::LONG);
        self.send(WM_SETFOCUS, 0, 0);
        self.capture("expanded.png")?;
        self.click(0, 0);
        verify!(self.frame(1).lines.len() == 2);
        self.click(2, 4);
        verify!(self.selected() == [0, 1, 2]);
        self.click(2, 8);
        verify!(self.selected() == [0, 1]);
        let bounds = self.window.state.borrow().canvas.bounds;
        let from = Point {
            x: bounds.right - 12,
            y: bounds.bottom - 12,
        };
        let to = Point {
            x: first.icon.left,
            y: first.icon.top,
        };
        self.mouse(WM_LBUTTONDOWN, from, 1);
        self.mouse(WM_MOUSEMOVE, to, 1);
        verify!(self.window.state.borrow().desktop.marquee().is_some());
        self.capture("marquee.png")?;
        self.mouse(WM_LBUTTONUP, to, 0);
        verify!(self.selected().len() == self.window.state.borrow().items().len());
        self.send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        verify!(self.selected().is_empty());
        self.click(0, 0);
        self.click(1, 8);
        let p = center(first.icon);
        let dest = Point {
            x: bounds.right - size,
            y: p.y,
        };
        self.mouse(WM_LBUTTONDOWN, p, 1);
        self.mouse(WM_MOUSEMOVE, dest, 1);
        verify!(self.frames().iter().filter(|f| f.ghost).count() == 2);
        self.capture("group-drag.png")?;
        self.send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
        verify!(self.frame(0).icon == first.icon && self.selected() == [0, 1]);
        self.mouse(WM_LBUTTONDOWN, p, 1);
        self.mouse(WM_MOUSEMOVE, dest, 1);
        self.mouse(WM_LBUTTONUP, dest, 0);
        verify!(self.frame(0).icon.left > first.icon.left && self.selected() == [0, 1]);
        unsafe {
            SetWindowPos(
                self.window.hwnd,
                None,
                0,
                0,
                680,
                490,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(|e| e.to_string())?;
        }
        self.window.check_error()?;
        verify!(
            self.window.state.borrow().canvas.bounds == Layout::preview(self.window.hwnd)?.bounds
        );
        verify!(self.selected() == [0, 1]);
        println!(
            "PASS HWND: hover, checkbox, keyboard, long label, Shift/Ctrl, marquee, group drag/cancel, WM_SIZE"
        );
        Ok(())
    }

    // Start with the pair just dropped on the 96 DPI monitor. Ctrl-click
    // 日落.png on the 144 DPI monitor and drag it without gathering the group.
    fn split_drag(&self) -> AppResult<()> {
        self.click(6, 8);
        verify!(self.selected() == [0, 1, 6]);
        let selected_positions = |ghost: bool| {
            let mut positions: Vec<_> = self
                .frames()
                .into_iter()
                .filter(|f| f.ghost == ghost && f.selected)
                .map(|f| (f.id, center(f.icon), f.dpi))
                .collect();
            positions.sort_by_key(|position| position.0);
            positions
        };
        let original = selected_positions(false);
        verify!(original.iter().map(|f| f.2).eq([96, 96, 144]));
        let start = original[2].1;
        let pointer = |dx| Point {
            x: start.x + dx,
            y: start.y,
        };
        let before = self.frames();
        self.capture("split-start.png")?;
        let preview = |dx| {
            original
                .iter()
                .map(|&(id, p, dpi)| (id, Point { x: p.x + dx, ..p }, dpi))
                .collect::<Vec<_>>()
        };
        for dx in [10, 0, 50, 115] {
            self.mouse(WM_LBUTTONDOWN, start, 1);
            // Even when returning to the origin, first exceed the drag threshold.
            self.mouse(WM_MOUSEMOVE, pointer(10), 1);
            verify!(selected_positions(true) == preview(10));
            self.mouse(WM_MOUSEMOVE, pointer(dx), 1);
            verify!(selected_positions(true) == preview(dx));
            let mut expected = original.clone();
            if dx == 115 {
                for (_, point, dpi) in &mut expected {
                    point.x += if *dpi == 96 { 77 } else { 115 };
                }
                self.capture("split-drag.png")?;
            }
            self.mouse(WM_LBUTTONUP, pointer(dx), 0);
            let after = self.frames();
            verify!(after.len() == before.len() && after.iter().all(|f| !f.ghost));
            verify!(self.selected() == [0, 1, 6] && selected_positions(false) == expected);
            for frame in &after {
                verify!(
                    self.window.state.borrow().desktop.hit(center(frame.icon)) == Some(frame.id)
                );
                if dx != 115 {
                    verify!(
                        before
                            .iter()
                            .any(|f| f.id == frame.id && f.icon == frame.icon)
                    );
                }
            }
            println!(
                "PASS HWND split drag: preview dx={dx}, snapped={expected:?}, selection + hits intact"
            );
        }
        self.capture("split-drop.png")
    }

    // Fixed 144-DPI fixture: four rows per column. The band starts and
    // ends in gaps, enclosing the middle two rows of the first two columns.
    fn marquee_directions(&self) -> AppResult<()> {
        self.window
            .state
            .borrow_mut()
            .desktop
            .arrange(&(0..12).collect::<Vec<_>>())?;
        self.ready()?;
        let band = Rect {
            left: 8,
            top: 140,
            right: 220,
            bottom: 440,
        };
        let check = |selection: &[usize], focus, anchor, dragging: bool| -> AppResult<()> {
            self.window.check_error()?;
            let state = self.window.state.borrow();
            let desktop = &state.desktop;
            let frames = desktop.frames();
            verify!(state.items().len() == 12 && frames.len() == 12);
            verify!(desktop.selection().eq(selection.iter().copied()));
            verify!(self.selected() == selection);
            verify!(desktop.selection_anchor() == Some(anchor));
            verify!(
                frames
                    .iter()
                    .filter(|f| f.focused)
                    .map(|f| f.id)
                    .eq([focus])
            );
            verify!(desktop.marquee() == dragging.then_some(band));
            for id in 0..12 {
                let point = Point {
                    x: 57 + (id / 4) * 115,
                    y: 38 + (id % 4) * 150,
                };
                verify!(desktop.hit(point) == Some(id as usize));
                verify!(
                    frames
                        .iter()
                        .any(|f| !f.ghost && f.id == id as usize && center(f.icon) == point)
                );
            }
            let capture = unsafe { GetCapture() };
            verify!(if dragging {
                capture == self.window.hwnd
            } else {
                capture.is_invalid()
            });
            Ok(())
        };
        for (direction, x, y) in [
            ("se", band.left, band.top),
            ("sw", band.right, band.top),
            ("ne", band.left, band.bottom),
            ("nw", band.right, band.bottom),
        ] {
            let from = Point { x, y };
            let to = Point {
                x: band.left + band.right - x,
                y: band.top + band.bottom - y,
            };
            let image = format!("marquee-{direction}.png");
            let run = || -> AppResult<()> {
                self.click(8, 0);
                self.click(10, 4);
                for cancel in [true, false] {
                    check(&[8, 9, 10], 10, 8, false)?;
                    verify!(self.window.state.borrow().desktop.hit(from).is_none());
                    self.mouse(WM_LBUTTONDOWN, from, 1);
                    self.mouse(WM_MOUSEMOVE, to, 1);
                    check(&[1, 2, 5, 6], 10, 8, true)?;
                    if cancel {
                        self.send(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0);
                        check(&[8, 9, 10], 10, 8, false)?;
                    } else {
                        self.capture(&image)?;
                    }
                    self.mouse(WM_LBUTTONUP, to, 0);
                }
                check(&[1, 2, 5, 6], 1, 1, false)
            };
            let result = run();
            let status = if result.is_ok() { "pass" } else { "fail" };
            let reason = result.as_ref().err().map_or("", String::as_str);
            println!(
                r#"{{"check":"marquee","scope":"owned_hwnd","dpi":144,"direction":"{direction}","expected":[1,2,5,6],"actual":{:?},"status":"{status}","reason":{reason:?},"evidence":"{image}"}}"#,
                self.selected()
            );
            result?;
        }
        Ok(())
    }

    fn screens(&self) -> AppResult<()> {
        let layout = |width: i32, height: i32, dpi: u32, secondary: bool| {
            let mut monitors = vec![Monitor {
                id: "preview".into(),
                dpi,
                work: Rect {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height - 32,
                },
            }];
            let mut bounds = Rect {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            if secondary {
                bounds.left = -460;
                bounds.top = -45;
                monitors.push(Monitor {
                    id: "left".into(),
                    dpi: 96,
                    work: Rect {
                        left: -460,
                        top: -45,
                        right: 0,
                        bottom: 350,
                    },
                });
            }
            Layout { bounds, monitors }
        };
        self.relayout(layout(800, 660, 144, false))?;
        self.relayout(layout(800, 660, 144, true))?;
        let start = center(self.frame(0).icon);
        verify!(self.frame(0).dpi == 144 && self.frame(1).dpi == 144);
        let dest = Point { x: -300, y: 80 };
        self.mouse(WM_LBUTTONDOWN, start, 1);
        self.mouse(WM_MOUSEMOVE, dest, 1);
        self.ready()?;
        self.capture("cross-drag.png")?;
        self.mouse(WM_LBUTTONUP, dest, 0);
        for id in [0, 1] {
            let f = self.frame(id);
            verify!(f.dpi == 96 && f.bounds.right <= 0 && f.selected);
        }
        self.capture("cross-drop.png")?;
        self.split_drag()?;
        let positions = self.frames();
        self.relayout(layout(560, 480, 120, true))?;
        self.relayout(layout(480, 385, 192, true))?;
        self.relayout(layout(230, 210, 144, false))?;
        verify!(
            self.frames()
                .iter()
                .all(|f| f.dpi < 144 && f.icon.left >= 0)
        );
        self.ready()?;
        self.capture("removed-screen.png")?;
        println!(
            "PASS simulated screens: negative origin, selected pair 144->96 DPI, 120/192 DPI resizes, unplug + dense remeasure at {}dpi",
            self.frame(0).dpi
        );
        self.relayout(layout(800, 660, 144, true))?;
        for prior in positions {
            let current = self.frame(prior.id);
            verify!(current.dpi == if prior.id < 2 { 96 } else { 144 });
            println!(
                "RECONNECT id={} expected={:?} actual={:?} dpi={}",
                prior.id,
                center(prior.icon),
                center(current.icon),
                current.dpi
            );
            verify!(current.icon == prior.icon);
            verify!(self.window.state.borrow().desktop.hit(center(current.icon)) == Some(prior.id));
        }
        self.relayout(layout(800, 660, 144, false))?;
        self.marquee_directions()
    }
}

fn compare(full: bool) -> AppResult<()> {
    use crate::fixture;
    let (_samples, items) = fixture::Samples::create()?;
    let dir = fixture::fresh_dir("icon-check")?;
    let _lease = crate::snapshot::Bound::directory(&dir)?.lock_directory()?;
    println!("Evidence: {}", fixture::evidence(&dir));
    reference::compare(&items[0], &dir)?;
    if full {
        crate::model::check_scenarios()?;
        run(items, &dir)?;
        menus::process::RECOVERY_SUITE.run()?;
        println!("PASS safe checks: {}", fixture::evidence(&dir));
    }
    Ok(())
}

fn run(items: Vec<Item>, dir: &Path) -> AppResult<()> {
    let probe = Probe {
        window: Window::new(items, false)?,
        dir,
    };
    // Message replay must never launch a user's registered file handler.
    probe.window.state.borrow_mut().single_click = false;
    probe.input()?;
    probe.screens()?;
    probe.window.check_error()
}

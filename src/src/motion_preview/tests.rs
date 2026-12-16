use super::*;
use desktop_settings::{ColorScheme, Theme, layout::controls as settings_ids};

#[test]
fn standalone_only() -> AppResult<()> {
    let flag = OsString::from("--preview-motion");
    assert!(requested(std::slice::from_ref(&flag))?);
    assert!(!requested(&[])?);
    for other in [
        "--preview",
        "--watch",
        "--restore",
        "--check",
        "--takeover",
        "--test-desktop",
        "--menu",
        "--preview-motion",
    ] {
        let other = OsString::from(other);
        assert!(requested(&[flag.clone(), other.clone()]).is_err());
        assert!(requested(&[other, flag.clone()]).is_err());
    }
    Ok(())
}

use crate::{
    fixture,
    model::{Rect, board::PanelFrame},
    pixels::{Dib, Image},
    shelf::Layout,
    snapshot::Bound,
};
use std::{fs::File, time::Duration};

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) {
    unsafe {
        SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l)));
    }
}

fn middle(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

impl Preview {
    fn rail_click(&self, id: i32) -> AppResult<()> {
        let child = self.rail.child(id)?;
        assert!(unsafe { IsWindowVisible(child) }.as_bool());
        let mut r = RECT::default();
        unsafe { GetClientRect(child, &mut r) }.map_err(error)?;
        let point = ((r.bottom / 2) << 16) | (r.right / 2);
        send(child, WM_LBUTTONDOWN, 1, point as isize);
        send(child, WM_LBUTTONUP, 0, point as isize);
        Ok(())
    }

    fn screen_at(&self, p: Point) -> AppResult<isize> {
        let mut at = POINT {
            x: p.x,
            y: p.y + self.rail.height(),
        };
        unsafe { ClientToScreen(self.hwnd, &mut at) }
            .ok()
            .map_err(error)?;
        Ok((at.x & 0xffff | (at.y << 16)) as isize)
    }

    fn assert_design(&self, design: Design) -> AppResult<()> {
        assert_eq!(self.stage.borrow().desktop.board.design(), design);
        for panel in self.stage.borrow().desktop.board.frames() {
            assert_eq!(panel.design, design);
        }
        assert_eq!(self.settings.current().mode.design(), design);
        let mut visible = 0;
        for id in rail::FIRST..=rail::LAST {
            let h = self.rail.child(id)?;
            let checked = unsafe { SendMessageW(h, BM_GETCHECK, None, None) }.0 != 0;
            assert_eq!(checked, rail::design(id) == Some(design));
            let shown = unsafe { IsWindowVisible(h) }.as_bool();
            assert!(!checked || shown);
            visible += i32::from(shown);
        }
        assert_eq!(visible, 3);
        Ok(())
    }

    fn mouse(&self, msg: u32, p: Point) {
        send(
            self.hwnd,
            msg,
            0,
            (p.x & 0xffff | (p.y + self.rail.height()) << 16) as isize,
        );
    }

    fn click(&self, r: Rect) {
        self.mouse(WM_LBUTTONDOWN, middle(r));
        self.mouse(WM_LBUTTONUP, middle(r));
    }

    fn press(&self, key: VIRTUAL_KEY) {
        send(self.hwnd, WM_KEYDOWN, key.0 as _, 0);
    }

    fn frame(&self, id: PanelId) -> PanelFrame {
        self.stage
            .borrow()
            .desktop
            .board
            .frames()
            .iter()
            .find(|f| f.id == id)
            .unwrap()
            .clone()
    }

    fn client(&self) -> AppResult<Image> {
        let image = print_window(self.hwnd)?;
        assert_eq!(&*self.failure.borrow(), &None);
        Ok(image)
    }

    // Dispatch real posted wakes, not manually generated timer events. We
    // send our own pointer sequence, never that of the test station.
    fn pump(&self, ms: u64) -> usize {
        let start = Instant::now();
        let mut wakes = 0;
        while start.elapsed() < Duration::from_millis(ms) {
            let mut msg = MSG::default();
            for (lo, hi) in [(WM_APP, 0xbfff), (WM_TIMER, WM_TIMER), (WM_PAINT, WM_PAINT)] {
                if unsafe { PeekMessageW(&mut msg, Some(self.hwnd), lo, hi, PM_REMOVE) }.as_bool() {
                    unsafe {
                        DispatchMessageW(&msg);
                    }
                    // PeekMessage(hwnd) also drains child windows (native
                    // buttons can have their own internal timers).
                    wakes += usize::from(lo != WM_PAINT && msg.hwnd == self.hwnd);
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        wakes
    }

    fn settled(&self) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.last.get().is_some() {
            assert!(Instant::now() < deadline, "preview did not go idle");
            self.pump(10);
        }
        assert!(!self.stage.borrow().desktop.board.animating());
        assert!(!self.rail.changing());
        assert!(!self.fold.get());
    }
}

fn print_window(hwnd: HWND) -> AppResult<Image> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.map_err(error)?;
    let mut dib = Dib::new(rect.right - rect.left, rect.bottom - rect.top)?;
    send(
        hwnd,
        WM_PRINT,
        dib.dc.0 as _,
        (PRF_CLIENT | PRF_NONCLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as _,
    );
    Ok(dib.image())
}

fn save(captures: Vec<(&str, Image)>) -> AppResult<()> {
    if std::env::var_os("ICON_LAYER_PREVIEW_CAPTURE").is_some() {
        fixture::project_target()?;
        let dir = fixture::fresh_dir("ui-motion-play")?;
        let _pin = Bound::directory(&dir)?.lock_directory()?;
        for (name, image) in captures {
            image.write(
                File::create_new(dir.join(format!("{name}.png"))).map_err(|e| e.to_string())?,
            )?;
        }
        println!("motion_preview_capture={}", fixture::evidence(&dir));
    }
    Ok(())
}

thread_local! {
    static PREVIEWED: Cell<bool> = const { Cell::new(false) };
}

// Two passes through the real modal pump: switch to List, then check the
// on-owner live draft before choosing Cancel or Save. No global input.
unsafe extern "system" fn choose_list(owner: HWND, _: u32, timer: usize, _: u32) {
    unsafe {
        let _ = KillTimer(Some(owner), timer);
        let Ok(dialog) = GetWindow(owner, GW_ENABLEDPOPUP) else {
            return;
        };
        if GetWindow(dialog, GW_OWNER) != Ok(owner) {
            return;
        }
        if timer >= 200 {
            if let Ok(list) = GetDlgItem(Some(dialog), 31) {
                send(list, BM_CLICK, 0, 0);
            }
            SetTimer(Some(owner), timer - 100, 50, Some(choose_list));
        } else {
            if let Some(window) =
                (GetWindowLongPtrW(owner, GWLP_USERDATA) as *const Preview).as_ref()
            {
                let stage = window.stage.borrow();
                let draft = stage.desktop.board.workspace().panel(window.panel.get());
                PREVIEWED.set(draft.is_some_and(|p| p.style.layout == Layout::List));
            }
            send(dialog, WM_COMMAND, timer - 100, 0);
        }
    }
}

fn arm_editor(owner: HWND, answer: i32) {
    PREVIEWED.set(false);
    assert_ne!(
        unsafe { SetTimer(Some(owner), 200 + answer as usize, 50, Some(choose_list)) },
        0
    );
}

#[test]
fn captured_panels_paint_before_hover_can_starve_release_or_cancel() -> AppResult<()> {
    use crate::model::board::Part;
    crate::check::menus::process::private_test(|| {
        let window = Preview::open()?;
        let hwnd = window.hwnd;
        let pending = || unsafe { GetUpdateRect(hwnd, None, false) }.as_bool();
        let image = || window.stage.borrow_mut().canvas.dib.image();
        let mut captures = Vec::new();
        let panels = window.stage.borrow().desktop.board.frames().to_vec();
        for panel in panels {
            let r = panel.grip;
            let grip = (r.left..r.right)
                .map(|x| Point { x, y: middle(r).y })
                .find(|&p| panel.hit(p).is_some_and(|hit| hit.part == Part::Grip))
                .unwrap();
            let at = |dx| Point {
                x: grip.x + dx,
                ..grip
            };
            // Capture alone must not start a drag deadline or flush a click.
            for down in [Some(grip), panel.more.map(middle)].into_iter().flatten() {
                window.mouse(WM_LBUTTONDOWN, down);
                unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
                window.mouse(WM_MOUSEMOVE, at(1));
                assert!(pending() && window.unpainted_move.get().is_none());
                window.mouse(WM_LBUTTONUP, grip);
                assert!(pending() && unsafe { GetCapture() }.is_invalid());
            }
            let stale = Instant::now() - Duration::from_secs(1);
            for cancel in [WM_KILLFOCUS, WM_CAPTURECHANGED] {
                window.mouse(WM_LBUTTONDOWN, grip);
                window.mouse(WM_MOUSEMOVE, at(-24));
                window.unpainted_move.set(Some(stale));
                if cancel == WM_CAPTURECHANGED {
                    unsafe { ReleaseCapture() }.map_err(error)?;
                } else {
                    send(hwnd, cancel, 0, 0);
                }
                assert!(unsafe { GetCapture() }.is_invalid() && !window.captured.get());
                assert!(!pending() && window.unpainted_move.get().is_none());
                assert_eq!(window.frame(panel.id).bounds, panel.bounds);
            }
            window.mouse(WM_LBUTTONDOWN, grip);
            unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
            let before = window.stage.borrow().canvas.layer_frame();
            window.mouse(WM_MOUSEMOVE, at(-24));
            assert!(pending() && window.unpainted_move.get().is_some());
            assert!(window.stage.borrow().canvas.matches(before));

            // Don't pump the queue. Even a print must not restart the wait.
            window.unpainted_move.set(Some(stale));
            let print = Dib::new(128, 128)?;
            send(hwnd, WM_PRINTCLIENT, print.dc.0 as _, 0);
            assert!(pending() && window.unpainted_move.get() == Some(stale));
            let printed = window.stage.borrow().canvas.layer_frame();
            window.mouse(WM_MOUSEMOVE, at(-48));
            assert!(!pending() && window.unpainted_move.get().is_none());
            assert!(!window.stage.borrow().canvas.matches(printed));
            assert_eq!(unsafe { GetCapture() }, hwnd);
            assert_eq!(window.frame(panel.id).bounds.left, panel.bounds.left - 48);

            let dock = panel.style.layout == Layout::Dock;
            let moved = image();
            if dock {
                window.press(VK_ESCAPE);
                assert_eq!(window.frame(panel.id).bounds, panel.bounds);
            } else {
                window.mouse(WM_LBUTTONUP, at(24));
                let left = window.frame(panel.id).bounds.left;
                assert!(left.abs_diff(panel.bounds.left + 24) <= 1);
            }
            assert!(unsafe { GetCapture() }.is_invalid() && !pending());
            let end = image();
            assert!(moved.data != end.data);
            captures.push((if dock { "dock-moving" } else { "grid-moving" }, moved));
            captures.push((if dock { "dock-cancel" } else { "grid-release" }, end));

            if !dock {
                // Drag back with all intermediate moves coalesced into UP.
                // DOWN advances the previous release before hit testing. Measure
                // the return distance at rest, not partway through its impulse.
                window.settled();
                let dx = window.frame(panel.id).bounds.left - panel.bounds.left;
                window.mouse(WM_LBUTTONDOWN, at(dx));
                unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
                let before = image();
                window.mouse(WM_LBUTTONUP, grip);
                assert!(unsafe { GetCapture() }.is_invalid() && !pending());
                let left = window.frame(panel.id).bounds.left;
                assert!(left.abs_diff(panel.bounds.left) <= 1 && image().data != before.data);
            }
        }
        assert!(window.failure.take().is_none());
        save(captures)
    })
}

#[test]
fn private_window() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let window = Preview::open()?;
        window.assert_design(Design::Day)?;
        let narrow = theme::rect(-380, 80, 0, 540);
        let (bounds, scale) = fit(narrow, 144, None);
        assert!(bounds.left >= narrow.left && bounds.top >= narrow.top);
        assert!(bounds.right <= narrow.right && bounds.bottom <= narrow.bottom);
        assert!(scale < 96);
        let grid = window.panel.get();
        let dock = window.stage.borrow().desktop.board.frames()[1].id;
        let d = window.frame(grid);
        assert_eq!(
            (d.tabs.len(), d.slots.len(), window.frame(dock).slots.len()),
            (2, 8, 8)
        );
        let original = window.stage.borrow().desktop.board.workspace().clone();

        let mut captures = Vec::new();
        captures.push(("ready", window.client()?));
        window.stage.borrow_mut().desktop.board.set_motion(true);
        window.click(d.tabs[1].bounds);
        assert!(window.last.get().is_some());
        let wakes = window.pump(70);
        assert!(wakes > 0);
        captures.push(("page", window.client()?));
        window.click(d.tabs[0].bounds);
        window.settled();
        assert_eq!(window.frame(grid).active, d.tabs[0].id);
        window.press(VK_RIGHT);
        window.settled();
        assert_eq!(window.frame(grid).active, d.tabs[1].id);
        captures.push(("gallery", window.client()?));
        assert_ne!(captures[0].1.data, captures[2].1.data);

        // Clicking a page raises its panel, but must not move its tab stop.
        arm_editor(window.hwnd, IDCANCEL.0);
        window.press(VK_F2);
        assert!(PREVIEWED.get());
        assert_eq!(window.frame(grid).active, d.tabs[1].id);
        window.press(VK_TAB);
        assert_eq!(window.panel.get(), dock);
        assert_eq!(unsafe { GetFocus() }, window.hwnd);
        window.click(window.frame(dock).grip);
        window.press(VK_TAB);
        assert_eq!(
            unsafe { GetFocus() },
            window.rail.child(window.rail.selected())?
        );

        window.click(window.frame(grid).fold.unwrap());
        window.pump(65);
        captures.push(("fold", window.client()?));
        window.settled();
        assert!(window.frame(grid).collapsed);
        captures.push(("folded", window.client()?));
        window.press(VK_SPACE);
        window.settled();
        assert!(!window.frame(grid).collapsed);

        let bar = window.frame(dock);
        let left = middle(bar.slots[1].icon);
        let right = middle(bar.slots[6].icon);
        window.mouse(WM_MOUSEMOVE, left);
        window.pump(60);
        window.mouse(WM_MOUSEMOVE, right);
        window.pump(35);
        window.mouse(WM_MOUSEMOVE, left);
        window.settled();
        let zoomed = window.frame(dock);
        let size = |r: Rect| r.right - r.left;
        assert!(size(zoomed.slots[1].icon) > size(zoomed.slots[6].icon));
        captures.push(("reverse", window.client()?));
        window.mouse(WM_MOUSELEAVE, left);
        window.settled();
        assert_eq!(window.frame(dock).slots, bar.slots);
        assert_eq!(window.pump(85), 0, "idle wake");

        let slot = window.frame(grid).slots[0];
        window.mouse(WM_LBUTTONDOWN, middle(slot.icon));
        window.mouse(WM_MOUSEMOVE, right);
        assert!(window.stage.borrow().desktop.board.hint().is_some());
        captures.push(("drag", window.client()?));
        window.mouse(WM_LBUTTONUP, right);
        window.settled();
        assert_eq!(
            window.stage.borrow().desktop.board.owner(slot.id),
            Some(bar.active)
        );
        captures.push(("dock", window.client()?));
        window.press(VK_F5);
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &original);

        arm_editor(window.hwnd, IDCANCEL.0);
        window.click(window.frame(grid).more.unwrap());
        assert!(PREVIEWED.get(), "no live draft");
        window.settled();
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &original);
        arm_editor(window.hwnd, IDOK.0);
        window.press(VK_F2);
        assert!(PREVIEWED.get(), "no keyboard preview");
        window.settled();
        assert_eq!(window.frame(grid).style.layout, Layout::List);
        captures.push(("saved", window.client()?));
        let list = window.stage.borrow().desktop.board.workspace().clone();
        window.press(VK_TAB);
        assert_eq!(window.panel.get(), dock);
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &list);
        window.rail_click(rail::FIRST)?;
        window.assert_design(Design::Day)?;
        for (index, design) in Design::ALL.into_iter().enumerate() {
            window.rail_click(rail::FIRST + index as i32)?;
            window.assert_design(design)?;
        }
        for (index, design) in Design::ALL.into_iter().enumerate().rev() {
            let key = if index < 9 {
                VK_NUMPAD1.0 + index as u16
            } else {
                VK_A.0 + index as u16 - 9
            };
            window.press(VIRTUAL_KEY(key));
            window.assert_design(design)?;
        }
        window.press(VK_1);
        window.assert_design(Design::Day)?;
        window.press(VK_3);
        window.assert_design(Design::Native)?;
        window.pump(480);
        captures.push(("native-list", window.client()?));
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &list);
        window.rail_click(rail::FIRST + 2)?;
        window.assert_design(Design::Native)?;
        window.pump(48);
        captures.push(("native-glide", window.client()?));
        window.press(VK_2);
        window.assert_design(Design::Night)?;
        window.pump(450);
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &list);
        captures.push(("night-list", window.client()?));
        window.press(VK_F5);
        window.assert_design(Design::Night)?;
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &original);
        captures.push(("night", window.client()?));
        window.rail_click(rail::FIRST)?;
        window.assert_design(Design::Day)?;
        window.press(VK_3);
        window.pump(450);
        window.assert_design(Design::Native)?;
        captures.push(("native", window.client()?));
        assert_eq!(window.pump(85), 0, "idle rail wake");

        // Traverse the real button group before returning to the scene.
        unsafe {
            let _ = SetFocus(Some(window.hwnd));
        }
        window.press(VK_TAB);
        assert_eq!(window.panel.get(), dock);
        window.press(VK_TAB);
        let index = window.rail.child(rail::FIRST + 2)?;
        assert_eq!(unsafe { GetFocus() }, index);
        send(index, WM_KEYDOWN, VK_NUMPAD1.0 as _, 0);
        window.assert_design(Design::Day)?;
        let day = window.rail.child(rail::FIRST)?;
        assert_eq!(unsafe { GetFocus() }, day);
        window.pump(480);
        captures.push(("day", window.client()?));
        send(day, WM_KEYDOWN, VK_3.0 as _, 0);
        assert_eq!(unsafe { GetFocus() }, index);
        send(index, WM_KEYDOWN, VK_LEFT.0 as _, 0);
        window.assert_design(Design::Night)?;
        let night = window.rail.child(rail::FIRST + 1)?;
        assert_eq!(unsafe { GetFocus() }, night);
        send(night, WM_KEYDOWN, VK_TAB.0 as _, 0);
        let light = window.rail.child(rail::LIGHT)?;
        if unsafe { IsWindowEnabled(light) }.as_bool() {
            assert_eq!(unsafe { GetFocus() }, light);
            send(light, WM_KEYDOWN, VK_TAB.0 as _, 0);
        }
        let edit = window.rail.child(rail::EDIT)?;
        assert_eq!(unsafe { GetFocus() }, edit);
        let mut name = [0; 32];
        let n = unsafe { GetWindowTextW(edit, &mut name) };
        assert_eq!(String::from_utf16_lossy(&name[..n as usize]), "常用设置");
        captures.push(("favorites-focus", window.client()?));
        for id in [rail::GLOBAL, frame::MINIMIZE, frame::CLOSE] {
            send(unsafe { GetFocus() }, WM_KEYDOWN, VK_TAB.0 as _, 0);
            assert_eq!(unsafe { GetFocus() }, window.rail.child(id)?);
        }
        send(unsafe { GetFocus() }, WM_KEYDOWN, VK_TAB.0 as _, 0);
        assert_eq!(unsafe { GetFocus() }, window.hwnd);
        assert_eq!(window.panel.get(), grid);
        window.settled();
        arm_editor(window.hwnd, IDCANCEL.0);
        window.rail_click(rail::EDIT)?;
        assert!(PREVIEWED.get(), "no rail preview");
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &original);
        arm_editor(window.hwnd, IDCANCEL.0);
        let at = window.screen_at(middle(window.frame(grid).grip))?;
        send(window.hwnd, WM_CONTEXTMENU, window.hwnd.0 as _, at);
        assert!(PREVIEWED.get(), "no context preview");
        window.press(VK_1);
        window.assert_design(Design::Day)?;

        // The gallery hasn't been opened since F5; these are the first
        // requests for its images and must not create file hits.
        window.press(VK_SPACE);
        window.settled();
        let grip = middle(window.frame(grid).grip);
        window.mouse(WM_MOUSEMOVE, grip);
        window.settled();
        assert!(!window.frame(grid).paint.peek.is_empty());
        let wheel = (-(WHEEL_DELTA as i32) as u16 as usize) << 16;
        send(window.hwnd, WM_MOUSEWHEEL, wheel, window.screen_at(grip)?);
        window.settled();
        let f = window.frame(grid);
        assert!(f.collapsed && f.slots.is_empty());
        assert_eq!(f.active, d.tabs[1].id);
        assert_eq!(f.paint.peek[0].id, 8);
        captures.push(("peek-gallery", window.client()?));
        {
            let stage = window.stage.borrow();
            for s in &f.paint.peek {
                let board = &stage.desktop.board;
                assert!(board.slot(s.id).is_none() && !board.visible(s.id));
                assert_eq!(
                    board.hit(middle(s.icon)).unwrap().part,
                    crate::model::board::Part::Grip
                );
            }
            stage.verify_artwork(&f.paint.peek[0]);
        }
        let folded = window.stage.borrow().desktop.board.workspace().clone();
        window.press(VK_2);
        window.assert_design(Design::Night)?;
        window.settled();
        assert_eq!(window.frame(grid).paint.peek, f.paint.peek);
        window.mouse(WM_MOUSELEAVE, grip);
        window.settled();
        assert!(window.frame(grid).paint.peek.is_empty());
        window.mouse(WM_MOUSEMOVE, grip);
        window.settled();
        assert_eq!(window.frame(grid).paint.peek, f.paint.peek);
        window.press(VK_3);
        window.settled();
        assert_eq!(window.frame(grid).paint.peek, f.paint.peek);
        window.press(VK_2);
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &folded);
        window.press(VK_F5);
        window.pump(450);

        // Exercise two real child layouts, not only the sizing arithmetic.
        let mut at = RECT::default();
        unsafe { GetWindowRect(window.hwnd, &mut at) }.map_err(error)?;
        for (name, dpi) in [("narrow", scale), ("large", 144)] {
            send(
                window.hwnd,
                WM_DPICHANGED,
                (dpi | dpi << 16) as _,
                (&raw const at) as _,
            );
            window.assert_design(Design::Night)?;
            let mut client = RECT::default();
            unsafe { GetClientRect(window.hwnd, &mut client) }.map_err(error)?;
            {
                let canvas = &window.stage.borrow().canvas.dib;
                assert_eq!(client.right, canvas.w);
                assert_eq!(client.bottom, canvas.h + window.rail.height());
            }
            let mut edge = 0;
            let mut origin = POINT::default();
            unsafe { ClientToScreen(window.hwnd, &mut origin) }
                .ok()
                .map_err(error)?;
            for id in (rail::FIRST..=rail::LAST).chain(rail::ACTIONS) {
                if !unsafe { IsWindowVisible(window.rail.child(id)?) }.as_bool() {
                    continue;
                }
                let mut r = RECT::default();
                unsafe { GetWindowRect(window.rail.child(id)?, &mut r) }.map_err(error)?;
                assert!(
                    r.left - origin.x >= edge
                        && r.right - origin.x <= client.right
                        && r.left < r.right
                );
                assert!(
                    r.top >= origin.y
                        && r.bottom - origin.y <= window.rail.height()
                        && r.top < r.bottom
                );
                let at = ((r.left + r.right) / 2) & 0xffff | (((r.top + r.bottom) / 2) << 16);
                assert_eq!(
                    unsafe { SendMessageW(window.hwnd, WM_NCHITTEST, None, Some(LPARAM(at as _))) }
                        .0,
                    HTCLIENT as isize
                );
                edge = r.right - origin.x;
            }
            let at = window.screen_at(Point {
                x: 225 * dpi as i32 / 96,
                y: -window.rail.height() / 2,
            })?;
            assert_eq!(
                unsafe { SendMessageW(window.hwnd, WM_NCHITTEST, None, Some(LPARAM(at))) }.0,
                HTCAPTION as isize
            );
            captures.push((name, window.client()?));
        }
        send(window.hwnd, WM_SETTINGCHANGE, 0, 0);
        window.settled();
        window.rail.motion.preferences(true);
        window.stage.borrow_mut().desktop.board.set_motion(false);
        // A posted pre-change wake may still be in the queue, turned stale
        // by the preference change. Measure only the actions below.
        window.pump(45);
        window.press(VK_1);
        window.assert_design(Design::Day)?;
        window.click(d.tabs[1].bounds);
        assert!(window.last.get().is_none());
        assert_eq!(window.frame(grid).active, d.tabs[1].id);
        assert_eq!(window.pump(65), 0);
        send(
            window.rail.child(rail::EDIT)?,
            WM_SYSKEYDOWN,
            VK_F4.0 as _,
            1 << 29,
        );
        unsafe {
            let mut msg = MSG::default();
            if PeekMessageW(
                &mut msg,
                Some(window.hwnd),
                WM_SYSCOMMAND,
                WM_SYSCOMMAND,
                PM_REMOVE,
            )
            .as_bool()
            {
                DispatchMessageW(&msg);
            }
        }
        assert!(!unsafe { IsWindow(Some(window.hwnd)) }.as_bool());
        assert!(window.failure.take().is_none());

        println!(
            "motion_preview: page_wakes={wakes} idle_wakes=0 reduced_wakes=0 draft=cancel/save designs={} folded_gallery=8",
            Design::ALL.len()
        );
        save(captures)
    })
}

thread_local! {
    static DRAFT: Cell<Option<(Design, bool)>> = const { Cell::new(None) };
    static CHOICE: Cell<Design> = const { Cell::new(Design::INITIAL) };
    static SETTINGS: RefCell<Option<Image>> = const { RefCell::new(None) };
}

// Operate only on the real editor owned by this private preview HWND.
unsafe extern "system" fn choose_design(owner: HWND, _: u32, timer: usize, _: u32) {
    unsafe {
        let _ = KillTimer(Some(owner), timer);
        let Ok(dialog) = GetWindow(owner, GW_ENABLEDPOPUP) else {
            return;
        };
        if GetWindow(dialog, GW_OWNER) != Ok(owner) {
            return;
        }
        let child = |id| GetDlgItem(Some(dialog), id).ok();
        let checked =
            |id| child(id).is_some_and(|h| SendMessageW(h, BM_GETCHECK, None, None).0 != 0);
        if let Some(tab) = child(settings_ids::THEME) {
            send(tab, BM_CLICK, 0, 0);
        }
        let card = |theme: Theme| settings_ids::FIRST_THEME + theme as i32;
        let selected = Theme::ALL.into_iter().find(|&theme| checked(card(theme)));
        let scheme = if checked(settings_ids::NIGHT) {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        };
        DRAFT
            .set(selected.map(|theme| (theme.resolve(scheme), checked(settings_ids::SHOW_LABELS))));
        SETTINGS.replace(print_window(dialog).ok());
        let choice = CHOICE.get();
        if let Some(button) = child(card(choice.theme())) {
            send(button, BM_CLICK, 0, 0);
        }
        if let Some(scheme) = choice.definition().scheme {
            let id = match scheme {
                ColorScheme::Light => settings_ids::DAY,
                ColorScheme::Dark => settings_ids::NIGHT,
            };
            if let Some(button) = child(id) {
                send(button, BM_CLICK, 0, 0);
            }
        }
        if let Some(tab) = child(settings_ids::APPEAR) {
            send(tab, BM_CLICK, 0, 0);
        }
        if let Some(labels) = child(settings_ids::SHOW_LABELS) {
            send(labels, BM_CLICK, 0, 0);
        }
        send(dialog, WM_COMMAND, timer - 300, 0);
    }
}

fn arm_global(owner: HWND, design: Design, answer: i32) {
    DRAFT.set(None);
    CHOICE.set(design);
    assert_ne!(
        unsafe { SetTimer(Some(owner), 300 + answer as usize, 50, Some(choose_design)) },
        0
    );
}

#[test]
#[ignore = "real-time HWND diagnostics; see tools/Motion.md"]
fn measure_frost_motion() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let output = crate::check::perf::motion::fastest()?;
        let w = Preview::open()?;
        let (r, _) = fit(output.work, output.dpi, None);
        unsafe {
            SetWindowPos(
                w.hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .map_err(error)?;
        }
        w.assert_design(Design::Day)?;
        output.observe(
            "preview_L",
            w.hwnd,
            |_| w.press(VK_L),
            || (w.rail.changing(), f64::from(w.rail.daylight())),
            || w.rail.changing() || w.rail.motion.running(),
        )?;
        assert_eq!(w.rail.daylight(), 0);
        assert!(w.failure.borrow().is_none());
        Ok(())
    })
}

#[test]
fn private_header() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let window = Preview::open()?;
        let h = window.hwnd;
        let style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
        assert_eq!(style & WS_CAPTION.0, 0);
        assert_ne!(style & WS_MINIMIZEBOX.0, 0);
        let mut captures = vec![("dusk", window.client()?)];
        let grid = window.panel.get();
        for p in &window.stage.borrow().desktop.board.workspace().panels {
            assert_eq!(
                Some((p.style.tint, p.style.accent)),
                Design::INITIAL.initial_panel_colors()
            );
        }

        window.rail.animate_light(true);
        window.rail_click(rail::LIGHT)?;
        assert!(window.rail.changing());
        let wakes = window.pump(75);
        let mid = window.rail.daylight();
        assert!(wakes > 0 && (1..255).contains(&mid));
        // The frame wake must produce pixels before WM_PRINT forces a draw.
        assert_ne!(
            window.stage.borrow_mut().canvas.dib.pixels().last(),
            captures[0].1.data.last()
        );
        captures.push(("transition", window.client()?));
        let light = window.rail.child(rail::LIGHT)?;
        send(light, WM_KEYDOWN, VK_L.0 as _, 0);
        assert!(window.rail.changing() && window.rail.daylight() >= mid);
        window.settled();
        assert_eq!(window.rail.daylight(), 0);
        window.press(VK_L);
        window.settled();
        assert_eq!(window.rail.daylight(), 255);
        captures.push(("dawn", window.client()?));
        let corner = |i: usize| captures[i].1.data.last().copied();
        assert_ne!(corner(0), corner(1));
        assert_ne!(corner(1), corner(2));
        assert_ne!(corner(0), corner(2));
        assert_eq!(window.pump(80), 0);

        arm_editor(h, IDOK.0);
        window.press(VK_F2);
        assert_eq!(window.frame(grid).style.layout, Layout::List);
        let list = window.stage.borrow().desktop.board.workspace().clone();
        window.press(VK_2);
        arm_global(h, Design::Native, IDCANCEL.0);
        window.rail_click(rail::GLOBAL)?;
        assert_eq!(DRAFT.get(), Some((Design::Night, true)));
        window.assert_design(Design::Night)?;
        assert!(window.stage.borrow().desktop.labels_visible());
        arm_global(h, Design::Day, IDOK.0);
        window.press(VK_F3);
        assert_eq!(DRAFT.get(), Some((Design::Night, true)));
        window.assert_design(Design::Day)?;
        assert!(!window.stage.borrow().desktop.labels_visible());
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &list);
        assert_eq!(window.rail.daylight(), 255);
        window.pump(450);
        captures.push(("saved-global", window.client()?));
        window.press(VK_L);
        window.press(VK_F5);
        assert_eq!(window.rail.daylight(), 0);
        assert!(!window.rail.changing());
        arm_global(h, Design::Native, IDCANCEL.0);
        window.rail_click(rail::GLOBAL)?;
        assert_eq!(DRAFT.get(), Some((Design::Day, false)));
        captures.push(("settings-reopened", SETTINGS.take().unwrap()));
        assert!(!window.stage.borrow().desktop.labels_visible());
        window.assert_design(Design::Day)?;
        let original = window.stage.borrow().desktop.board.workspace().clone();
        arm_global(h, Design::Native, IDOK.0);
        window.press(VK_F3);
        window.assert_design(Design::Native)?;
        assert_eq!(window.stage.borrow().desktop.board.workspace(), &original);
        window.pump(480);
        captures.push(("saved-native", window.client()?));
        arm_global(h, Design::Day, IDCANCEL.0);
        window.rail_click(rail::GLOBAL)?;
        assert_eq!(DRAFT.get(), Some((Design::Native, true)));
        window.assert_design(Design::Native)?;
        captures.push(("settings-reopened-native", SETTINGS.take().unwrap()));

        window.press(VK_L);
        window.rail_click(frame::MINIMIZE)?;
        assert!(unsafe { IsIconic(h) }.as_bool());
        assert!(!window.rail.changing());
        window.pump(65);
        assert_eq!(window.pump(75), 0);
        unsafe {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        window.rail.motion.preferences(true);
        window.rail.animate_light(false);
        window.pump(65);
        window.press(VK_L);
        assert_eq!(window.rail.daylight(), 0);
        assert_eq!(window.pump(75), 0);
        window.rail_click(frame::CLOSE)?;
        unsafe {
            let mut msg = MSG::default();
            assert!(PeekMessageW(&mut msg, Some(h), WM_CLOSE, WM_CLOSE, PM_REMOVE).as_bool());
            DispatchMessageW(&msg);
            assert!(!IsWindow(Some(h)).as_bool());
        }
        assert!(window.failure.take().is_none());
        println!(
            "motion_preview: light_wakes={wakes} reverse_at={mid} idle=0 minimized=0 reduced=0 global=cancel/save/reopen"
        );
        save(captures)
    })
}

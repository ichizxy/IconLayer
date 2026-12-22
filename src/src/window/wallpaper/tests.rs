use super::*;
use crate::{
    check, fixture,
    pixels::Dib,
    settings::Design,
    shelf::{Layout as Shape, Placement, Workspace},
    wallpaper::{READY, tests::synthetic},
};

// Only the private sweep has a second mailbox. Match the HWND and do not
// keep the source alive once the test has released it.
thread_local! {
    static TEST_FEED: RefCell<Option<(HWND, Weak<Feed>)>> = const { RefCell::new(None) };
}

impl Surface {
    pub(crate) fn test_frost(&self) -> AppResult<()> {
        assert!(!self.wallpaper.active() && crate::session::isolated());
        let mut prefs = self.settings.current();
        prefs.mode = desktop_settings::Mode::Builtin;
        prefs.wallpaper_blur = true;
        self.settings.commit(prefs)?;
        assert!(self.settings.wallpaper_blur());
        assert!(!self.settings.live_wallpaper());
        Ok(())
    }

    pub(crate) fn receive_test_wallpaper(&self, feed: &Rc<Feed>) {
        assert!(!self.wallpaper.active() && crate::session::isolated());
        TEST_FEED.set(Some((self.hwnd, Rc::downgrade(feed))));
        self.receive_wallpaper(feed);
    }

    pub(super) fn resume_test_wallpaper(&self) {
        let source = TEST_FEED.with_borrow(|slot| {
            slot.as_ref()
                .filter(|(hwnd, _)| *hwnd == self.hwnd)
                .and_then(|(_, feed)| feed.upgrade())
        });
        if let Some(feed) = source
            && feed.resume()
        {
            assert!(!self.wallpaper.active() && crate::session::isolated());
            self.apply_wallpaper(&feed);
        }
    }
}

#[test]
fn latest_only_glass_damage_reaches_the_layer_and_restores_on_loss() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("sync-glass-host")?;
        let [a, b] = ["primary", "public"].map(|name| root.join(name));
        for path in [&a, &b] {
            std::fs::create_dir(path).map_err(|e| e.to_string())?;
        }
        let app = Window::check_layer(&a, &b)?;
        let hwnd = app.hwnd;
        app.test_frost()?;
        let mut state = app.state.borrow_mut();
        let area = state.layout.bounds;
        let mut ws = Workspace::default();
        let panel = ws.create(
            Shape::Grid,
            "玻璃",
            Placement {
                screen: state.layout.monitors[0].id.clone(),
                x: 64,
                y: 64,
                width: 376,
                height: 290,
            },
        )?;
        let style = &mut ws.panel_mut(panel).unwrap().style;
        style.auto_collapse = true;
        style.delay_ms = 5000;
        state.install_test_shelf(&root, ws, false)?;
        state.desktop.board.set_design(Design::Day);
        state.desktop.sync_board();
        state.canvas.contrast = None;
        let pane = state.desktop.board.frames()[0].bounds;
        drop(state);
        app.paint(None)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            assert!(IsWindowVisible(hwnd).as_bool());
            let _ = ValidateRect(Some(hwnd), None);
        }
        assert_eq!(app.state.borrow().canvas.wallpaper_bounds(), Some(area));
        assert!(!app.wallpaper.active());
        let stamp = app.shelf_frame.get().expect("auto-collapse deadline");
        let point = Point {
            x: pane.right - 72,
            y: pane.bottom - 50,
        };
        let width = (area.right - area.left) as usize;
        let height = (area.bottom - area.top) as usize;
        let at = (point.y - area.top) as usize * width + (point.x - area.left) as usize;
        let pixel = || app.state.borrow_mut().canvas.dib.pixels()[at];
        let fallback = pixel();
        let (w, h) = (width / 8, height / 8);
        let (feed, send) = synthetic(hwnd, area);
        let offer = |color| send(w, h, vec![color; w * h]);
        let pop = |kind| {
            let mut msg = MSG::default();
            unsafe { PeekMessageW(&mut msg, Some(hwnd), kind, kind, PM_REMOVE) }
                .as_bool()
                .then_some(msg)
        };
        let receive = || {
            assert!(pop(READY).is_some());
            assert!(pop(READY).is_none());
            app.receive_wallpaper(&feed);
        };
        let print = Dib::new(8, 8)?;
        let paint = || -> AppResult<u32> {
            assert!(unsafe { GetUpdateRect(hwnd, None, false) }.as_bool());
            check::send_owned(hwnd, WM_PRINTCLIENT, print.dc.0 as usize, 0);
            app.check_error()?;
            let damage = || app.state.borrow().canvas.layer_frame().dirty;
            let dirty = damage().expect("local glass patch");
            assert!(dirty.contains(point) && dirty != area);
            let msg = pop(WM_PAINT).expect("private paint");
            unsafe { DispatchMessageW(&msg) };
            app.check_error()?;
            feed.painted();
            assert_eq!(damage(), None);
            assert_eq!(app.shelf_frame.get(), Some(stamp));
            assert!(!app.wallpaper.active());
            println!("glass={:08x} patch={dirty:?}", pixel());
            Ok(pixel())
        };
        let warm = 0xffed3418;
        let cool = 0xff004fce;
        offer(cool);
        offer(warm);
        // A nested pump can't borrow the model. No re-post spin.
        let held = app.state.borrow_mut();
        receive();
        assert!(pop(READY).is_none());
        drop(held);
        feed.retry();
        receive();
        offer(cool);
        assert!(pop(READY).is_none());
        let first = paint()?;
        receive();
        let second = paint()?;
        assert_ne!(first, fallback);
        assert_ne!(first, second);
        offer(cool);
        assert!(pop(READY).is_none());
        let mut distant = vec![cool; w * h];
        distant[w * h - 1] = warm;
        send(w, h, distant);
        receive();
        assert!(!unsafe { GetUpdateRect(hwnd, None, false) }.as_bool());
        offer(warm);
        receive();
        assert_eq!(paint()?, first);
        // Even equal bytes with invalid dimensions must revoke a texture.
        send(w + 1, h, vec![warm; w * h]);
        receive();
        assert_eq!(paint()?, fallback);
        offer(cool);
        receive();
        assert_eq!(paint()?, second);
        drop(send);
        let end = Instant::now() + Duration::from_secs(2);
        while !unsafe { PeekMessageW(&mut MSG::default(), Some(hwnd), READY, READY, PM_NOREMOVE) }
            .as_bool()
        {
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
        receive();
        assert_eq!(paint()?, fallback);
        feed.sync(None);
        // No intervening paint: even a retained glass frame must not let
        // another design request a texture. The isolated host stays offline.
        for design in Design::ALL {
            let mut state = app.state.borrow_mut();
            state.desktop.board.set_design(design);
            state.desktop.sync_board();
            assert_eq!(state.canvas.wallpaper_bounds(), Some(area));
            let glass = design.definition().panel.material.is_glass();
            assert_eq!(
                state.wallpaper_bounds(),
                (glass && design.capabilities().wallpaper_blur).then_some(area)
            );
            assert!(app.settings.wallpaper_blur());
            assert_eq!(app.wallpaper_target(&state), None);
        }
        app.check_error()
    })
}

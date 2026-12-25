//! No global input or daily source. Send only to our own preview, hidden
//! for item gestures so that release exercises the non-OLE path.
mod focus;
mod journey;
mod peek;
use super::*;
use crate::{check, fixture, menu::ShelfAction, model::Rect, screens::Monitor};

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn screen(hwnd: HWND, p: Point) -> AppResult<POINT> {
    let mut at = POINT { x: p.x, y: p.y };
    unsafe { ClientToScreen(hwnd, &mut at) }
        .ok()
        .map_err(error)?;
    Ok(at)
}

fn send(hwnd: HWND, msg: u32, flags: usize, p: Point) {
    let packed = p.x as u16 as u32 | ((p.y as u16 as u32) << 16);
    check::send_owned(hwnd, msg, flags, packed as isize);
}

fn item(dir: &std::path::Path) -> AppResult<Item> {
    let path = dir.join("paper.txt");
    std::fs::write(&path, b"paper").map_err(|e| e.to_string())?;
    Ok(Item {
        name: "paper.txt".into(),
        source: path.into(),
    })
}

#[test]
fn owned_capture_animation_storage_and_conflict() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-capture")?;
        let sample = item(&root)?;
        let app = Window::new(vec![sample.clone()], false)?;
        let hwnd = app.hwnd;
        let (panel, first, slot, icon) = {
            let mut s = app.state.borrow_mut();
            assert!(s.shelf.is_none() && !s.desktop.board.enabled());
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 800,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "primary".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let ws = placement::first_run(&s.desktop, &s.layout.monitors)?;
            assert_eq!(ws.panels.len(), 2);
            let panel = ws.panels[0].id;
            let slot = ws.panels[0].active;
            s.install_test_shelf(&root, ws.clone(), true)?;
            let d = &s.desktop;
            let frame = &d.board.frames()[0];
            let dock = &d.board.frames()[1];
            assert!(frame.collapsed && frame.name == "收纳盒");
            assert!(frame.bounds.right >= 1240 && frame.bounds.top < 40);
            assert_eq!(dock.style.layout, Shape::Dock);
            assert_eq!(center(dock.bounds).x, 640);
            assert!(dock.bounds.bottom <= 800 && dock.bounds.bottom >= 780);
            assert_eq!(d.board.owner(0), None);
            let icon = center(d.icon_frame(0).icon);
            assert_eq!(d.hit(icon), Some(0));
            (panel, frame.clone(), slot, icon)
        };
        let grip = center(first.title.unwrap_or(first.grip));
        let to = Point { x: 520, y: 240 };
        let down = |p| send(hwnd, WM_LBUTTONDOWN, 1, p);
        let up = |p| send(hwnd, WM_LBUTTONUP, 0, p);
        for cancel in [WM_CANCELMODE, WM_KILLFOCUS, WM_CAPTURECHANGED, WM_KEYDOWN] {
            down(grip);
            assert!(app.state.borrow().desktop.board.capturing());
            assert_eq!(unsafe { GetFocus() }, hwnd);
            send(hwnd, WM_MOUSEMOVE, 1, to);
            assert!(app.state.borrow().desktop.marquee().is_none());
            check::send_owned(
                hwnd,
                cancel,
                if cancel == WM_KEYDOWN {
                    VK_ESCAPE.0 as usize
                } else {
                    0
                },
                1,
            );
            up(to);
            let s = app.state.borrow();
            assert!(!s.desktop.board.capturing() && !s.mouse().held());
            assert_eq!(s.desktop.board.frames()[0].bounds, first.bounds);
            assert!(unsafe { GetCapture() }.is_invalid());
        }
        assert!(Store::isolated(&root)?.record().is_none());
        down(grip);
        up(grip);
        assert!(app.shelf_frame.get().is_some());
        app.shelf_frame
            .set(Some(Instant::now() - Duration::from_secs(1)));
        check::send_owned(hwnd, WM_TIMER, FRAME_TIMER, 0);
        assert!(app.shelf_frame.get().is_none());
        let area = {
            let s = app.state.borrow();
            let frame = s
                .desktop
                .board
                .frames()
                .iter()
                .find(|f| f.id == panel)
                .unwrap();
            assert!(!frame.collapsed);
            center(frame.content)
        };
        // A coalesced UP alone crosses the item drag threshold.
        down(icon);
        up(area);
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(slot));
        assert_eq!(
            Store::isolated(&root)?.record(),
            Some(app.state.borrow().desktop.board.workspace())
        );
        assert!(app.last_error.borrow().is_none());
        {
            let mut s = app.state.borrow_mut();
            s.desktop.board.set_motion(false);
            s.desktop.sync_board();
        }
        let from = center(app.state.borrow().desktop.icon_frame(0).icon);
        let before = app.state.borrow().desktop.board.workspace().clone();
        let mut writer = Store::isolated(&root)?;
        writer.save(&Workspace::default())?;
        down(from);
        up(to);
        assert!(app.last_error.borrow().is_some());
        app.check_error()?;
        {
            let s = app.state.borrow();
            assert_eq!(*s.desktop.board.workspace(), before);
            assert_eq!(center(s.desktop.icon_frame(0).icon), from);
            assert!(!s.desktop.dragging() && !s.mouse().held());
        }
        assert_eq!(
            Store::isolated(&root)?.record(),
            Some(&Workspace::default())
        );
        assert_eq!(
            std::fs::read(std::path::Path::new(&sample.source)).unwrap(),
            b"paper"
        );
        Ok(())
    })
}

#[test]
fn shelf_create_dock_keeps_the_popup_binding_after_reselection() -> AppResult<()> {
    shelf_reselection(false)
}

#[test]
fn shelf_collect_keeps_the_popup_binding_after_reselection() -> AppResult<()> {
    shelf_reselection(true)
}

fn shelf_reselection(collect: bool) -> AppResult<()> {
    check::menus::process::private_test(move || {
        let root = fixture::fresh_dir("host-shelf-reselect")?;
        let other = root.join("second.txt");
        std::fs::write(&other, b"other").map_err(|e| e.to_string())?;
        let items = vec![
            item(&root)?,
            Item {
                name: "second.txt".into(),
                source: other.into(),
            },
        ];
        let app = Window::new(items, false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        app.state
            .borrow_mut()
            .install_test_shelf(&root, Workspace::default(), false)?;
        if collect {
            app.run_shelf_command(app.shelf_context(), Command::Create(Shape::Dock), &[], at)?;
        }
        let ctx = app.shelf_context();
        let (dir, items) = {
            let mut s = app.state.borrow_mut();
            s.desktop.select_item(0);
            let items = s.targets();
            assert_eq!(items, [s.bind(0)]);
            s.desktop.select_item(1);
            assert_eq!(s.targets(), [s.bind(1)]);
            (s.root(), items)
        };
        if collect {
            let tab = app.state.borrow().desktop.board.workspace().panels[0].active;
            app.run_shelf_command(ctx, Command::Collect(tab), &items, at)?;
        } else {
            let request = crate::command::Request::bind(
                menu::Action::Shelf(ShelfAction::CreateDock),
                &dir,
                &items,
                ctx.revision,
            );
            app.dispatch(request, Some((ctx, at)))?;
        }
        let s = app.state.borrow();
        let board = &s.desktop.board;
        let tab = board.workspace().panels[0].active;
        assert_eq!(board.owner(0), Some(tab));
        assert_eq!(board.owner(1), None);
        Ok(())
    })
}

#[test]
fn shelf_rejects_a_namesake_without_losing_stale_item() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-shelf-stale")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let (dir, items) = {
            let mut s = app.state.borrow_mut();
            s.install_test_shelf(&root, Workspace::default(), false)?;
            s.desktop.select_item(0);
            (s.root(), s.targets())
        };
        let ctx = app.shelf_context();
        let create = |items: &[Bound]| {
            let request = crate::command::Request::bind(
                menu::Action::Shelf(ShelfAction::CreateDock),
                &dir,
                items,
                ctx.revision,
            );
            app.dispatch(request, Some((ctx, at)))
        };
        assert!(create(&[items[0].clone(), items[0].clone()]).is_err());
        std::fs::rename(root.join("paper.txt"), root.join("moved.txt"))
            .map_err(|e| e.to_string())?;
        item(&root)?;
        let error = create(&items).unwrap_err();
        assert!(matches!(error, HostError::StaleItem(_)), "{error:?}");
        let s = app.state.borrow();
        assert_eq!(s.revision, ctx.revision);
        assert!(s.desktop.board.workspace().panels.is_empty());
        Ok(())
    })
}

#[test]
fn request_ids_history_and_saved_empty() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-commands")?;
        let sample = item(&root)?;
        let app = Window::new(vec![sample.clone()], false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let (dir, items) = {
            let mut s = app.state.borrow_mut();
            s.install_test_shelf(&root, Workspace::default(), false)?;
            s.desktop.select_item(0);
            (s.root(), s.targets())
        };
        let create = |ctx: Context, action, items: &[Bound]| {
            app.dispatch(
                crate::command::Request::bind(
                    menu::Action::Shelf(action),
                    &dir,
                    items,
                    ctx.revision,
                ),
                Some((ctx, at)),
            )
        };
        let ws = || app.state.borrow().desktop.board.workspace().clone();
        let run = |cmd| app.run_shelf_command(app.shelf_context(), cmd, &[], at);
        let original = app.shelf_context();
        create(original, ShelfAction::CreateBox, &[])?;
        assert_eq!(app.state.borrow().desktop.board.owner(0), None);
        assert!(create(original, ShelfAction::CreateDock, &items).is_err());
        let panel = ws().panels[0].id;
        let first = ws().panels[0].active;
        create(app.shelf_context(), ShelfAction::CreateDock, &items)?;
        let dock = ws().panels[1].id;
        let slot = ws().panels[1].active;
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(slot));
        run(Command::Undo)?;
        assert_eq!(ws().panels.len(), 1);
        assert_eq!(app.state.borrow().desktop.board.owner(0), None);
        run(Command::Redo)?;
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(slot));
        run(Command::NewTab(panel))?;
        let second = ws().panel(panel).unwrap().active;
        assert_ne!(first, second);
        assert!(app.cycle_shelf(true));
        assert_eq!(ws().panel(panel).unwrap().active, first);
        let grip = center(
            app.state
                .borrow()
                .desktop
                .board
                .frames()
                .last()
                .unwrap()
                .grip,
        );
        let at_grip = screen(app.hwnd, grip)?;
        let screen = Point {
            x: at_grip.x,
            y: at_grip.y,
        };
        send(app.hwnd, WM_MOUSEWHEEL, 60 << 16, screen);
        assert_eq!(ws().panel(panel).unwrap().active, first);
        send(app.hwnd, WM_MOUSEWHEEL, 60 << 16, screen);
        assert_eq!(ws().panel(panel).unwrap().active, second);
        run(Command::Collapse(panel, true))?;
        run(Command::Activate(first))?;
        assert!(!ws().panel(panel).unwrap().collapsed);
        run(Command::Lock(panel, true))?;
        assert!(run(Command::Convert(panel, Shape::Dock)).is_err());
        run(Command::Lock(panel, false))?;
        run(Command::Convert(panel, Shape::Dock))?;
        run(Command::Convert(panel, Shape::Grid))?;
        run(Command::RemoveTab(first))?;
        run(Command::Dissolve(panel))?;
        run(Command::Dissolve(dock))?;
        let empty = ws();
        assert!(empty.panels.is_empty());
        assert_eq!(Store::isolated(&root)?.record(), Some(&empty));
        let reopened = Window::new(vec![sample], false)?;
        let mut s = reopened.state.borrow_mut();
        let defaults = placement::first_run(&s.desktop, &s.layout.monitors)?;
        s.install_test_shelf(&root, defaults, false)?;
        assert!(s.desktop.board.frames().is_empty());
        assert!(s.desktop.can_target(0));
        app.check_error()
    })
}

#[test]
fn tab_history_follows_renamed_link_when_a_sibling_reuses_its_name() -> AppResult<()> {
    check::menus::process::private_test(|| {
        use std::fs;
        let root = fixture::fresh_dir("host-history")?;
        let dir = fixture::fresh_dir("host-links")?;
        let [a, b, c, d] = ["A.txt", "B.txt", "C.txt", "D.txt"].map(|n| dir.join(n));
        fs::write(&a, b"link").unwrap();
        fs::hard_link(&a, &b).unwrap();
        let items = [&a, &b].map(|path| Item {
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            source: path.as_os_str().into(),
        });
        let app = Window::new(items.into(), false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let (panel, first, second) = {
            let mut s = app.state.borrow_mut();
            let mut ws = placement::first_run(&s.desktop, &s.layout.monitors)?;
            let panel = ws.panels[0].id;
            let first = ws.panels[0].active;
            let second = ws.add_tab(panel, "其他")?;
            ws.move_items(s.desktop.layout_items(), &[0], Some(first), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            (panel, first, second)
        };
        let run = |cmd| app.run_shelf_command(app.shelf_context(), cmd, &[], at);
        let active = || {
            app.state
                .borrow()
                .desktop
                .board
                .workspace()
                .panel(panel)
                .unwrap()
                .active
        };
        let owner = |path: &std::path::Path| {
            let s = app.state.borrow();
            let i = s
                .items()
                .iter()
                .position(|item| item.source == path)
                .unwrap();
            s.desktop.board.owner(i)
        };
        let rename = |from, to| {
            fs::rename(from, to).unwrap();
            app.rescan(true)
        };
        assert_eq!(owner(&a), Some(first));
        run(Command::Activate(second))?;
        assert_eq!(active(), second);
        rename(&a, &c)?;
        assert_eq!(owner(&c), Some(first));
        rename(&b, &a)?;
        assert_eq!(owner(&c), Some(first));
        run(Command::Undo)?;
        assert_eq!(active(), first);
        assert_eq!(owner(&c), Some(first));
        assert_eq!(owner(&a), None);
        rename(&c, &d)?;
        rename(&a, &c)?;
        run(Command::Redo)?;
        assert_eq!(active(), second);
        assert_eq!(owner(&d), Some(first));
        assert_eq!(owner(&c), None);
        assert_eq!(
            Store::isolated(&root)?.record(),
            Some(app.state.borrow().desktop.board.workspace())
        );
        Store::isolated(&root)?.save(&Workspace::default())?;
        assert!(run(Command::Undo).is_err());
        assert_eq!(active(), second);
        assert_eq!(owner(&d), Some(first));
        let history = session(&mut app.state.borrow_mut().shelf)?.history();
        assert!(history.undo && !history.redo);
        app.check_error()
    })
}

#[test]
fn tab_creation_reuses_first_unused_number_without_renaming_existing_tabs() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-tabs")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let panel = {
            let mut s = app.state.borrow_mut();
            let mut ws = placement::first_run(&s.desktop, &s.layout.monitors)?;
            let panel = ws.panels[0].id;
            ws.rename(ws.panels[0].active, "标签页 1")?;
            let middle = ws.add_tab(panel, "标签页 2")?;
            ws.add_tab(panel, "标签页 3")?;
            ws.remove_tab(middle)?;
            s.install_test_shelf(&root, ws, false)?;
            panel
        };
        app.run_shelf_command(app.shelf_context(), Command::NewTab(panel), &[], at)?;
        let store = Store::isolated(&root)?;
        let p = store.record().unwrap().panel(panel).unwrap();
        assert_eq!(p.active_tab().name, "标签页 2");
        assert_eq!(
            p.tabs
                .iter()
                .map(|tab| tab.name.as_str())
                .collect::<Vec<_>>(),
            ["标签页 1", "标签页 3", "标签页 2"]
        );
        app.check_error()
    })
}

fn show_private(app: &Window) {
    unsafe {
        let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        if !IsWindowVisible(app.hwnd).as_bool() {
            let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        }
        let _ = SetFocus(Some(app.hwnd));
    }
    app.start_theme(menu::Mode::Builtin);
}

#[test]
fn captured_moves_flush_starved_paint_at_latest_position() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("sync-drag-paint")?;
        let (a, b) = (root.join("primary"), root.join("public"));
        for path in [&a, &b] {
            std::fs::create_dir(path).map_err(|e| e.to_string())?;
        }
        let app = Window::check_layer(&a, &b)?;
        let hwnd = app.hwnd;
        let grip = {
            let mut s = app.state.borrow_mut();
            let mut ws = Workspace::default();
            let m = &s.layout.monitors[0];
            let at = placement::at(m, center(m.work), Shape::Grid);
            ws.create(Shape::Grid, "示例", at)?;
            s.install_test_shelf(&root, ws, false)?;
            center(s.desktop.board.frames()[0].grip)
        };
        show_private(&app);
        let origin = app.state.borrow().canvas.bounds;
        let at = |dx| Point {
            x: grip.x - origin.left + dx,
            y: grip.y - origin.top,
        };
        send(hwnd, WM_LBUTTONDOWN, 1, at(0));
        unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
        let pending = || unsafe { GetUpdateRect(hwnd, None, false) }.as_bool();
        let since = || {
            let s = app.state.borrow();
            s.mouse().unpainted_move()
        };
        let first = app.state.borrow().canvas.layer_frame();
        send(hwnd, WM_MOUSEMOVE, 1, at(1));
        assert!(pending() && since().is_none() && app.state.borrow().canvas.matches(first));
        send(hwnd, WM_MOUSEMOVE, 1, at(-48));
        assert!(pending() && since().is_some() && app.state.borrow().canvas.matches(first));
        // Age the first unpainted sample without pumping the queue or
        // relying on scheduler timing. Printing is not a visible upload.
        app.state.borrow().mouse().age_unpainted_move();
        let print = crate::pixels::Dib::new(128, 128)?;
        check::send_owned(hwnd, WM_PRINTCLIENT, print.dc.0 as usize, 0);
        assert!(pending());
        let printed = app.state.borrow().canvas.layer_frame();
        send(hwnd, WM_MOUSEMOVE, 1, at(-96));
        app.check_error()?;
        assert!(!pending() && since().is_none() && unsafe { GetCapture() } == hwnd);
        {
            let s = app.state.borrow();
            assert!(!s.canvas.matches(printed) && s.canvas.layer_frame().dirty.is_none());
            assert_eq!(center(s.desktop.board.frames()[0].grip).x, grip.x - 96);
        }
        send(hwnd, WM_MOUSEMOVE, 1, at(-24));
        assert!(pending());
        unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
        assert!(since().is_none());
        let reverse = app.state.borrow().canvas.layer_frame();
        check::send_owned(hwnd, WM_CANCELMODE, 0, 0);
        assert!(unsafe { GetCapture() }.is_invalid());
        let restored = center(app.state.borrow().desktop.board.frames()[0].grip);
        assert_eq!(restored, grip);
        assert!(!pending() && !app.state.borrow().canvas.matches(reverse));

        send(hwnd, WM_LBUTTONDOWN, 1, at(0));
        send(hwnd, WM_MOUSEMOVE, 1, at(-48));
        send(hwnd, WM_RBUTTONUP, 1, at(24));
        assert!(pending() && since().is_some() && unsafe { GetCapture() } == hwnd);
        unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
        let last = app.state.borrow().canvas.layer_frame();
        send(hwnd, WM_LBUTTONUP, 0, at(96));
        assert!(!pending() && unsafe { GetCapture() }.is_invalid());
        {
            let s = app.state.borrow();
            assert!(!s.canvas.matches(last) && s.canvas.layer_frame().dirty.is_none());
            let landed = center(s.desktop.board.frames()[0].grip);
            assert!(landed.x.abs_diff(grip.x + 96) <= 1);
        }
        // UP can cross the threshold even when the sole MOVE was jitter.
        send(hwnd, WM_LBUTTONDOWN, 1, at(96));
        unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
        let landed = app.state.borrow().canvas.layer_frame();
        send(hwnd, WM_MOUSEMOVE, 1, at(97));
        assert!(pending() && since().is_none());
        send(hwnd, WM_LBUTTONUP, 0, at(0));
        assert!(!pending() && unsafe { GetCapture() }.is_invalid());
        {
            let s = app.state.borrow();
            assert!(!s.canvas.matches(landed) && s.canvas.layer_frame().dirty.is_none());
            let back = center(s.desktop.board.frames()[0].grip);
            assert!(back.x.abs_diff(grip.x) <= 1);
        }
        app.check_error()
    })
}

// Enqueue Escape only on this non-input desktop's own HWND. A no-op click
// must not pass as a cancelled menu: the nested pump must consume the key.
fn cancel_menu(app: &Window, open: impl FnOnce()) -> AppResult<()> {
    unsafe {
        PostMessageW(
            Some(app.hwnd),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(1),
        )
        .map_err(error)?;
    }
    open();
    let mut pending = MSG::default();
    assert!(
        !unsafe {
            PeekMessageW(
                &mut pending,
                Some(app.hwnd),
                WM_KEYDOWN,
                WM_KEYDOWN,
                PM_NOREMOVE,
            )
        }
        .as_bool()
    );
    assert!(app.last_error.borrow().is_none());
    app.check_error()
}

#[test]
fn night_local_colors_initialized_only_on_creation() -> AppResult<()> {
    check::menus::process::private_test(|| {
        use ui_core::Design;
        let root = fixture::fresh_dir("host-colors")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let theme = Design::Night.colors(true);
        let verify = |ws: &Workspace| {
            assert_eq!(ws.panels.len(), 2);
            for panel in &ws.panels {
                assert_eq!(panel.style.tint, theme.soft);
                assert_eq!(panel.style.accent, theme.accent);
            }
        };
        {
            let mut s = app.state.borrow_mut();
            s.desktop.board.set_design(Design::Night);
            verify(&placement::first_run(&s.desktop, &s.layout.monitors)?);
            s.install_test_shelf(&root, Workspace::default(), false)?;
        }
        for layout in [Shape::Grid, Shape::Dock] {
            app.run_shelf_command(app.shelf_context(), Command::Create(layout), &[], at)?;
        }
        let stored = Store::isolated(&root)?;
        verify(stored.record().unwrap());
        let mut s = app.state.borrow_mut();
        s.desktop.board.set_design(Design::Day);
        assert_eq!(s.desktop.board.workspace(), stored.record().unwrap());
        Ok(())
    })
}

#[test]
fn hidden_creation_and_locate_only_show_on_success() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-hidden")?;
        let app = Window::new(vec![item(&root)?], false)?;
        show_private(&app);
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let dir = {
            let mut s = app.state.borrow_mut();
            s.install_test_shelf(&root, Workspace::default(), false)?;
            s.root()
        };
        let visible = || app.state.borrow().desktop.view().visible;
        let hide = || -> AppResult<()> {
            assert!(visible());
            app.state
                .borrow_mut()
                .desktop
                .apply(LayoutAction::Visible)?;
            Ok(())
        };
        let execute = |action| {
            let ctx = app.shelf_context();
            app.settings.in_menu(|| {
                app.dispatch(
                    crate::command::Request::bind(
                        menu::Action::Shelf(action),
                        &dir,
                        &[],
                        ctx.revision,
                    ),
                    Some((ctx, at)),
                )
            })
        };
        let run = |cmd| app.run_shelf_command(app.shelf_context(), cmd, &[], at);
        hide()?;
        cancel_menu(&app, || {
            app.perform(Mode::Menu, || execute(ShelfAction::Manage))
        })?;
        assert!(!visible() && Store::isolated(&root)?.record().is_none());
        execute(ShelfAction::CreateBox)?;
        assert!(visible());
        let first = app.state.borrow().desktop.board.workspace().panels[0].clone();
        run(Command::Collapse(first.id, true))?;
        hide()?;
        run(Command::Create(Shape::Dock))?;
        assert!(visible());
        hide()?;
        run(Command::Activate(first.active))?;
        assert!(visible());
        {
            let d = &app.state.borrow().desktop;
            let top = d.board.frames().last().unwrap();
            assert_eq!(top.id, first.id);
            assert!(!top.collapsed);
        }
        hide()?;
        let revision = app.state.borrow().desktop.revision();
        Store::isolated(&root)?.save(&Workspace::default())?;
        assert!(execute(ShelfAction::CreateDock).is_err());
        assert!(!visible());
        let d = &app.state.borrow().desktop;
        assert_eq!(d.revision(), revision);
        assert_eq!(d.board.workspace().panels.len(), 2);
        app.check_error()
    })
}

#[test]
fn collect_reveals_the_added_item_in_a_full_auto_folded_tab() -> AppResult<()> {
    collect_and_reveal(false)
}

#[test]
fn animated_collect_reveals_the_added_item_in_a_full_auto_folded_tab() -> AppResult<()> {
    collect_and_reveal(true)
}

fn collect_and_reveal(animate: bool) -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-reveal")?;
        let mut items = Vec::new();
        for i in 0..12 {
            let name = format!("item-{i}.txt");
            let path = root.join(&name);
            std::fs::write(&path, b"fixture").map_err(|e| e.to_string())?;
            items.push(Item {
                name,
                source: path.into(),
            });
        }
        let app = Window::new(items, false)?;
        let at = screen(app.hwnd, Point { x: 40, y: 40 })?;
        let (tab, selected) = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1280,
                bottom: 800,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let mut ws = Workspace::default();
            let panel = ws.create(
                Shape::List,
                "资料",
                crate::shelf::Placement {
                    screen: "main".into(),
                    x: 480,
                    y: 90,
                    width: 224,
                    height: 142,
                },
            )?;
            let target = ws.panel_mut(panel).unwrap();
            target.style.auto_collapse = true;
            target.style.delay_ms = 0;
            let tab = target.active;
            ws.move_items(
                s.desktop.layout_items(),
                &(0..11).collect::<Vec<_>>(),
                Some(tab),
                0,
            )?;
            s.install_test_shelf(&root, ws, animate)?;
            assert!(s.desktop.board.frames()[0].collapsed);
            s.desktop.select_item(11);
            (tab, s.targets())
        };
        app.run_shelf_command(app.shelf_context(), Command::Collect(tab), &selected, at)?;
        let revision = {
            let d = &mut app.state.borrow_mut().desktop;
            let frame = &d.board.frames()[0];
            assert!(!frame.collapsed && frame.scroll.is_some());
            if animate {
                assert!(!d.can_target(11) && d.selection().next().is_none());
                d.board
                    .tick(Duration::from_millis(frame.style.duration_ms as u64));
                d.sync_board();
            }
            assert!(d.can_target(11) && d.selection().eq([11]));
            assert_eq!(d.hit(center(d.icon_frame(11).icon)), Some(11));
            assert_eq!(d.board.owner(11), Some(tab));
            d.board.tick(Duration::from_secs(2));
            d.sync_board();
            assert!(d.board.frames()[0].collapsed);
            assert!(d.selection().next().is_none());
            d.board.revision()
        };
        app.run_shelf_command(app.shelf_context(), Command::Activate(tab), &[], at)?;
        let d = &mut app.state.borrow_mut().desktop;
        assert_eq!(d.board.revision(), revision);
        if animate {
            d.board.tick(Duration::from_millis(
                d.board.frames()[0].style.duration_ms as u64,
            ));
            d.sync_board();
        }
        assert!(d.can_target(11));
        assert!(d.selection().next().is_none());
        assert_eq!(Store::isolated(&root)?.record(), Some(d.board.workspace()));
        app.check_error()
    })
}

#[test]
fn container_context_routes_panel_and_stored_file_separately() -> AppResult<()> {
    check::menus::process::private_test(|| {
        for shape in [Shape::Grid, Shape::Dock] {
            let root = fixture::fresh_dir("sync")?;
            let primary = root.join("primary");
            let public = root.join("public");
            for dir in [&primary, &public] {
                std::fs::create_dir(dir).map_err(|e| e.to_string())?;
            }
            // Same leaf in both roots: a filename-only lookup is insufficient.
            let other = item(&primary)?;
            let file = item(&public)?;
            let app = Window::isolated_roots(&primary, &public, vec![])?;
            show_private(&app);
            let (panel, grip, icon, id) = {
                let mut s = app.state.borrow_mut();
                let index = |item: &Item| {
                    s.items()
                        .iter()
                        .position(|i| i.source == item.source)
                        .unwrap()
                };
                let (prior, id) = (index(&other), index(&file));
                let mut ws = Workspace::default();
                let panel = ws.create(
                    shape,
                    "资料",
                    crate::shelf::Placement {
                        screen: s.layout.monitors[0].id.clone(),
                        x: 220,
                        y: 100,
                        width: 320,
                        height: 180,
                    },
                )?;
                let tab = ws.panel(panel).unwrap().active;
                ws.move_items(s.desktop.layout_items(), &[id], Some(tab), 0)?;
                s.install_test_shelf(&root, ws, false)?;
                s.desktop.select_item(prior);
                let d = &s.desktop;
                let grip = center(d.board.frames()[0].grip);
                let icon = center(d.icon_frame(id).icon);
                assert_eq!(s.panel_at(grip), Some(panel));
                assert_eq!(s.panel_at(icon), None);
                assert_eq!(d.board.hit(icon).unwrap().part, Part::Item(id));
                (panel, grip, icon, id)
            };
            for (point, owner, expected) in [(grip, Some(panel), &other), (icon, None, &file)] {
                send(app.hwnd, WM_RBUTTONDOWN, 2, point);
                {
                    let s = app.state.borrow();
                    assert!(s.mouse().held());
                    assert_eq!(s.mouse().panel(), owner);
                    if owner.is_none() {
                        assert_eq!(s.desktop.pressed(), Some(id));
                    }
                }
                cancel_menu(&app, || send(app.hwnd, WM_RBUTTONUP, 0, point))?;
                let targets = app.state.borrow().targets();
                assert_eq!(targets.len(), 1);
                assert_eq!(targets[0].source, expected.source);
                let parent = targets[0].parent_directory()?;
                assert_eq!(
                    parent.source,
                    if owner.is_some() { &primary } else { &public }.as_os_str()
                );
                eprintln!(
                    "{shape:?} panel={owner:?} selection={:?} parent={:?}",
                    std::path::Path::new(&targets[0].source)
                        .strip_prefix(&root)
                        .unwrap(),
                    std::path::Path::new(&parent.source)
                        .strip_prefix(&root)
                        .unwrap()
                );
            }
        }
        Ok(())
    })
}

#[test]
fn cancelling_more_on_a_lower_panel_preserves_order_storage_and_redo() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-more")?;
        let app = Window::new(vec![item(&root)?], false)?;
        show_private(&app);
        let (lower, upper, more) = {
            let mut s = app.state.borrow_mut();
            let mut ws = Workspace::default();
            let place = |y| crate::shelf::Placement {
                screen: s.layout.monitors[0].id.clone(),
                x: 12,
                y,
                width: 220,
                height: 116,
            };
            let lower = ws.create(Shape::Grid, "下层", place(10))?;
            let upper = ws.create(Shape::Grid, "上层", place(156))?;
            s.install_test_shelf(&root, ws, false)?;
            let board = &s.desktop.board;
            let more = center(board.frames()[0].more.unwrap());
            assert_eq!(board.hit(more).unwrap().part, Part::More);
            (lower, upper, more)
        };
        let cancel = || -> AppResult<()> {
            let original = app.state.borrow().desktop.board.workspace().clone();
            assert_eq!(original.panels.last().unwrap().id, upper);
            let revision = app.state.borrow().desktop.board.revision();
            send(app.hwnd, WM_LBUTTONDOWN, 1, more);
            assert!(app.state.borrow().desktop.board.capturing());
            cancel_menu(&app, || send(app.hwnd, WM_LBUTTONUP, 0, more))?;
            let s = app.state.borrow();
            assert_eq!(s.desktop.board.revision(), revision);
            assert_eq!(*s.desktop.board.workspace(), original);
            Ok(())
        };
        cancel()?;
        assert!(Store::isolated(&root)?.record().is_none());
        let at = screen(app.hwnd, more)?;
        let run = |cmd| app.run_shelf_command(app.shelf_context(), cmd, &[], at);
        run(Command::NewTab(lower))?;
        run(Command::Undo)?;
        let before = Store::isolated(&root)?;
        cancel()?;
        assert_eq!(Store::isolated(&root)?.record(), before.record());
        run(Command::Redo)?;
        assert_eq!(
            app.state
                .borrow()
                .desktop
                .board
                .workspace()
                .panel(lower)
                .unwrap()
                .tabs
                .len(),
            2
        );
        app.check_error()
    })
}

#[test]
fn details_header_sort_and_both_horizontal_inputs_use_the_installed_board() -> AppResult<()> {
    check::menus::process::private_test(|| {
        use crate::model::Sort;
        let root = fixture::fresh_dir("host-details")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let (panel, tab) = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1024,
                bottom: 768,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let mut ws = Workspace::default();
            let id = ws.create(
                Shape::Details,
                "资料",
                crate::shelf::Placement {
                    screen: "main".into(),
                    x: 50,
                    y: 60,
                    width: 320,
                    height: 220,
                },
            )?;
            let tab = ws.panel(id).unwrap().active;
            ws.move_items(s.desktop.layout_items(), &[0], Some(tab), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            (id, tab)
        };
        let frame = || app.state.borrow().desktop.board.frames()[0].clone();
        let start = frame();
        let p = center(start.details().unwrap().columns[0].1);
        for order in [Sort::Name, Sort::NameDescending] {
            send(app.hwnd, WM_LBUTTONDOWN, 1, p);
            send(app.hwnd, WM_LBUTTONUP, 0, p);
            assert_eq!(frame().sort, Some(order));
            assert_eq!(
                Store::isolated(&root)?
                    .record()
                    .unwrap()
                    .panel(panel)
                    .unwrap()
                    .active_tab()
                    .sort,
                Some(order)
            );
        }
        let pos = screen(app.hwnd, center(start.slots[0].bounds))?;
        let at = Point { x: pos.x, y: pos.y };
        send(app.hwnd, WM_MOUSEHWHEEL, 120 << 16, at);
        let offset = frame().details().unwrap().offset;
        assert!(offset > 0);
        send(app.hwnd, WM_MOUSEWHEEL, (120 << 16) | 4, at);
        assert_eq!(frame().details().unwrap().offset, 0);
        let split = start.details().unwrap().split();
        let from = Point { x: split, ..p };
        let to = Point { x: split + 32, ..p };
        send(app.hwnd, WM_LBUTTONDOWN, 1, from);
        send(app.hwnd, WM_MOUSEMOVE, 1, to);
        assert_eq!(frame().details().unwrap().split(), to.x);
        send(app.hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, Point::default());
        assert_eq!(frame().details().unwrap().split(), split);
        send(app.hwnd, WM_LBUTTONDOWN, 1, from);
        send(app.hwnd, WM_LBUTTONUP, 0, to);
        assert_eq!(frame().details().unwrap().split(), to.x);
        assert_eq!(frame().sort, Some(Sort::NameDescending));
        let saved = Store::isolated(&root)?
            .record()
            .unwrap()
            .panel(panel)
            .unwrap()
            .active_tab()
            .widths;
        assert_eq!(saved, frame().widths);
        let mut s = app.state.borrow_mut();
        s.apply_shelf_command(Command::Heading(panel, false), &[], p)?;
        assert_eq!(s.desktop.board.frames()[0].content.top, start.grip.bottom);
        assert_eq!(s.desktop.board.owner(0), Some(tab));
        Ok(())
    })
}

#[test]
fn details_folder_worker_tracks_live_rows_and_size_sort_without_touching_rules() -> AppResult<()> {
    check::menus::process::private_test(|| {
        use crate::model::Sort;
        let root = fixture::fresh_dir("host-folder-sizes")?;
        let folder = root.join("docs");
        std::fs::create_dir_all(folder.join("inner")).unwrap();
        let file = folder.join("inner/readme");
        std::fs::write(&file, [0; 3]).unwrap();
        let app = Window::new(
            vec![
                Item {
                    name: "docs".into(),
                    source: folder.into(),
                },
                item(&root)?,
            ],
            false,
        )?;
        let (id, tab) = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1024,
                bottom: 768,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let mut ws = Workspace::default();
            let id = ws.create(
                Shape::Details,
                "项目",
                crate::shelf::Placement {
                    screen: "main".into(),
                    x: 30,
                    y: 30,
                    width: 500,
                    height: 210,
                },
            )?;
            let tab = ws.panel(id).unwrap().active;
            ws.move_items(s.desktop.layout_items(), &[0, 1], Some(tab), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            s.apply_shelf_command(Command::ToggleColumn(id, Sort::Size), &[], Point::default())?;
            assert!(!s.poll_folder_sizes(true, Instant::now()));
            s.apply_shelf_command(
                Command::SortPage(tab, Some(Sort::Size)),
                &[],
                Point::default(),
            )?;
            (id, tab)
        };
        let wait = |bytes| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let mut s = app.state.borrow_mut();
                s.poll_folder_sizes(true, Instant::now());
                if s.desktop.board.folder_size(0) == Some(bytes) {
                    break;
                }
                drop(s);
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(25));
            }
        };
        wait(3);
        assert_eq!(app.state.borrow().desktop.board.page_items(tab), [0, 1]);
        std::fs::write(file, [0; 72]).unwrap();
        wait(72);
        let mut s = app.state.borrow_mut();
        assert_eq!(s.desktop.board.page_items(tab), [1, 0]);
        assert_eq!(s.desktop.layout_items()[0].size, None);
        s.apply_shelf_command(Command::ToggleColumn(id, Sort::Size), &[], Point::default())?;
        assert_eq!(s.desktop.board.folder_size(0), Some(72));
        Ok(())
    })
}

#[test]
fn ctrl_wheel_routes_to_hovered_shelf_and_commits_whole_steps_only() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-view-wheel")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let (panel, at, desktop_size) = {
            let mut s = app.state.borrow_mut();
            let bounds = Rect {
                left: 0,
                top: 0,
                right: 1024,
                bottom: 768,
            };
            s.resize(Layout {
                bounds,
                monitors: vec![Monitor {
                    id: "main".into(),
                    work: bounds,
                    dpi: 96,
                }],
            })?;
            let mut ws = Workspace::default();
            let id = ws.create(
                Shape::Details,
                "文件",
                crate::shelf::Placement {
                    screen: "main".into(),
                    x: 50,
                    y: 60,
                    width: 520,
                    height: 390,
                },
            )?;
            let tab = ws.panel(id).unwrap().active;
            ws.move_items(s.desktop.layout_items(), &[0], Some(tab), 0)?;
            s.install_test_shelf(&root, ws, false)?;
            let at = center(s.desktop.board.frames()[0].slots[0].icon);
            (id, at, s.desktop.view().size)
        };
        let pos = screen(app.hwnd, at)?;
        let wheel = |delta: i16| {
            send(
                app.hwnd,
                WM_MOUSEWHEEL,
                ((delta as u16 as usize) << 16) | 8,
                Point { x: pos.x, y: pos.y },
            )
        };
        let style = || {
            app.state
                .borrow()
                .desktop
                .board
                .workspace()
                .panel(panel)
                .unwrap()
                .style
        };
        wheel(-60);
        assert!(Store::isolated(&root)?.record().is_none());
        wheel(-60);
        assert_eq!((style().layout, style().icon_size), (Shape::Grid, 192));
        assert_eq!(
            Store::isolated(&root)?
                .record()
                .unwrap()
                .panel(panel)
                .unwrap()
                .style,
            style()
        );
        wheel(120);
        assert_eq!(style().layout, Shape::Details);
        wheel(240);
        assert_eq!(style().layout, Shape::Columns);
        assert_eq!(app.state.borrow().desktop.view().size, desktop_size);
        app.run_shelf_command(app.shelf_context(), Command::Undo, &[], pos)?;
        assert_eq!(style().layout, Shape::Details);
        Ok(())
    })
}

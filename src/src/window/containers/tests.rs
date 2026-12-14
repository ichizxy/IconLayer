//! No global input or daily source. Send only to our own preview, hidden
//! for item gestures so that release exercises the non-OLE path.
mod focus;
mod journey;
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
            assert!(!s.desktop.board.capturing() && s.press.is_none());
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
            assert!(!s.desktop.dragging() && s.press.is_none());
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
            app.execute_request(
                menu::Action::Shelf(action),
                &dir,
                ctx.revision,
                Some((ctx, items, at)),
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

fn show_private(app: &Window) {
    unsafe {
        let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        if !IsWindowVisible(app.hwnd).as_bool() {
            let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
        }
        let _ = SetFocus(Some(app.hwnd));
    }
    app.menu_mode.set(menu::Mode::Builtin);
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
                app.execute_request(
                    menu::Action::Shelf(action),
                    &dir,
                    ctx.revision,
                    Some((ctx, &[], at)),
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

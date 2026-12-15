use super::*;
use crate::ole::{Hit, Host};

// The first paint can contain a transparent slot. Neither the command
// selection nor the UIA projection can address it until it accepts hits.
fn settle(app: &Window) {
    {
        let s = app.state.borrow();
        let d = &s.desktop;
        let slot = d.board.slot(0).unwrap();
        assert_eq!(slot.alpha, 0);
        assert_eq!(d.hit(center(slot.icon)), None);
        assert!(s.targets().is_empty());
        assert_eq!((d.focus(), d.selection_anchor()), (None, None));
    }
    assert!(app.access_data().unwrap().icons.is_empty());
    assert!(app.shelf_frame.get().is_some());
    app.shelf_frame
        .set(Some(Instant::now() - Duration::from_secs(1)));
    check::send_owned(app.hwnd, WM_TIMER, FRAME_TIMER, 0);
    let s = app.state.borrow();
    let d = &s.desktop;
    assert_eq!(d.hit(center(d.icon_frame(0).icon)), Some(0));
    assert_eq!(s.targets(), [s.bind(0)]);
    assert_eq!((d.focus(), d.selection_anchor()), (Some(0), Some(0)));
    let view = app.access_data().unwrap();
    assert_eq!(view.icons.len(), 1);
    assert!(view.icons[0].selected && view.icons[0].focused);
}

#[test]
fn animated_menu_create_and_internal_ole_drop_retain_selection() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let root = fixture::fresh_dir("host-focus")?;
        let app = Window::new(vec![item(&root)?], false)?;
        let at = screen(app.hwnd, Point { x: 240, y: 96 })?;
        let (dir, items) = {
            let mut s = app.state.borrow_mut();
            s.install_test_shelf(&root, Workspace::default(), true)?;
            s.desktop.select_item(0);
            (s.root(), s.targets())
        };
        let ctx = app.shelf_context();
        app.dispatch(
            crate::command::Request::bind(
                menu::Action::Shelf(ShelfAction::CreateBox),
                &dir,
                &items,
                ctx.revision,
            ),
            Some((ctx, at)),
        )?;
        settle(&app);

        app.run_shelf_command(app.shelf_context(), Command::Create(Shape::Dock), &[], at)?;
        let (client, names) = {
            let mut s = app.state.borrow_mut();
            let bounds = s.layout.bounds;
            let d = &mut s.desktop;
            d.board.tick(Duration::from_secs(1));
            d.sync_board();
            let to = center(d.board.frames().last().unwrap().content);
            d.down(center(d.icon_frame(0).icon), Mods::default());
            d.move_to(to);
            assert!(d.dragging());
            let client = Point {
                x: to.x - bounds.left,
                y: to.y - bounds.top,
            };
            (client, s.selection())
        };
        let hit = app.state.hit(client, true);
        assert!(matches!(
            hit,
            Hit::Shelf {
                target: Some(_),
                ..
            }
        ));
        assert!(app.state.commit(client, &hit, &names));
        app.finish_drop()?;
        app.redraw();
        settle(&app);
        app.check_error()
    })
}

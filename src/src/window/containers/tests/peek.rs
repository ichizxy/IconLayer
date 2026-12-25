//! Replay CS_DBLCLKS on the private HWND. A miniature is panel artwork,
//! even when expansion puts an actionable file under the same pixel.
use super::*;

// The 120-DPI preview and full grid share this client pixel.
const AT: Point = Point { x: 216, y: 110 };

fn preview(animate: bool) -> AppResult<Window> {
    let root = fixture::fresh_dir("host-peek")?;
    let mut items = Vec::new();
    for name in ["项目", "日程", "海岸", "归档"] {
        let path = root.join(format!("{name}.txt"));
        std::fs::write(&path, b"sample").map_err(|e| e.to_string())?;
        items.push(Item {
            name: name.into(),
            source: path.into(),
        });
    }
    let source = Source::new(&items, false)?;
    let mut app = Window::build(items, source, None, false, false, None, true)?;
    app.0.controls = Controls::Interactive;
    show_private(&app);
    let mut s = app.state.borrow_mut();
    s.single_click = false;
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 970,
        bottom: 550,
    };
    s.resize(Layout {
        bounds,
        monitors: vec![Monitor {
            id: "preview".into(),
            work: bounds,
            dpi: 120,
        }],
    })?;
    let mut ws = Workspace::default();
    let grid = ws.create(
        Shape::Grid,
        "工作",
        crate::shelf::Placement {
            screen: "preview".into(),
            x: 40,
            y: 36,
            width: 384,
            height: 224,
        },
    )?;
    let panel = ws.panel_mut(grid).unwrap();
    panel.collapsed = true;
    let tab = panel.active;
    ws.add_tab(grid, "图库")?;
    ws.activate(tab)?;
    ws.move_items(s.desktop.layout_items(), &[0, 1, 2, 3], Some(tab), 0)?;
    s.install_test_shelf(&root, ws, animate)?;
    s.desktop.board.set_design(crate::settings::Design::Day);
    drop(s);
    hover(&app);
    Ok(app)
}

fn hover(app: &Window) {
    let grip = center(app.state.borrow().desktop.board.frames()[0].grip);
    send(app.hwnd, WM_MOUSEMOVE, 0, grip);
    settle(app);
    send(app.hwnd, WM_MOUSEMOVE, 0, AT);
    let d = &app.state.borrow().desktop;
    let mini = d.board.frames()[0].paint.peek[2];
    assert!(mini.id == 2 && mini.icon.contains(AT), "{mini:?}");
    assert_eq!(d.hit(AT), None);
    assert_eq!(d.board.hit(AT).unwrap().part, Part::Grip);
}

fn settle(app: &Window) {
    let d = &mut app.state.borrow_mut().desktop;
    let ms = d.board.frames()[0].style.duration_ms;
    d.board.tick(Duration::from_millis(ms as u64));
    d.sync_board();
}

fn expand(app: &Window) {
    send(app.hwnd, WM_LBUTTONDOWN, 1, AT);
    assert!(app.state.borrow().mouse().panel().is_some());
    send(app.hwnd, WM_LBUTTONUP, 0, AT);
    settle(app);
    assert_eq!(app.state.borrow().desktop.hit(AT), Some(1));
}

// Never release a pending open, rename or context menu.
fn intent(app: &Window, msg: u32, flags: usize, at: Point) -> Option<&'static str> {
    send(app.hwnd, msg, flags, at);
    let result = {
        let s = app.state.borrow();
        s.mouse().held().then(|| match s.mouse().pending_click() {
            Some(Click::Open(_)) => "open",
            Some(Click::Rename(_)) => "rename",
            None => "press",
        })
    };
    if result.is_some() {
        app.cancel();
    }
    assert!(unsafe { GetCapture() }.is_invalid());
    result
}

#[test]
fn expanding_peek_does_not_double_click_a_new_file() -> AppResult<()> {
    check::menus::process::private_test(|| {
        for animate in [false, true] {
            let app = preview(animate)?;
            expand(&app);
            let action = intent(&app, WM_LBUTTONDBLCLK, 1, AT);
            assert_eq!(action, None, "animate={animate}");
            assert!(app.state.borrow().desktop.selection().next().is_none());
            send(app.hwnd, WM_LBUTTONUP, 0, AT);

            // The very next ordinary DOWN starts a genuine file gesture.
            send(app.hwnd, WM_LBUTTONDOWN, 1, AT);
            assert!(app.state.borrow().mouse().pending_click().is_none());
            send(app.hwnd, WM_LBUTTONUP, 0, AT);
            assert!(app.state.borrow().desktop.selection().eq([1]));
            assert_eq!(intent(&app, WM_LBUTTONDBLCLK, 1, AT), Some("open"));
            let label = center(app.state.borrow().desktop.icon_frame(1).label);
            assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), Some("rename"));
            app.state
                .borrow_mut()
                .desktop
                .key(Key::Escape, Mods::default());
            assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, label), Some("press"));
            // A cancelled first press cannot arm a later double click.
            assert_eq!(intent(&app, WM_LBUTTONDBLCLK, 1, label), Some("press"));
            app.state
                .borrow_mut()
                .desktop
                .key(Key::Escape, Mods::default());
            send(app.hwnd, WM_LBUTTONDOWN, 1, label);
            send(app.hwnd, WM_LBUTTONUP, 0, label);
            assert_eq!(intent(&app, WM_LBUTTONDBLCLK, 1, label), Some("rename"));
            for flags in [5, 9] {
                assert_eq!(intent(&app, WM_LBUTTONDOWN, flags, label), Some("press"));
            }
            app.check_error()?;
        }
        Ok(())
    })
}

#[test]
fn cancelled_panel_press_is_scoped_to_its_button_and_pair() -> AppResult<()> {
    check::menus::process::private_test(|| {
        let app = preview(false)?;
        app.state.borrow_mut().single_click = true;
        send(app.hwnd, WM_RBUTTONDOWN, 2, AT);
        assert!(app.state.borrow().mouse().panel().is_some());
        check::send_owned(app.hwnd, WM_CANCELMODE, 0, 0);
        assert!(!app.state.borrow().mouse().held());
        hover(&app); // Cancellation dismisses the transient strip.
        expand(&app);
        assert_eq!(intent(&app, WM_RBUTTONDBLCLK, 2, AT), None);
        assert_eq!(intent(&app, WM_LBUTTONDOWN, 1, AT), Some("open"));
        assert_eq!(intent(&app, WM_RBUTTONDOWN, 2, AT), Some("press"));
        app.check_error()
    })
}

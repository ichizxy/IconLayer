use super::*;
use crate::{check::menus::with_keys, menu::catalog::tests::shellcheck};
use std::cell::Cell;

fn item(token: usize) -> Row {
    Row {
        label: "命令".into(),
        enabled: true,
        command: Some(token),
        ..Row::default()
    }
}

// Reproduce a keyboard message with the cursor resting over a known row,
// without moving the system cursor or posting to any other window.
fn key_at(menu: &mut Session, key: VIRTUAL_KEY, point: Point) -> AppResult<()> {
    let msg = MSG {
        hwnd: menu.owner,
        message: WM_KEYDOWN,
        wParam: WPARAM(key.0 as usize),
        lParam: LPARAM(1),
        pt: POINT {
            x: point.x,
            y: point.y,
        },
        ..MSG::default()
    };
    with_keys(&[], || {
        let before = menu.trace_before(Some(&msg));
        assert_eq!(menu.key(&msg, &|| true)?, Continue(()));
        menu.trace_after(before);
        Ok(())
    })
}

#[test]
fn lazy_popup_preserves_stale_item_after_open() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("StalePopup", |owner| {
            let dir = crate::fixture::fresh_dir("sync")?;
            let path = dir.join("item.txt");
            std::fs::write(&path, b"original").unwrap();
            let bound = crate::snapshot::Bound::capture(&path)?;
            let rows = [Row {
                label: "动态".into(),
                enabled: true,
                lazy: Some(7),
                ..Row::default()
            }];
            let local = Cell::new(false);
            let load = |id| {
                assert_eq!(id, 7);
                assert!(!local.get());
                bound.validate()?;
                Ok(vec![item(1)])
            };
            let native = |_, _| {
                if local.get() {
                    bound.validate()?;
                }
                Ok(super::super::Local::Paint)
            };
            let mut menu = Session::open(
                owner,
                POINT { x: 60, y: 60 },
                &rows,
                Style(desktop_settings::Mode::Custom),
            )?
            .with_loader(&load)
            .with_local(&native);
            assert!(bound.valid());
            std::fs::rename(&path, dir.join("original.txt")).unwrap();
            std::fs::write(&path, b"replacement").unwrap();
            for use_native in [false, true] {
                local.set(use_native);
                // The window lease remains valid; only the bound file changed.
                let result = menu.expand(0, 0, true, &|| true);
                let failure = result.unwrap_err();
                assert_eq!(failure, bound.validate().unwrap_err());
                assert_eq!(menu.stack.len(), 1);
                assert_eq!(failure.diagnostic_code(), "stale_item");
            }
            Ok(())
        })
    })
}

#[test]
fn private_navigation_input_ownership() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        shellcheck::with_owner("NavigationInput", |owner| {
            let rows = [
                Row {
                    label: "标题".into(),
                    ..Row::default()
                },
                Row {
                    enabled: false,
                    ..item(0)
                },
                item(1),
                Row::default(),
                Row {
                    label: "动态".into(),
                    enabled: true,
                    lazy: Some(7),
                    ..Row::default()
                },
                Row {
                    enabled: false,
                    ..item(2)
                },
            ];
            let loads = Cell::new(0);
            let closes = Cell::new(0);
            let load = |id| {
                assert_eq!(id, 7);
                loads.set(loads.get() + 1);
                Ok(vec![Row::default(), item(10 + loads.get())])
            };
            let close = |id| {
                assert_eq!(id, 7);
                closes.set(closes.get() + 1);
                Ok(())
            };
            let mut m = Session::open(
                owner,
                POINT { x: 60, y: 60 },
                &rows,
                Style(desktop_settings::Mode::Custom),
            )?
            .with_loader(&load)
            .with_close(&close);
            let root = m.stack[0].hwnd;
            m.trace_route(&[4, 1]);
            m.trace_target(0, 4);
            assert_eq!(m.stack[0].panel.layout.selected, None);
            // Negative control: a raw posted Home while Ctrl/Alt is down is
            // *not* an unmodified Home. The driver must restore that state.
            for modifier in [VK_CONTROL, VK_MENU] {
                with_keys(&[modifier], || -> AppResult<()> {
                    let before = m.stack[0].panel.layout.selected;
                    assert_eq!(
                        m.post(&|| true, root, WM_KEYDOWN, VK_HOME.0 as usize, 1)?,
                        Continue(())
                    );
                    assert_eq!(m.stack[0].panel.layout.selected, before);
                    for (key, i) in [
                        (VK_HOME, 2),
                        (VK_DOWN, 4),
                        (VK_DOWN, 2),
                        (VK_UP, 4),
                        (VK_UP, 2),
                        (VK_END, 4),
                    ] {
                        assert_eq!(m.press_key(&|| true, key)?, Continue(()));
                        assert_eq!(m.stack[0].panel.layout.selected, Some(i));
                    }
                    assert_eq!(key_down(VK_CONTROL), modifier == VK_CONTROL);
                    assert_eq!(key_down(VK_MENU), modifier == VK_MENU);
                    Ok(())
                })?;
            }
            let center = |r: Rect| Point {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let branch = center(m.stack[0].panel.layout.item(4));
            let leaf = center(m.stack[0].panel.layout.item(2));
            key_at(&mut m, VK_HOME, leaf)?;
            assert_eq!(m.pointer(0, WM_MOUSEMOVE, branch)?, Continue(()));
            assert!(matches!(m.hover, Some((_, Hover::Expand(0, 4)))));
            key_at(&mut m, VK_HOME, branch)?;
            assert_eq!(m.pointer(0, WM_MOUSEMOVE, branch)?, Continue(()));
            assert!(m.hover.is_none() && m.stack[0].panel.layout.selected == Some(2));
            let moved = Point {
                x: branch.x + 1,
                ..branch
            };
            assert_eq!(m.pointer(0, WM_MOUSEMOVE, moved)?, Continue(()));
            assert!(matches!(m.hover, Some((_, Hover::Expand(0, 4)))));
            assert_eq!(m.stack[0].panel.layout.selected, Some(4));

            key_at(&mut m, VK_RIGHT, leaf)?;
            assert_eq!(m.pointer(0, WM_MOUSEMOVE, leaf)?, Continue(()));
            assert!(m.hover.is_none() && m.stack.len() == 2);
            assert_eq!(m.stack[1].panel.layout.selected, Some(1));
            key_at(&mut m, VK_ESCAPE, branch)?;
            assert_eq!(m.pointer(0, WM_MOUSEMOVE, branch)?, Continue(()));
            assert!(m.hover.is_none() && m.stack.len() == 1);
            assert_eq!((loads.get(), closes.get()), (1, 1));
            // A click takes ownership even at the same pixel. A key between
            // down and up disarms that click without losing its release.
            key_at(&mut m, VK_END, leaf)?;
            assert_eq!(m.pointer(0, WM_LBUTTONDOWN, leaf)?, Continue(()));
            assert_eq!(m.stack[0].panel.layout.selected, Some(2));
            key_at(&mut m, VK_END, leaf)?;
            assert_eq!(m.pointer(0, WM_LBUTTONUP, leaf)?, Continue(()));
            assert!(m.held.is_none() && m.press.is_none());
            assert_eq!(m.press_key(&|| true, VK_RIGHT)?, Continue(()));
            m.trace_target(1, 1);
            assert_eq!(m.press_key(&|| true, VK_RETURN)?, Break(Some(12)));
            assert_eq!((loads.get(), closes.get()), (2, 1));
            m.trace_finish(false);
            Ok(())
        })
    })
}

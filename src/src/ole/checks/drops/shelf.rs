//! Deliver directly to the registered COM target on a private desktop.
//! Coordinates here are physical; only the OLE boundary takes client pixels.
use super::*;
use crate::shelf::{Layout, Placement, Workspace};
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE};

const LEFT: i32 = -2560;

fn client(p: Point) -> Point {
    Point {
        x: p.x - LEFT,
        y: p.y,
    }
}

#[derive(Debug)]
enum End {
    Move,
    EdgeScroll,
    DifferentGap(Point),
    DifferentKeys,
    DifferentSource,
    CancelMenu,
    MissingKey,
}

fn drag(app: &SurfaceWindow, to: Point, keys: MODIFIERKEYS_FLAGS, end: End) -> AppResult<()> {
    let right = matches!(end, End::CancelMenu);
    let (name, before) = {
        let mut s = app.state.borrow_mut();
        let d = &mut s.desktop;
        d.select_item(0);
        let from = center(d.icon_frame(0).icon);
        if right {
            d.right_down(from);
        } else {
            d.down(from, Mods::default());
        }
        d.move_to(to);
        assert!(d.dragging());
        let before = d.board.workspace().clone();
        let src = usize::from(matches!(end, End::DifferentSource));
        (s.items()[src].source.clone(), before)
    };
    let hit = app.state.hit(client(to), true);
    let Hit::Shelf {
        target: mut insertion,
        ..
    } = hit
    else {
        return Err(format!(
            "未命中收纳目标 {to:?} keys={} end={end:?} hit={hit:?}",
            keys.0
        ));
    };
    app.state.feedback(None, true);
    let drag = app.controller.prepare(&[name], right)?;
    let target = &app.controller.0.target;
    let pressed = keys | if right { MK_RBUTTON } else { MK_LBUTTON };
    let pt = screen(app.hwnd, client(to))?;
    let mut effect = drag.allowed;
    unsafe {
        target
            .DragEnter(&drag.data, pressed, pt, &mut effect)
            .map_err(shell::error)?;
        assert_eq!(effect, DROPEFFECT_MOVE);
        effect = drag.allowed;
        target
            .DragOver(pressed, pt, &mut effect)
            .map_err(shell::error)?;
        assert_eq!(effect, DROPEFFECT_MOVE);
        assert!(app.controller.0.layout.get());
        {
            let d = &app.state.borrow().desktop;
            assert_eq!(d.board.hint().is_some(), insertion.is_some());
            assert!(d.frames().iter().any(|f| f.ghost && f.id == 0));
        }
        if matches!(end, End::EdgeScroll) {
            // While the pointer rests, OLE need not send another DragOver.
            let board = &mut app.state.borrow_mut().desktop.board;
            for _ in 0..12 {
                board.tick(std::time::Duration::from_millis(40));
            }
            let latest = board.drop_target(to).unwrap();
            assert!(latest.at > insertion.unwrap().at);
            assert!(board.hint().is_some());
            insertion = Some(latest);
        }
        let release = if matches!(end, End::DifferentKeys) {
            MK_CONTROL
        } else {
            keys
        };
        assert_eq!(
            drag.source.QueryContinueDrag(false, release),
            DRAGDROP_S_DROP
        );
        let pos = if let End::DifferentGap(at) = end {
            assert_ne!(app.state.borrow().desktop.board.drop_target(at), insertion);
            screen(app.hwnd, client(at))?
        } else {
            pt
        };
        if right {
            // Only the owner queue on this non-input desktop.
            PostMessageW(
                Some(app.hwnd),
                WM_KEYDOWN,
                WPARAM(VK_ESCAPE.0 as usize),
                LPARAM(1),
            )
            .map_err(shell::error)?;
        }
        effect = drag.allowed;
        target
            .Drop(&drag.data, release, pos, &mut effect)
            .map_err(shell::error)?;
    }
    drop(drag);
    if matches!(end, End::MissingKey) {
        assert!(app.finish_drop().is_err());
    }
    // Even a failed commit reports its error just once.
    app.finish_drop()?;
    let d = &app.state.borrow().desktop;
    assert!(!app.controller.active() && !app.controller.0.layout.get());
    assert!(!d.dragging() && d.board.hint().is_none());
    assert!(app.files.paste_targets().is_empty());
    if matches!(end, End::Move | End::EdgeScroll) {
        assert_eq!(effect, DROPEFFECT_MOVE);
        assert_eq!(d.board.owner(0), insertion.map(|i| i.tab));
        if matches!(end, End::EdgeScroll) {
            let gap = insertion.unwrap();
            let bound = d.board.workspace().bind(d.layout_items());
            assert_eq!(bound.indices(gap.tab)[gap.at], 0);
        }
    } else {
        assert_eq!(effect, DROPEFFECT_NONE);
        assert_eq!(*d.board.workspace(), before);
    }
    Ok(())
}

#[test]
fn shelf_drop_follows_stationary_edge_scroll() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("shelf-edge-ole")?;
        let _pin = Bound::directory(&root)?.lock_directory()?;
        let dir = folder(&root, "primary")?;
        let mut items = Vec::new();
        for i in 0..24 {
            let name = format!("{i:02}.txt");
            let source = dir.join(&name);
            fs::write(&source, b"stay here").map_err(io)?;
            items.push(crate::Item {
                name,
                source: source.into(),
            });
        }
        let app = SurfaceWindow::new(items, false)?;
        stock_images(&app)?;
        let layout = seam::native_pair(&app, LEFT, true)?;
        let mut workspace = Workspace::default();
        let dock = workspace.create(
            Layout::Dock,
            "Dock",
            Placement {
                screen: layout.monitors[0].id.clone(),
                x: 320,
                y: 210,
                width: 380,
                height: 260,
            },
        )?;
        let tab = workspace.panel(dock).unwrap().active;
        let edge = {
            let mut s = app.state.borrow_mut();
            let ids = (1..s.items().len()).collect::<Vec<_>>();
            workspace.move_items(s.desktop.layout_items(), &ids, Some(tab), 0)?;
            s.install_test_shelf(&root, workspace, false)?;
            let content = s.desktop.board.frames()[0].content;
            Point {
                x: content.right - 5,
                y: center(content).y,
            }
        };
        drag(&app, edge, NONE, End::EdgeScroll)?;
        app.check_error()
    })
}

#[test]
fn shelf_drop_is_layout_only() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        fixture::project_target()?;
        let root = fixture::fresh_dir("shelf-ole")?;
        let _pin = Bound::directory(&root)?.lock_directory()?;
        let dir = folder(&root, "primary")?;
        let file = dir.join("a.txt");
        let external = root.join("other.txt");
        fs::write(&file, b"stay here").map_err(io)?;
        fs::write(&external, b"external").map_err(io)?;
        let folder = folder(&dir, "folder")?;
        let items = ["a.txt", "folder"].map(|name| crate::Item {
            name: name.into(),
            source: dir.join(name).into(),
        });
        let app = SurfaceWindow::new(items.into(), false)?;
        stock_images(&app)?;
        let layout = seam::native_pair(&app, LEFT, true)?;
        let mut workspace = Workspace::default();
        let placement = |i: usize| Placement {
            screen: layout.monitors[i].id.clone(),
            x: 320,
            y: 210,
            width: 380,
            height: 260,
        };
        let panel = workspace.create(Layout::Grid, "盒", placement(1))?;
        let tab = workspace.panel(panel).unwrap().active;
        let second = workspace.add_tab(panel, "次页")?;
        let dock = workspace.create(Layout::Dock, "Dock", placement(0))?;
        let dock_tab = workspace.panel(dock).unwrap().active;
        let blank = Point { x: 1650, y: 670 };
        let (before, after, page, bar) = {
            let mut s = app.state.borrow_mut();
            workspace.move_items(s.desktop.layout_items(), &[1], Some(tab), 0)?;
            s.install_test_shelf(&root, workspace, false)?;
            let d = &s.desktop;
            let frame = |id| d.board.frames().iter().find(|f| f.id == id).unwrap();
            let icon = center(d.icon_frame(1).icon);
            let before = Point {
                x: icon.x - 8,
                ..icon
            };
            let after = Point {
                x: icon.x + 8,
                ..icon
            };
            assert_eq!(d.hit(before), Some(1));
            let page = center(
                frame(panel)
                    .tabs
                    .iter()
                    .find(|t| t.id == second)
                    .unwrap()
                    .bounds,
            );
            (before, after, page, center(frame(dock).content))
        };
        // With a permitted external root, the panel must still reject.
        app.check_blank(&external, || {
            assert!(matches!(app.state.hit(client(blank), false), Hit::Root(_)));
            for p in [before, page, bar] {
                assert_eq!(app.state.hit(client(p), false), Hit::Reject);
                app.controller.check_rejected(
                    &external.clone().into_os_string(),
                    client(p),
                    None,
                )?;
            }
            Ok(())
        })?;
        drag(&app, before, NONE, End::DifferentGap(after))?;
        drag(&app, before, NONE, End::DifferentKeys)?;
        drag(&app, before, NONE, End::DifferentSource)?;
        drag(&app, before, MK_CONTROL, End::Move)?;
        let order = || {
            let d = &app.state.borrow().desktop;
            d.board
                .workspace()
                .bind(d.layout_items())
                .indices(tab)
                .to_vec()
        };
        assert_eq!(order(), [0, 1]);
        let next = center(app.state.borrow().desktop.icon_frame(1).icon);
        drag(
            &app,
            Point {
                x: next.x + 8,
                ..next
            },
            MK_SHIFT,
            End::Move,
        )?;
        assert_eq!(order(), [1, 0]);
        drag(&app, page, MODIFIERKEYS_FLAGS(MK_ALT), End::Move)?;
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(second));
        drag(&app, bar, NONE, End::Move)?;
        assert_eq!(app.state.borrow().desktop.board.owner(0), Some(dock_tab));
        drag(&app, blank, NONE, End::Move)?;
        assert!(center(app.state.borrow().desktop.icon_frame(0).icon).x > 0);
        app.state.borrow_mut().desktop.apply(LayoutAction::Auto)?;
        drag(&app, bar, NONE, End::Move)?;
        drag(&app, blank, MK_CONTROL | MK_SHIFT, End::Move)?;
        assert!(app.state.borrow().desktop.view().auto);
        // The right-drag popup must also be cancellable without touching disk.
        unsafe {
            let _ = ShowWindow(app.hwnd, SW_SHOW);
            let _ = SetFocus(Some(app.hwnd));
        }
        // Showing a preview may deliver WM_SIZE and replace our synthetic pair.
        app.state.borrow_mut().resize(layout.clone())?;
        app.check_released_drop(|| drag(&app, page, NONE, End::CancelMenu))?;

        // An unresolved layout identity is still a valid file. It can
        // target a real desktop folder but cannot be silently collected.
        let folder_point = {
            let mut s = app.state.borrow_mut();
            let mut rows = s.desktop.layout_items().to_vec();
            rows[0].key = None;
            let map = [Some(0), Some(1)];
            let mut next = s.desktop.relisted(rows, &map)?;
            layout.reflow(s.items(), false, &mut next)?;
            let d = &mut s.desktop;
            d.replace(next, &map)?;
            let mut workspace = d.board.workspace().clone();
            workspace.move_items(d.layout_items(), &[1], None, 0)?;
            d.set_workspace(workspace);
            let point = center(d.icon_frame(1).icon);
            d.select_item(0);
            d.down(center(d.icon_frame(0).icon), Mods::default());
            d.move_to(point);
            point
        };
        assert_eq!(
            app.state.hit(client(folder_point), true),
            Hit::Shell(folder.clone().into_os_string())
        );
        assert_eq!(app.state.hit(client(blank), true), Hit::Layout);
        assert!(!app.state.can_arrange());
        app.state.borrow_mut().desktop.cancel();
        drag(&app, page, NONE, End::MissingKey)?;
        assert_eq!(fs::read_dir(&dir).map_err(io)?.count(), 2);
        assert_eq!(fs::read_dir(&folder).map_err(io)?.count(), 0);
        assert_eq!(fs::read(&file).map_err(io)?, b"stay here");
        assert_eq!(fs::read(&external).map_err(io)?, b"external");
        println!(
            "Evidence: {} occupied=insert,reorder tab=move dock=move desktop=manual,auto folder=shell rejected=external,gap,keys,source,right-cancel error=missing-key",
            fixture::evidence(&root)
        );
        app.check_error()
    })
}

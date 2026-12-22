use super::*;
use crate::{
    fixture,
    model::NativeLayout,
    shelf::{Edge, Layout as Shape, Placement, Workspace},
};
use std::{fs, path::Path};

fn mode(width: i32, dpi: u32) -> Layout {
    let bounds = Rect {
        left: 0,
        top: 0,
        right: width,
        bottom: 1440,
    };
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "panel-a".into(),
            dpi,
            work: Rect {
                bottom: 1440 - (dpi as i32 / 2),
                ..bounds
            },
        }],
    }
}

#[test]
fn display_key_uses_physical_mode_and_panel_identity_not_work_area_or_order() {
    let a = mode(2560, 144);
    let mut b = a.monitors[0].clone();
    b.id = "panel-b".into();
    let left = Rect {
        left: -2560,
        right: 0,
        ..a.bounds
    };
    b.work = left;
    let mut main = a.monitors[0].clone();
    let build = |m: &Monitor| key(&[b.clone(), m.clone()], vec![left, a.bounds]);
    let k = build(&main);
    assert_ne!(k, key(&a.monitors, a.display_bounds()));
    main.work.bottom -= 72;
    assert_eq!(k, key(&[main.clone(), b.clone()], vec![a.bounds, left]));
    main.dpi = 96;
    assert_ne!(k, build(&main));
    main.id = "transient:1".into();
    assert!(build(&main).is_none());
    assert_eq!(a.display_bounds(), [a.bounds]);
}

fn place(x: i32, y: i32, width: i32, height: i32) -> Placement {
    Placement {
        screen: "panel-a".into(),
        x,
        y,
        width,
        height,
    }
}

fn open(root: &Path, layout: Layout, n: usize) -> AppResult<Window> {
    let mut items = Vec::new();
    for i in 0..n {
        let name = format!("项目{i}");
        let path = root.join("desktop").join(&name);
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        items.push(Item {
            name,
            source: path.into(),
        });
    }
    let app = Window::new(items, false)?;
    let mut s = app.state.borrow_mut();
    s.start_profiles();
    assert!(s.profiles.is_none());
    let mut images = Images::stock()?;
    images.replace((0..n).map(|i| s.bind(i)).collect(), &vec![None; n]);
    s.images = images;
    let icon = layout.monitors[0].dpi as i32 / 2;
    s.desktop = Desktop::listed_native(
        s.desktop.layout_items().to_vec(),
        NativeLayout {
            points: (0..n)
                .map(|i| {
                    Some(Point {
                        x: 72,
                        y: 43 + i as i32 * 125,
                    })
                })
                .collect(),
            icon,
            step: Point { x: 134, y: 125 },
            grid: false,
            auto: false,
        },
    )?;
    s.resize(layout)?;
    let mut ws = Workspace::default();
    let panel = ws.create(Shape::Grid, "文件", place(800, 100, 520, 320))?;
    let first = ws.panel(panel).unwrap().active;
    ws.add_tab(panel, "常用")?;
    let dock = ws.create(Shape::Dock, "程序", place(520, 590, 480, 128))?;
    let apps = ws.panel(dock).unwrap().active;
    ws.move_items(s.desktop.layout_items(), &[1, 2, 3], Some(first), 0)?;
    ws.move_items(s.desktop.layout_items(), &[4, 5], Some(apps), 0)?;
    // This first, pre-profiles shelf has no saved work-area references.
    let mut shelf = crate::shelf::Store::isolated(root)?;
    if shelf.record().is_none() {
        shelf.save(&ws)?;
    }
    s.install_test_shelf(root, ws, false)?;
    mount(&mut s, root)?;
    drop(s);
    Ok(app)
}

pub(in crate::window) fn mount(s: &mut State, root: &Path) -> AppResult<()> {
    assert!(crate::session::isolated() && root.parent() == Some(fixture::target()?.as_path()));
    s.profiles = Some(Profiles {
        store: Store::open(root.to_owned())?,
        ..Profiles::default()
    });
    s.switch_profile();
    Ok(())
}

pub(in crate::window) fn settle(app: &Window) -> AppResult<()> {
    let mut s = app.state.borrow_mut();
    s.confirm_profile();
    *s.profiles.as_mut().unwrap().confirmed.as_mut().unwrap() -= STABLE;
    drop(s);
    app.save_layout()?;
    Ok(())
}

#[test]
fn old_display_pixels_and_drag_use_the_same_custom_grid_on_reopen() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("profile-grid")?;
        let panel = mode(2560, 144);
        let old = open(&root, panel.clone(), 8)?;
        let manual = drag(&mut old.state.borrow_mut(), 439, 363);
        settle(&old)?;
        drop(old);
        let start = || -> AppResult<Window> {
            let app = open(&root, panel.clone(), 8)?;
            let mut s = app.state.borrow_mut();
            s.desktop.apply(LayoutAction::Grid)?;
            s.desktop.set_grid_spacing(Some((97, 112)))?;
            s.desktop.clear_history();
            s.restore_profile();
            assert!(!s.desktop.can_apply(LayoutAction::Undo));
            drop(s);
            Ok(app)
        };
        let app = start()?;
        let (first, moved) = {
            let mut s = app.state.borrow_mut();
            let d = &mut s.desktop;
            let first = d.icon_frame(0).icon.middle();
            assert_ne!(first, manual.middle());
            let slots: Vec<_> = d.grid_centers().collect();
            assert!(slots.contains(&first));
            assert_eq!(d.hit(first), Some(0));
            let dest = slots
                .iter()
                .copied()
                .find(|&p| {
                    p.x > 1800 && p.y > 300 && d.board.hit(p).is_none() && d.hit(p).is_none()
                })
                .unwrap();
            let near = Point {
                x: dest.x + 7,
                y: dest.y - 3,
            };
            d.down(first, Mods::default());
            d.move_to(near);
            d.up(near);
            assert_eq!(d.icon_frame(0).icon.middle(), dest);
            (first, dest)
        };
        settle(&app)?;
        drop(app);
        let again = start()?;
        let state = again.state.borrow();
        assert_eq!(state.desktop.icon_frame(0).icon.middle(), moved);
        assert_eq!(state.desktop.hit(moved), Some(0));
        println!(
            "old={:?} first={first:?} drag=reopen={moved:?}",
            manual.middle()
        );
        Ok(())
    })
}

#[test]
fn archive_timer_waits_for_confirmed_idle_frame_then_saves_today_only() -> AppResult<()> {
    use crate::settings::{ArchiveKind, Archives};
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("archive-timer")?;
        let mut app = open(&root, mode(2560, 144), 8)?;
        assert!(app.daily_archive.is_none()); // The real isolated path never enables a writer.
        assert!(archives::Host::daily(&app, 0).is_none());
        app.0.settings = crate::settings::Session::fixture(root.clone());
        app.state
            .borrow_mut()
            .images
            .use_custom_icons(Ok(root.clone()));
        let mut time = SYSTEMTIME {
            wYear: 2028,
            wMonth: 2,
            wDay: 28,
            wHour: 23,
            wMinute: 59,
            wSecond: 59,
            ..Default::default()
        };
        app.0.daily_archive = Some(archives::Daily::fixture(&root, time));
        let beat = |app: &Window, time| -> AppResult<bool> {
            let daily = app.daily_archive.as_ref().unwrap();
            daily.advance(time);
            app.message(WM_TIMER, WPARAM(heartbeat::TIMER), LPARAM(0))?;
            daily.finish()
        };
        assert!(!beat(&app, time)?);
        app.state.borrow_mut().confirm_profile();
        assert!(!beat(&app, time)?);
        settle(&app)?;
        app.with_editor::<_, String>(|| {
            assert!(!beat(&app, time)?);
            Ok(())
        })?;
        app.activity.pause(&*app, Pause::Display);
        assert!(!beat(&app, time)?);
        app.activity.resume(&*app, Pause::Display);
        let host = archives::Host::fixture(&app, &root);
        assert!(host.list()?.is_empty());
        assert!(beat(&app, time)?);
        assert!(!beat(&app, time)?);
        let first = host.list()?.remove(0);
        assert_eq!(first.kind, ArchiveKind::Daily);
        assert_eq!(first.created, "2028-02-28 23:59:59");
        assert_eq!(first.icons, 8);
        assert_eq!(first.panels, 2);
        assert!(first.display.is_some());
        time.wDay = 29;
        time.wHour = 0;
        assert!(beat(&app, time)?);
        assert_eq!(host.list()?.len(), 2);
        host.delete(&host.list()?[0].id)?;
        app.0.daily_archive = Some(archives::Daily::fixture(&root, time));
        assert!(!beat(&app, time)?); // Fresh scheduler, deleted today.
        time.wMonth = 3;
        time.wDay = 8;
        assert!(beat(&app, time)?); // A suspended week does not create missed days.
        let host = archives::Host::fixture(&app, &root);
        assert_eq!(host.list()?.len(), 2);
        host.load(&first.id)?;
        assert_eq!(host.list()?[0].kind, ArchiveKind::Recovery);
        Ok(())
    })
}

fn drag(s: &mut State, x: i32, y: i32) -> Rect {
    let from = s.desktop.icon_frame(0).icon.middle();
    let to = Point { x, y };
    s.desktop.down(from, Mods::default());
    s.desktop.move_to(to);
    assert!(s.desktop.dragging());
    s.desktop.up(to);
    let rect = s.desktop.icon_frame(0).icon;
    assert_eq!(rect.middle(), to);
    rect
}

fn evidence(app: &Window, root: &Path, name: &str) -> AppResult<()> {
    let mut s = app.state.borrow_mut();
    let State {
        canvas,
        desktop,
        images,
        ..
    } = &mut *s;
    canvas.draw(desktop, images, true)?;
    canvas.dib.image().save(&root.join(name))
}

#[test]
fn dpi_round_trip_restores_order_positions_and_size_without_reverting_members_or_style()
-> AppResult<()> {
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("profiles")?;
        println!("profiles: {}", fixture::evidence(&root));
        let path = root.join("IconLayer/displays.bin");
        let a = mode(2560, 144);
        let b = mode(2560, 96);
        let app = open(&root, a.clone(), 8)?;
        let (panel, dock, first, second, apps, icon_a, panels_a) = {
            let mut s = app.state.borrow_mut();
            let icon = drag(&mut s, 540, 380);
            let ws = s.desktop.board.workspace();
            let p = &ws.panels[0];
            let d = &ws.panels[1];
            (
                p.id,
                d.id,
                p.tabs[0].id,
                p.tabs[1].id,
                d.active,
                icon,
                s.desktop.board.frames().to_vec(),
            )
        };
        assert!(!path.exists());
        settle(&app)?;
        let initial = fs::read(&path).unwrap();
        app.resize(b.clone())?;
        let (icon_b, panels_b) = {
            let mut s = app.state.borrow_mut();
            assert_eq!(s.desktop.icon_frame(0).image_size, 48);
            let icon = drag(&mut s, 380, 570);
            let mut ws = s.desktop.board.workspace().clone();
            ws.place(panel, place(1220, 310, 630, 400))?;
            ws.place(dock, place(560, 865, 620, 144))?;
            ws.panel_mut(dock).unwrap().style.edge = Edge::Free;
            ws.panel_mut(panel).unwrap().style.tint = 0x876abc;
            ws.rename(first, "新名称")?;
            ws.panel_mut(panel).unwrap().tabs.reverse();
            ws.move_items(s.desktop.layout_items(), &[3, 2, 1], Some(first), 0)?;
            ws.move_items(s.desktop.layout_items(), &[4], Some(apps), usize::MAX)?;
            ws.move_items(s.desktop.layout_items(), &[6], Some(first), 1)?;
            ws.move_items(s.desktop.layout_items(), &[2], Some(second), 0)?;
            ws.raise(panel)?;
            let added = ws.create(Shape::List, "新增", place(1780, 55, 350, 235))?;
            assert_ne!(added, panel);
            s.shelf
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .replace_archive(&ws)?;
            s.desktop.set_workspace(ws);
            (icon, s.desktop.board.frames().to_vec())
        };
        settle(&app)?;
        let saved = fs::read(&path).unwrap();
        assert_ne!(initial, saved);
        // A confirmed-but-brief intermediate mode must neither appear on
        // disk nor be learned during the following resize.
        let intermediate = mode(1920, 96);
        let other = key(&intermediate.monitors, intermediate.display_bounds()).unwrap();
        app.resize(intermediate)?;
        app.state.borrow_mut().confirm_profile();
        app.save_layout()?;
        assert_eq!(fs::read(&path).unwrap(), saved);
        app.resize(a.clone())?;
        {
            let s = app.state.borrow();
            assert!(s.profiles.as_ref().unwrap().store.find(&other).is_none());
            let ws = s.desktop.board.workspace();
            let p = ws.panel(panel).unwrap();
            assert_eq!(p.style.tint, 0x876abc);
            assert_eq!(p.tabs[0].name, "新名称");
            assert_eq!(ws.panels.len(), 3);
            assert_eq!(ws.panels[0].id, panel);
            assert_eq!(p.active, first);
            let bound = ws.bind(s.desktop.layout_items());
            assert_eq!(bound.indices(first), [1, 6, 3]);
            assert_eq!(bound.indices(second), [2]);
            assert_eq!(bound.indices(apps), [4, 5]);
            assert_eq!(s.desktop.icon_frame(0).icon, icon_a);
            for (frame, expected) in s.desktop.board.frames().iter().zip(&panels_a) {
                assert_eq!((frame.id, frame.bounds), (expected.id, expected.bounds));
            }
        }
        evidence(&app, &root, "150.png")?;
        settle(&app)?;
        let check_b = |s: &State| {
            let ws = s.desktop.board.workspace();
            assert_eq!(ws.panels[0].id, dock);
            assert_eq!(ws.panel(panel).unwrap().tabs[0].id, second);
            assert_eq!(ws.panel(panel).unwrap().active, second);
            let bound = ws.bind(s.desktop.layout_items());
            assert_eq!(bound.indices(first), [3, 6, 1]);
            assert_eq!(bound.indices(apps), [5, 4]);
            assert_eq!(s.desktop.icon_frame(0).icon, icon_b);
            for (frame, expected) in s.desktop.board.frames().iter().zip(&panels_b) {
                assert_eq!((frame.id, frame.bounds), (expected.id, expected.bounds));
            }
        };
        app.resize(b.clone())?;
        check_b(&app.state.borrow());
        evidence(&app, &root, "100.png")?;
        drop(app);
        let app = open(&root, b, 9)?;
        check_b(&app.state.borrow());
        app.resize(a)?;
        let s = app.state.borrow();
        assert_eq!(s.desktop.icon_frame(0).icon, icon_a);
        assert_eq!(s.items().len(), 9);
        assert!(s.desktop.can_target(8));
        assert!(s.desktop.board.owner(8).is_none());
        assert_eq!(s.desktop.board.workspace().panels.len(), 3);
        assert_eq!(
            s.desktop.board.workspace().panel(panel).unwrap().active,
            first
        );
        Ok(())
    })
}

#[test]
fn resolution_changes_commit_only_stable_edits_and_failed_writes_stay_in_memory() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("profiles-io")?;
        let path = root.join("IconLayer/displays.bin");
        let a = mode(2560, 96);
        let b = mode(1920, 96);
        let app = open(&root, a.clone(), 8)?;
        let icon_a = drag(&mut app.state.borrow_mut(), 530, 460);
        settle(&app)?;
        let saved = fs::read(&path).unwrap();
        let lock = path.with_extension("lock");
        fs::write(&lock, b"busy").unwrap();
        app.resize(b.clone())?;
        let icon_b = drag(&mut app.state.borrow_mut(), 415, 349);
        settle(&app)?;
        assert_eq!(fs::read(&path).unwrap(), saved);
        app.resize(a.clone())?;
        assert_eq!(app.state.borrow().desktop.icon_frame(0).icon, icon_a);
        fs::remove_file(&lock).unwrap();
        settle(&app)?;
        app.resize(b)?;
        assert_eq!(app.state.borrow().desktop.icon_frame(0).icon, icon_b);
        settle(&app)?;
        assert_eq!(fs::read(&path).unwrap(), saved);
        let mut bounded = Store::default();
        let s = app.state.borrow();
        for tag in 0..17 {
            bounded.remember(&[tag], &s.desktop)?;
        }
        assert!(bounded.find(&[0]).is_none());
        assert!(bounded.remember(&vec![0; 8 << 20], &s.desktop).is_err());
        assert!(bounded.find(&[1]).is_some());
        assert!(bounded.find(&[16]).is_some());
        drop(s);
        drop(app);
        fs::write(&path, &saved[..saved.len() - 1]).unwrap();
        assert!(Store::open(root.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), &saved[..saved.len() - 1]);
        Ok(())
    })
}

#[test]
fn loading_an_older_shelf_cannot_recycle_another_modes_panel_and_tab_ids() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = fixture::fresh_dir("profiles-id")?;
        let a = mode(2560, 144);
        let b = mode(2560, 96);
        let app = open(&root, a.clone(), 8)?;
        let early = app.state.borrow().desktop.board.workspace().clone();
        settle(&app)?;
        app.resize(b.clone())?;
        let mut later = early.clone();
        let retired = later.create(Shape::Grid, "以后删除", place(820, 510, 343, 180))?;
        let old_tab = later.panel(retired).unwrap().active;
        app.state.borrow_mut().desktop.set_workspace(later);
        settle(&app)?;
        app.resize(a.clone())?;
        {
            let mut s = app.state.borrow_mut();
            s.shelf
                .as_mut()
                .unwrap()
                .as_mut()
                .unwrap()
                .replace_archive(&early)?;
            s.desktop.install_board(early.clone(), &a.monitors, false);
            s.invalidate_profile();
            let restored = s.desktop.board.workspace();
            assert!(restored.same_record(&early));
            assert_eq!(
                crate::shelf::codec::encode(restored)?,
                crate::shelf::codec::encode(&early)?
            );
            assert!(
                restored
                    .clone()
                    .create(Shape::Grid, "测试", place(700, 400, 450, 190))?
                    > old_tab
            );
        }
        settle(&app)?;
        drop(app);
        let app = open(&root, a, 8)?;
        let mut ws = app.state.borrow().desktop.board.workspace().clone();
        let own = place(951, 455, 445, 198);
        let id = ws.create(Shape::Grid, "新建", own.clone())?;
        assert!(id > old_tab);
        app.state.borrow_mut().desktop.set_workspace(ws);
        app.resize(b)?;
        let s = app.state.borrow();
        let ws = s.desktop.board.workspace();
        assert!(ws.panel(retired).is_none());
        assert_eq!(ws.panel(id).unwrap().placement, own);
        Ok(())
    })
}

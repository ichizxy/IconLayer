use super::*;
use crate::model::{IconSize, LayoutItem, NativeLayout, Rect, Screen};

fn seed(count: usize) -> NativeLayout {
    let points = (0..count as i32)
        .map(|i| {
            Some(Point {
                x: 20 + i / 9 * 115,
                y: 7 + i % 9 * 150,
            })
        })
        .collect();
    NativeLayout {
        points,
        icon: 74,
        step: Point { x: 115, y: 150 },
        grid: true,
        auto: false,
    }
}

fn measured(count: usize) -> AppResult<Desktop> {
    let items = (0..count)
        .map(|i| LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: i.to_string(),
            kind: String::new(),
            size: None,
            modified: None,
        })
        .collect();
    let mut desktop = Desktop::listed_native(items, seed(count))?;
    desktop.reflow(vec![Screen {
        id: "fixture".into(),
        work: Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1394,
        },
        dpi: 144,
        physical_dpi: 144,
        line_px: 24,
        checkboxes: true,
        labels: (0..count).map(|i| vec![i.to_string()]).collect(),
    }])?;
    Ok(desktop)
}

#[test]
fn saved_large_survives_a_full_desktop_and_menu_change_then_fits_on_restart() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("settings-capacity")?;
    let launch = || Session::fixture(root.clone());
    let large = Some(IconSize::Large);
    launch().commit(Appearance {
        size: large,
        ..Default::default()
    })?;
    let settings = launch();
    let mut desktop = measured(177)?;
    let original = desktop.frames();
    assert_eq!(desktop.grid_centers().count(), 198);
    assert!(!desktop.can_apply(LayoutAction::Size(IconSize::Large)));
    start_layout(&mut desktop, &settings, &settings.current())?;
    assert_eq!(settings.current().size, None);
    assert_eq!(desktop.frames(), original);
    assert!(!desktop.can_apply(LayoutAction::Undo));
    let night = menu::Mode::Custom;
    settings.commit(Appearance {
        mode: night,
        ..settings.current()
    })?;
    assert_eq!(settings.current().size, None);
    let restarted = launch();
    assert_eq!(restarted.current().mode, night);
    assert_eq!(restarted.current().size, large);
    let mut desktop = measured(176)?;
    start_layout(&mut desktop, &restarted, &restarted.current())?;
    assert_eq!(desktop.icon_size(), large);
    assert_eq!(desktop.grid_centers().count(), 176);
    assert!(!desktop.can_apply(LayoutAction::Undo));
    for f in desktop.frames() {
        assert_eq!(f.image_size, 96);
        assert!(f.icon.right <= 2560 && f.icon.bottom <= 1394);
        assert_eq!(
            desktop.hit(Point {
                x: f.icon.left + 48,
                y: f.icon.top + 48
            }),
            Some(f.id)
        );
    }
    println!(
        "{} 177/198 fallback=74; night saved with size=large; restart 176/176 at 96px",
        crate::fixture::evidence(&root)
    );
    Ok(())
}

#[test]
fn saved_grid_falls_back_only_for_the_crowded_session() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("grid-capacity")?;
    let launch = || Session::fixture(root.clone());
    let prefs = Appearance {
        size: Some(IconSize::Small),
        grid_spacing: Some((240, 252)),
        ..Default::default()
    };
    launch().commit(prefs.clone())?;
    let session = launch();
    let mut crowded = measured(122)?;
    start_layout(&mut crowded, &session, &session.current())?;
    assert_eq!(crowded.frames().len(), 122);
    assert_eq!(crowded.icon_size(), prefs.size);
    assert_eq!(crowded.grid_spacing(), prefs.grid_spacing);
    assert_eq!(session.current().grid_spacing, prefs.grid_spacing);
    let mut system = measured(122)?;
    system.set_icon_size(prefs.size)?;
    assert!(crowded.grid_centers().eq(system.grid_centers()));
    assert!(!crowded.can_apply(LayoutAction::Undo));
    session.commit(Appearance {
        show_labels: false,
        ..session.current()
    })?;
    let reopened = launch();
    let mut sparse = measured(8)?;
    start_layout(&mut sparse, &reopened, &reopened.current())?;
    assert_eq!(sparse.grid_spacing(), prefs.grid_spacing);
    assert_eq!(sparse.icon_size(), prefs.size);
    let slots: Vec<_> = sparse.grid_centers().collect();
    assert!(
        sparse
            .frames()
            .iter()
            .all(|f| slots.contains(&f.icon.middle()))
    );
    assert!(!sparse.can_apply(LayoutAction::Undo));

    // Neither the custom grid nor the requested zoom fits. Both choices
    // still belong to the record, even after another preference is saved.
    let both = Appearance {
        size: Some(IconSize::Large),
        ..prefs
    };
    reopened.commit(both.clone())?;
    let mut crowded = measured(177)?;
    start_layout(&mut crowded, &reopened, &both)?;
    assert_eq!(crowded.icon_size(), None);
    assert_eq!(crowded.grid_spacing(), both.grid_spacing);
    assert_eq!(crowded.grid_centers().count(), 198);
    reopened.commit(Appearance {
        show_labels: false,
        ..reopened.current()
    })?;
    let saved = launch().current();
    assert_eq!(
        (saved.size, saved.grid_spacing),
        (both.size, both.grid_spacing)
    );
    Ok(())
}

#[test]
fn oversized_grid_survives_catalog_growth_smaller_display_and_reopen() -> AppResult<()> {
    use crate::{
        screens::Monitor,
        settings::Archives,
        window::profiles::tests::{mount, settle},
    };
    use std::fs;
    crate::check::menus::process::private_test(|| {
        const PITCH: Option<(u16, u16)> = Some((256, 256));
        let root = crate::fixture::fresh_dir("sync")?;
        let primary = root.join("primary");
        let public = root.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        for i in 0..28 {
            fs::write(primary.join(format!("{i:02}.txt")), "fixture").unwrap();
        }
        let panel = |width| {
            let work = Rect {
                right: width,
                bottom: 1394,
                ..Rect::default()
            };
            Layout {
                bounds: Rect {
                    bottom: 1440,
                    ..work
                },
                monitors: vec![Monitor {
                    id: "fixture".into(),
                    work,
                    dpi: 144,
                }],
            }
        };
        let open = |width| -> AppResult<Window> {
            let mut app = Window::isolated_roots(&primary, &public, vec![])?;
            app.0.settings = Session::fixture(root.clone());
            let mut s = app.state.borrow_mut();
            let items = s.desktop.layout_items().to_vec();
            let mut images = Images::stock()?;
            images.replace(s.listing().bindings(s.source()), &vec![None; items.len()]);
            images.use_custom_icons(Ok(root.clone()));
            s.images = images;
            let seed = seed(items.len());
            s.desktop = Desktop::listed_native(items, seed)?;
            s.resize(panel(width))?;
            s.restore_appearance(&app.settings)?;
            s.install_test_shelf(&root, Default::default(), false)?;
            mount(&mut s, &root)?;
            drop(s);
            Ok(app)
        };
        let check = |app: &Window, count: usize, capacity: usize| -> AppResult<()> {
            app.check_error()?;
            assert!(!app.activity.closed());
            let s = app.state.borrow();
            let d = &s.desktop;
            assert_eq!(d.grid_spacing(), PITCH);
            assert_eq!(app.settings.current().grid_spacing, PITCH);
            assert_eq!(Session::fixture(root.clone()).current().grid_spacing, PITCH);
            let slots: Vec<_> = d.grid_centers().collect();
            assert_eq!(slots.len(), capacity);
            assert_eq!(s.items().len(), count);
            assert_eq!(d.frames().len(), count);
            for frame in d.frames() {
                assert!(slots.contains(&frame.icon.middle()));
                assert_eq!(d.hit(frame.icon.middle()), Some(frame.id));
            }
            println!(
                "width={} icons={count} cells={capacity} requested=256x256",
                s.layout.bounds.right
            );
            Ok(())
        };

        let app = open(2560)?;
        let current = app.settings.current();
        app.apply_settings(
            &current,
            Appearance {
                grid_spacing: PITCH,
                ..current.clone()
            },
        )?;
        check(&app, 28, 28)?;
        settle(&app)?;
        let extra = public.join("29.txt");
        fs::write(&extra, "extra").unwrap();
        app.rescan(true)?;
        check(&app, 29, 198)?;
        let before = app.state.borrow().desktop.frames();
        let current = app.settings.current();
        assert!(
            app.apply_settings(
                &current,
                Appearance {
                    grid_spacing: Some((255, 256)),
                    ..current.clone()
                }
            )
            .is_err()
        );
        assert_eq!(app.state.borrow().desktop.frames(), before);
        assert_eq!(app.settings.current(), current);
        app.apply_settings(
            &current,
            Appearance {
                show_labels: false,
                ..current.clone()
            },
        )?;
        let host = archives::Host::fixture(&app, &root);
        host.save()?;
        host.load(&host.list()?[0].id)?;
        check(&app, 29, 198)?;
        settle(&app)?;
        drop(app);

        let app = open(2560)?;
        check(&app, 29, 198)?;
        assert!(!app.settings.current().show_labels);
        fs::remove_file(extra).unwrap();
        app.rescan(true)?;
        check(&app, 28, 28)?;
        settle(&app)?;
        app.resize(panel(2240))?;
        check(&app, 28, 171)?;
        settle(&app)?;
        drop(app);

        let app = open(2240)?;
        check(&app, 28, 171)?;
        app.resize(panel(2560))?;
        check(&app, 28, 28)?;
        // Even the calibrated grid is now too small: preserve the original
        // capacity refusal and never install an incomplete replacement.
        assert!(matches!(
            app.resize(panel(115)),
            Err(HostError::Capacity(_))
        ));
        check(&app, 28, 28)
    })
}

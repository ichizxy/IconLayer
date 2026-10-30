use desktop_organizer::{
    application::{box_session::BoxSession, ports::FileCatalog, workspace::Workspace},
    domain::{
        dock::*,
        layout::{BoxLayout, Monitor, Rect},
        organizer::Config,
    },
    infrastructure::catalog::FsCatalog,
    ui::box_view::{BoxView, Hit},
};
fn monitor(dpi: u32) -> Monitor {
    Monitor {
        name: "fixture".into(),
        bounds: Rect {
            x: -2560,
            y: -200,
            width: 2560,
            height: 1440,
        },
        work: Rect {
            x: -2560,
            y: -160,
            width: 2560,
            height: 1360,
        },
        dpi,
        primary: true,
    }
}
fn model() -> Workspace {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let mut model = Workspace::new(Config::default(), vec![root.clone()]).unwrap();
    model.refresh(vec![FsCatalog.scan(&root)]);
    model
}
fn encoded(model: &Workspace) -> Vec<u8> {
    serde_json::to_vec(model.config()).unwrap()
}
#[test]
fn anchors_follow_work_area_and_dpi_without_escaping_negative_or_small_screens() {
    for dpi in [96, 144, 192, 0, u32::MAX] {
        let monitor = monitor(dpi);
        for anchor in DockAnchor::ALL {
            let options = DockOptions {
                anchor,
                ..Default::default()
            };
            for count in [0, 1, 32768, usize::MAX] {
                let result =
                    options.geometry(count, &BoxLayout::default(), std::slice::from_ref(&monitor));
                assert_eq!(result, result.fit(monitor.work));
                assert!(result.width > 0 && result.height > 0);
                if anchor == DockAnchor::Bottom {
                    assert_eq!(
                        result.x,
                        monitor.work.x + (monitor.work.width - result.width) / 2
                    );
                }
            }
        }
    }
    let tiny = Monitor {
        work: Rect {
            x: i32::MIN + 100,
            y: i32::MIN + 100,
            width: 20,
            height: 20,
        },
        ..monitor(96)
    };
    assert_eq!(
        DockOptions::default()
            .geometry(100, &BoxLayout::default(), std::slice::from_ref(&tiny))
            .width,
        20
    );
}
#[test]
fn old_configs_have_no_dock_and_invalid_options_are_atomically_rejected() {
    let mut model = model();
    let before = encoded(&model);
    assert!(
        !String::from_utf8(before.clone())
            .unwrap()
            .contains("\"dock\"")
    );
    model.configure_dock(1, None, &[]).unwrap();
    assert_eq!(encoded(&model), before);
    for options in [
        DockOptions {
            icon_size: 0,
            ..Default::default()
        },
        DockOptions {
            icon_size: 161,
            ..Default::default()
        },
        DockOptions {
            gap: 161,
            ..Default::default()
        },
        DockOptions {
            max_length: 119,
            ..Default::default()
        },
    ] {
        assert!(
            model
                .configure_dock(1, Some(options), &[monitor(144)])
                .is_err()
        );
        assert_eq!(encoded(&model), before);
    }
    assert!(model.configure_dock(u64::MAX, None, &[]).is_err());
}
#[test]
fn toggling_and_editing_dock_preserves_original_box_geometry_membership_and_files() {
    let mut model = model();
    let original = model.config().clone();
    let monitors = [monitor(144)];
    model
        .configure_dock(2, Some(DockOptions::default()), &monitors)
        .unwrap();
    model
        .configure_dock(
            2,
            Some(DockOptions {
                anchor: DockAnchor::Right,
                icon_size: 96,
                ..Default::default()
            }),
            &monitors,
        )
        .unwrap();
    assert_eq!(
        model.config().presentation[&2]
            .dock
            .as_ref()
            .unwrap()
            .box_layout
            .rect,
        original.groups[1].layout.rect
    );
    assert_eq!(model.config().manual, original.manual);
    assert_eq!(model.config().references, original.references);
    assert!(
        model
            .project()
            .into_iter()
            .find(|g| g.group.id == 2)
            .unwrap()
            .items
            .iter()
            .any(|i| i.name == "计划.txt")
    );
    model.configure_dock(2, None, &monitors).unwrap();
    let mut expected = original.groups[1].layout.clone();
    expected.recover(&monitors);
    assert_eq!(model.config().groups[1].layout, expected);
}
#[test]
fn user_move_releases_anchor_but_capture_and_relayout_keep_it_and_undo_restores_it() {
    let mut model = model();
    let monitors = [monitor(144)];
    model
        .configure_dock(2, Some(Default::default()), &monitors)
        .unwrap();
    let before = model.config().clone();
    let unchanged = model.config().groups[1].layout.clone();
    model.update_dock_layout(2, unchanged, &monitors).unwrap();
    assert_eq!(
        model.config().presentation[&2]
            .dock
            .as_ref()
            .unwrap()
            .options
            .anchor,
        DockAnchor::Bottom
    );
    let mut moved = model.config().groups[1].layout.clone();
    moved.rect.x -= 30;
    moved.rect.y -= 80;
    model
        .update_dock_layout(2, moved.clone(), &monitors)
        .unwrap();
    assert_eq!(
        model.config().presentation[&2]
            .dock
            .as_ref()
            .unwrap()
            .options
            .anchor,
        DockAnchor::Free
    );
    model.layout_docks(&monitors).unwrap();
    assert_eq!(model.config().groups[1].layout.rect, moved.rect);
    model.restore_organization(before).unwrap();
    assert_eq!(
        model.config().presentation[&2]
            .dock
            .as_ref()
            .unwrap()
            .options
            .anchor,
        DockAnchor::Bottom
    );
}
#[test]
fn backup_roundtrip_and_missing_monitor_keep_dock_visible_then_restore_box() {
    let mut model = model();
    let original = model.config().groups[1].layout.rect;
    model
        .configure_dock(
            2,
            Some(DockOptions {
                anchor: DockAnchor::Left,
                show_names: true,
                ..Default::default()
            }),
            &[monitor(144)],
        )
        .unwrap();
    let backup = model.backup_snapshot().unwrap();
    let mut restored = Workspace::new(
        serde_json::from_slice(&serde_json::to_vec(&backup).unwrap()).unwrap(),
        Vec::new(),
    )
    .unwrap();
    let replacement = Monitor {
        name: "replacement".into(),
        work: Rect {
            x: 200,
            y: 100,
            width: 1280,
            height: 700,
        },
        ..monitor(192)
    };
    restored
        .layout_docks(std::slice::from_ref(&replacement))
        .unwrap();
    assert_eq!(
        restored.config().groups[1].layout.rect,
        restored.config().groups[1]
            .layout
            .rect
            .fit(replacement.work)
    );
    restored
        .configure_dock(2, None, std::slice::from_ref(&replacement))
        .unwrap();
    assert_eq!(
        restored.config().groups[1].layout.rect,
        original.fit(replacement.work)
    );
}
#[test]
fn horizontal_and_vertical_slots_share_full_item_hit_regions_names_and_scroll_clipping() {
    for vertical in [false, true] {
        for scale in [1.0, 1.5, 2.0] {
            let mut model = model();
            let options = DockOptions {
                anchor: DockAnchor::Free,
                direction: if vertical {
                    DockDirection::Vertical
                } else {
                    DockDirection::Horizontal
                },
                max_length: 120,
                show_names: true,
                ..Default::default()
            };
            // Put all fixture items in this mapping group without changing their paths.
            let targets: Vec<_> = model
                .project()
                .into_iter()
                .flat_map(|g| g.items.into_iter().map(|i| i.target))
                .collect();
            model.assign_targets(&targets, 2).unwrap();
            model
                .configure_dock(2, Some(options), &[monitor((scale * 96.0) as u32)])
                .unwrap();
            let projection = model
                .project()
                .into_iter()
                .find(|g| g.group.id == 2)
                .unwrap();
            let mut app = BoxSession::preview("Dock".into());
            app.layout = projection.group.layout.clone();
            app.apply_projection(projection);
            app.layout.pass_blank = true;
            let view = BoxView { scale };
            app.set_scroll_position(0.5);
            assert_eq!(view.columns(&app), 1);
            assert!(view.maximum_scroll(&app) > 0.0);
            assert_eq!(view.icon_size(&app), (48.0 * scale) as i32);
            for slot in 0..view.rows(&app) {
                let rect = view.item_rect(&app, slot);
                if rect.width > 0
                    && rect.height > 0
                    && slot + view.first_index(&app) < app.items.len()
                {
                    let x = rect.x + rect.width / 2;
                    let y = rect.y + rect.height / 2;
                    assert_eq!(
                        view.hit(&app, x, y),
                        Hit::Item(slot + view.first_index(&app))
                    );
                    assert!(view.interactive(&app, x, y));
                }
            }
            for y in (0..view.height(&app)).step_by(3) {
                let spans = view.interactive_spans(&app, y);
                for x in (0..app.layout.rect.width).step_by(3) {
                    assert_eq!(
                        spans.iter().any(|(left, right)| x >= *left && x < *right),
                        view.interactive(&app, x, y),
                        "vertical={vertical}, scale={scale}, point=({x},{y}), spans={spans:?}, hit={:?}",
                        view.hit(&app, x, y)
                    );
                }
            }
            assert_eq!(view.hit(&app, -1, 10), Hit::Outside);
        }
    }
}
#[test]
fn reset_display_restores_box_and_native_desktop_cannot_also_be_a_dock() {
    let mut model = model();
    let before = model.config().groups[1].layout.clone();
    model
        .configure_dock(2, Some(Default::default()), &[monitor(96)])
        .unwrap();
    model.reset_display(2).unwrap();
    assert!(model.config().presentation[&2].dock.is_none());
    assert_eq!(model.config().groups[1].layout, before);
    let mut bad = model.config().clone();
    bad.presentation.get_mut(&2).unwrap().dock = Some(DockPresentation {
        options: Default::default(),
        box_layout: before,
    });
    bad.presentation.get_mut(&2).unwrap().desktop = Some(Default::default());
    assert!(bad.validate().is_err());
}

#[test]
fn directory_dock_stays_a_faithful_directory_and_rejects_external_reference_assignment() {
    use desktop_organizer::domain::organizer::GroupKind;
    // This directory is also used for interactive previews. Do not assume its
    // user-editable contents are unchanged while the test suite is running.
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test/output")
        .join(format!(
            "dock-directory-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&root).unwrap();
    let file = root.join("内部文件.txt");
    std::fs::write(&file, b"directory fixture").unwrap();
    let mut model = model();
    let id = model
        .create_group(
            "目录 Dock".into(),
            GroupKind::Directory { root: root.clone() },
            BoxLayout::default(),
        )
        .unwrap();
    model
        .configure_dock(id, Some(Default::default()), &[monitor(144)])
        .unwrap();
    model.refresh(vec![FsCatalog.scan(&root)]);
    let project = model
        .project()
        .into_iter()
        .find(|g| g.group.id == id)
        .unwrap();
    assert_eq!(project.items.len(), 1);
    assert!(
        project
            .items
            .iter()
            .all(|i| i.target.file_path().unwrap().parent() == Some(root.as_path()))
    );
    let before = encoded(&model);
    assert!(
        model
            .assign(&[std::path::absolute("README.md").unwrap()], id)
            .is_err()
    );
    assert_eq!(encoded(&model), before);
    assert_eq!(std::fs::read(&file).unwrap(), b"directory fixture");
    std::fs::remove_file(file).unwrap();
    std::fs::remove_dir(root).unwrap();
}

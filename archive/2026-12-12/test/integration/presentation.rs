use desktop_organizer::{
    application::{
        box_session::BoxSession,
        history::{UndoHistory, UndoStep},
        ports::{ConfigRepository, FileCatalog},
        workspace::{DisplayEdit, Workspace},
    },
    domain::{
        catalog::{
            Availability, DirectorySnapshot, DirectoryState, Item, ItemKind, ItemMetadata,
            ItemTarget,
        },
        layout::BoxLayout,
        organizer::{Config, GroupKind},
        presentation::{BoxPresentation, FilenameVisibility, SortKey, ViewMode},
    },
    infrastructure::{catalog::FsCatalog, config::JsonConfig},
    ui::box_view::{BoxView, Hit, Marquee},
};
use std::{collections::BTreeSet, path::PathBuf};

fn root() -> PathBuf {
    std::env::current_dir()
        .unwrap()
        .join("test/fixtures/sample-desktop")
}
fn item(name: &str, size: Option<u64>, modified: Option<u64>) -> Item {
    Item {
        target: root().join(name).into(),
        name: name.into(),
        kind: ItemKind::File,
        availability: Availability::Available,
        metadata: ItemMetadata {
            shortcut: None,
            identity: None,
            size_bytes: size,
            modified_ms: modified,
        },
    }
}
fn workspace() -> Workspace {
    let mut model = Workspace::new(Config::default(), vec![root()]).unwrap();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![
            item("c.txt", Some(30), Some(1)),
            item("a.txt", Some(20), Some(3)),
            item("b.txt", Some(10), Some(2)),
        ],
    }]);
    model
}
fn names(model: &Workspace, id: u64) -> Vec<String> {
    model
        .project()
        .into_iter()
        .find(|p| p.group.id == id)
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.name)
        .collect()
}

#[test]
fn sort_all_keys_both_directions_and_unknown_metadata_stays_last() {
    let original = vec![
        item("c", Some(20), Some(1)),
        item("A", Some(10), Some(3)),
        item("b", Some(10), Some(2)),
        item("unknown", None, None),
    ];
    for (key, ascending, descending) in [
        (
            SortKey::Name,
            vec!["A", "b", "c", "unknown"],
            vec!["unknown", "c", "b", "A"],
        ),
        (
            SortKey::Size,
            vec!["A", "b", "c", "unknown"],
            vec!["c", "A", "b", "unknown"],
        ),
        (
            SortKey::Modified,
            vec!["c", "b", "A", "unknown"],
            vec!["A", "b", "c", "unknown"],
        ),
        (
            SortKey::Manual,
            vec!["b", "c", "A", "unknown"],
            vec!["c", "b", "A", "unknown"],
        ),
    ] {
        for (reverse, expected) in [(false, ascending), (true, descending)] {
            let settings = BoxPresentation {
                sort: key,
                descending: reverse,
                order: vec![original[2].target.clone(), original[0].target.clone()],
                ..Default::default()
            };
            let mut data = original.clone();
            data.reverse();
            settings.sort_items(&mut data);
            assert_eq!(
                data.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
                expected
            );
        }
    }
}

#[test]
fn reorder_survives_refresh_and_cross_box_drop_inserts_without_moving_sources() {
    let mut model = workspace();
    let moving = item("c.txt", None, None).target;
    let before = item("a.txt", None, None).target;
    model
        .edit_display(
            2,
            DisplayEdit::Reorder {
                targets: vec![moving.clone()],
                before: Some(before.clone()),
            },
        )
        .unwrap();
    assert_eq!(names(&model, 2), vec!["c.txt", "a.txt", "b.txt"]);
    model
        .edit_display(2, DisplayEdit::Sort(SortKey::Name))
        .unwrap();
    model
        .edit_display(2, DisplayEdit::Sort(SortKey::Manual))
        .unwrap();
    assert_eq!(names(&model, 2), vec!["c.txt", "a.txt", "b.txt"]);
    model
        .map_drop_before(std::slice::from_ref(&before), 3, None)
        .unwrap();
    model
        .map_drop_before(std::slice::from_ref(&moving), 3, Some(before.clone()))
        .unwrap();
    assert_eq!(names(&model, 3), vec!["c.txt", "a.txt"]);
    assert_eq!(
        model.config().manual.get(moving.file_path().unwrap()),
        Some(&3)
    );
    let before_config = serde_json::to_value(model.config()).unwrap();
    assert!(
        model
            .map_drop_before(
                &[item("external.txt", None, None).target],
                3,
                Some(item("stale.txt", None, None).target)
            )
            .is_err()
    );
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before_config);
}

#[test]
fn hidden_targets_keep_membership_and_restore_without_becoming_directory_content() {
    let mut model = workspace();
    let target = item("a.txt", None, None).target;
    model
        .edit_display(2, DisplayEdit::Hide(vec![target.clone()]))
        .unwrap();
    assert_eq!(names(&model, 2), vec!["b.txt", "c.txt"]);
    let mut app = BoxSession::preview("test".into());
    app.apply_projection(
        model
            .project()
            .into_iter()
            .find(|p| p.group.id == 2)
            .unwrap(),
    );
    assert!(app.status.contains("隐藏 1"));
    assert_eq!(model.config().classify(&item("a.txt", None, None)), 2);
    model.edit_display(2, DisplayEdit::ShowHidden).unwrap();
    assert_eq!(names(&model, 2), vec!["a.txt", "b.txt", "c.txt"]);
    model.edit_display(2, DisplayEdit::UnhideAll).unwrap();
    assert!(model.config().presentation[&2].hidden.is_empty());
    let id = model
        .create_group(
            "目录".into(),
            GroupKind::Directory { root: root() },
            BoxLayout::default(),
        )
        .unwrap();
    model
        .edit_display(
            id,
            DisplayEdit::Reorder {
                targets: vec![target.clone()],
                before: None,
            },
        )
        .unwrap();
    assert!(
        model
            .map_drop_before(&[item("outside.txt", None, None).target], id, Some(target))
            .is_err()
    );
    assert_eq!(
        names(&model, id).into_iter().collect::<BTreeSet<_>>(),
        BTreeSet::from(["a.txt".into(), "b.txt".into(), "c.txt".into()])
    );
}

#[test]
fn extension_overrides_do_not_modify_targets_or_folder_names() {
    let mut names = FilenameVisibility {
        hide_shortcut_extension: true,
        ..Default::default()
    };
    let mut shortcut = item("Tool.LNK", None, None);
    shortcut.kind = ItemKind::Shortcut;
    let target = shortcut.target.clone();
    assert_eq!(names.display_name(&shortcut), "Tool");
    names.extensions.insert("lnk".into(), true);
    assert_eq!(names.display_name(&shortcut), "Tool.LNK");
    names.extensions.insert("txt".into(), false);
    assert_eq!(
        names.display_name(&item("report.part.TXT", None, None)),
        "report.part"
    );
    let mut folder = item("folder.txt", None, None);
    folder.kind = ItemKind::Folder;
    assert_eq!(names.display_name(&folder), "folder.txt");
    assert_eq!(shortcut.target, target);
    names.extensions.insert(".TXT".into(), false);
    assert!(names.validate().is_err());
}

#[test]
fn every_grid_mode_clips_scrolls_and_matches_pass_through_regions() {
    let mut app = BoxSession::default();
    app.layout.pass_blank = true;
    for mode in ViewMode::ALL {
        app.presentation.view = mode;
        for scale in [1.0, 1.5, 2.0] {
            let view = BoxView { scale };
            app.set_scroll_position(1.375_f64.min(view.maximum_scroll(&app)));
            for slot in 0..view.rows(&app) {
                let index = view.first_index(&app) + slot;
                if index >= app.items.len() {
                    break;
                }
                let r = view.item_rect(&app, slot);
                if r.height > 0 && r.width > 0 {
                    assert_eq!(
                        view.hit(&app, r.x + r.width / 2, r.y + r.height / 2),
                        Hit::Item(index)
                    );
                }
            }
            for y in (0..view.height(&app)).step_by(5) {
                let spans = view.interactive_spans(&app, y);
                for x in (0..app.layout.rect.width).step_by(3) {
                    assert_eq!(
                        spans.iter().any(|(l, r)| x >= *l && x < *r),
                        view.interactive(&app, x, y),
                        "{mode:?} {scale} {x},{y}"
                    );
                }
            }
            app.set_scroll_position(0.0);
            let r = view.item_rect(&app, 0);
            let marquee = Marquee {
                origin: (r.x, r.y),
                baseline: vec![],
            };
            marquee.update(&view, &mut app, r.x + r.width - 1, r.y + r.height - 1);
            assert!(app.selected.contains(&0));
            app.layout.collapsed = true;
            assert_eq!(view.rows(&app), 0);
            assert_eq!(view.hit(&app, 20, view.height(&app) + 1), Hit::Outside);
            app.layout.collapsed = false;
        }
    }
}

#[test]
fn display_and_filename_changes_undo_but_keep_runtime_preferences() {
    let mut model = workspace();
    let before = model.config().clone();
    let mut history = UndoHistory::default();
    model
        .edit_display(2, DisplayEdit::View(ViewMode::LargeIcons))
        .unwrap();
    model
        .set_filenames(FilenameVisibility {
            hide_shortcut_extension: true,
            ..Default::default()
        })
        .unwrap();
    history
        .record_organization(before, Default::default(), model.config())
        .unwrap();
    model.set_hotkey_enabled(false);
    let UndoStep::Organization { config, .. } = history.latest().unwrap().unwrap() else {
        panic!()
    };
    model.restore_organization(*config).unwrap();
    assert!(model.config().presentation.is_empty());
    assert!(!model.config().preferences.filenames.hide_shortcut_extension);
    assert!(!model.config().preferences.hotkey_enabled);
}

#[test]
fn new_display_settings_roundtrip_and_older_schema_defaults_are_safe() {
    let mut model = workspace();
    model
        .edit_display(2, DisplayEdit::View(ViewMode::ExtraLargeIcons))
        .unwrap();
    model.edit_display(2, DisplayEdit::Lock).unwrap();
    model
        .edit_display(2, DisplayEdit::Hide(vec![item("b.txt", None, None).target]))
        .unwrap();
    let mut value = serde_json::to_value(model.config()).unwrap();
    let loaded: Config = serde_json::from_value(value.clone()).unwrap();
    loaded.validate().unwrap();
    assert_eq!(loaded.presentation, model.config().presentation);
    value.as_object_mut().unwrap().remove("presentation");
    value["preferences"]
        .as_object_mut()
        .unwrap()
        .remove("filenames");
    let old: Config = serde_json::from_value(value).unwrap();
    old.validate().unwrap();
    assert!(old.presentation.is_empty());
    let mut invalid = model.config().clone();
    invalid.presentation.get_mut(&2).unwrap().order =
        vec![ItemTarget::from(PathBuf::from("relative"))];
    assert!(invalid.validate().is_err());
    model.remove_group(2).unwrap();
    assert!(!model.config().presentation.contains_key(&2));
    model.config().validate().unwrap();
}

#[test]
fn real_fixture_metadata_and_saved_display_settings_survive_repository_reload() {
    let snapshot = FsCatalog.scan(&root());
    let text = snapshot
        .items
        .iter()
        .find(|i| i.name == "计划.txt")
        .unwrap();
    assert_eq!(
        text.metadata.size_bytes,
        Some(
            std::fs::metadata(text.target.file_path().unwrap())
                .unwrap()
                .len()
        )
    );
    assert!(text.metadata.modified_ms.is_some());
    let output = std::env::current_dir()
        .unwrap()
        .join("test/output/presentation");
    std::fs::create_dir_all(&output).unwrap();
    let path = output.join(format!("{}.json", std::process::id()));
    let repository = JsonConfig::new(path.clone());
    let mut model = Workspace::new(Config::default(), vec![root()]).unwrap();
    model.refresh(vec![snapshot]);
    model
        .edit_display(2, DisplayEdit::Sort(SortKey::Size))
        .unwrap();
    model
        .edit_display(2, DisplayEdit::View(ViewMode::MediumIcons))
        .unwrap();
    repository.save(model.config()).unwrap();
    let loaded = repository.load().unwrap().unwrap().config;
    assert_eq!(loaded.presentation, model.config().presentation);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn free_positions_survive_view_sort_config_and_path_migration_without_changing_membership() {
    use desktop_organizer::domain::{
        desktop_surface::DesktopPosition,
        path_changes::{PathChange, PathChanges},
    };
    let mut model = workspace();
    model
        .edit_display(2, DisplayEdit::FreeLayout(true))
        .unwrap();
    let before_membership = model.config().manual.clone();
    let expected = model.config().presentation[&2].free.clone();
    let target = root().join("a.txt");
    model
        .edit_display(
            2,
            DisplayEdit::Place {
                expected,
                positions: vec![DesktopPosition {
                    target: target.clone().into(),
                    x: 37,
                    y: 59,
                }],
            },
        )
        .unwrap();
    let free = model.config().presentation[&2].free.clone();
    model
        .edit_display(2, DisplayEdit::View(ViewMode::Details))
        .unwrap();
    assert!(!model.config().presentation[&2].free_active());
    model
        .edit_display(2, DisplayEdit::View(ViewMode::LargeIcons))
        .unwrap();
    assert!(model.config().presentation[&2].free_active());
    assert_eq!(model.config().presentation[&2].free, free);
    model
        .edit_display(2, DisplayEdit::Sort(SortKey::Name))
        .unwrap();
    assert!(!model.config().presentation[&2].free.enabled);
    model
        .edit_display(2, DisplayEdit::FreeLayout(true))
        .unwrap();
    assert_eq!(model.config().presentation[&2].free, free);
    assert_eq!(model.config().manual, before_membership);
    let mut restored: Config =
        serde_json::from_slice(&serde_json::to_vec(model.config()).unwrap()).unwrap();
    assert_eq!(restored.presentation[&2].free, free);
    let renamed = root().join("renamed.txt");
    PathChanges(vec![PathChange {
        from: target,
        to: renamed.clone(),
        directory: false,
    }])
    .config(&mut restored)
    .unwrap();
    assert_eq!(
        restored.presentation[&2].free.positions[0].target,
        renamed.into()
    );
}

#[test]
fn free_move_preview_cancel_stale_commit_and_dpi_geometry_are_consistent() {
    use desktop_organizer::ui::free_move::FreeMove;
    for scale in [1., 1.25, 1.5, 2.] {
        let mut model = workspace();
        model
            .edit_display(2, DisplayEdit::FreeLayout(true))
            .unwrap();
        let mut app = BoxSession::preview("free".into());
        app.layout.rect.width = 900;
        app.layout.rect.height = 650;
        app.apply_projection(
            model
                .project()
                .into_iter()
                .find(|p| p.group.id == 2)
                .unwrap(),
        );
        let view = BoxView { scale };
        let target = app.items[0].target.clone();
        let original = app.presentation.free.clone();
        let drag =
            FreeMove::begin(&mut app, &view, std::slice::from_ref(&target), (100, 100)).unwrap();
        assert!(drag.update(&mut app, &view, (100 + view.px(37), 100 + view.px(59))));
        assert_eq!(app.presentation.free, original, "preview must not persist");
        let rect = view.item_rect(&app, 0);
        assert_eq!(view.hit(&app, rect.x + 3, rect.y + 3), Hit::Item(0));
        let edit = drag.finish(&mut app, &view).unwrap();
        assert!(app.free_preview.is_none());
        model.edit_display(2, edit.clone()).unwrap();
        assert!(
            model.edit_display(2, edit).is_err(),
            "stale baseline must fail"
        );
        app.apply_projection(
            model
                .project()
                .into_iter()
                .find(|p| p.group.id == 2)
                .unwrap(),
        );
        let saved = app.presentation.clone();
        let drag =
            FreeMove::begin(&mut app, &view, std::slice::from_ref(&target), (100, 100)).unwrap();
        drag.update(&mut app, &view, (130, 140));
        FreeMove::cancel(&mut app);
        assert!(drag.finish(&mut app, &view).is_none());
        assert_eq!(app.presentation, saved);
        let drag = FreeMove::begin(&mut app, &view, &[target], (100, 100)).unwrap();
        app.apply_projection(
            model
                .project()
                .into_iter()
                .find(|p| p.group.id == 2)
                .unwrap(),
        );
        assert!(
            !drag.update(&mut app, &view, (140, 140)),
            "refresh cancels pending preview"
        );
    }
}

#[test]
fn malformed_free_coordinates_are_atomic_and_old_config_defaults_to_sorted_layout() {
    use desktop_organizer::domain::desktop_surface::DesktopPosition;
    let mut model = workspace();
    model
        .edit_display(2, DisplayEdit::FreeLayout(true))
        .unwrap();
    let expected = model.config().presentation[&2].free.clone();
    let baseline = serde_json::to_vec(model.config()).unwrap();
    for (x, y) in [(-1, 0), (0, -1), (65537, 0), (0, i32::MAX)] {
        assert!(
            model
                .edit_display(
                    2,
                    DisplayEdit::Place {
                        expected: expected.clone(),
                        positions: vec![DesktopPosition {
                            target: root().join("a.txt").into(),
                            x,
                            y
                        }]
                    }
                )
                .is_err()
        );
        assert_eq!(serde_json::to_vec(model.config()).unwrap(), baseline);
    }
    let old: BoxPresentation = serde_json::from_str(r#"{"view":"MediumIcons"}"#).unwrap();
    assert!(!old.free_active());
    assert!(old.free.positions.is_empty());
}

#[test]
fn free_layout_overlap_marquee_and_pass_through_use_the_same_geometry() {
    use desktop_organizer::domain::desktop_surface::DesktopPosition;
    let mut model = workspace();
    model
        .edit_display(2, DisplayEdit::FreeLayout(true))
        .unwrap();
    let projection = model
        .project()
        .into_iter()
        .find(|p| p.group.id == 2)
        .unwrap();
    let positions = projection
        .items
        .iter()
        .map(|i| DesktopPosition {
            target: i.target.clone(),
            x: 31,
            y: 43,
        })
        .collect();
    model
        .edit_display(
            2,
            DisplayEdit::Place {
                expected: model.config().presentation[&2].free.clone(),
                positions,
            },
        )
        .unwrap();
    let mut app = BoxSession::preview("overlap".into());
    app.apply_projection(
        model
            .project()
            .into_iter()
            .find(|p| p.group.id == 2)
            .unwrap(),
    );
    for scale in [1., 1.25, 1.5, 2.] {
        let view = BoxView { scale };
        let r = view.item_rect(&app, 0);
        assert_eq!(
            view.hit(&app, r.x + 1, r.y + 1),
            Hit::Item(app.items.len() - 1)
        );
        Marquee {
            origin: (r.x, r.y),
            baseline: vec![],
        }
        .update(&view, &mut app, r.x + r.width, r.y + r.height);
        assert_eq!(app.selected, vec![app.items.len() - 1]);
        for pass in [true, false] {
            app.layout.pass_blank = pass;
            for y in (0..view.height(&app)).step_by(5) {
                let spans = view.interactive_spans(&app, y);
                for x in (0..app.layout.rect.width).step_by(5) {
                    assert_eq!(
                        view.interactive(&app, x, y),
                        spans.iter().any(|(a, b)| x >= *a && x < *b)
                    );
                }
            }
        }
    }
}

#[test]
fn free_layout_keyboard_follows_geometry_and_skips_covered_items_at_every_dpi() {
    use desktop_organizer::{domain::desktop_surface::DesktopPosition, ui::navigation::Direction};
    for scale in [1., 1.25, 1.5, 2.] {
        let mut app = BoxSession {
            items: (0..4)
                .map(|i| item(&format!("key-{i}.txt"), None, None))
                .collect(),
            ..Default::default()
        };
        app.presentation.view = ViewMode::MediumIcons;
        app.presentation.free.enabled = true;
        app.layout.rect.width = (600. * scale) as i32;
        app.layout.rect.height = (300. * scale) as i32;
        app.presentation.free.positions = [(0, 0), (200, 0), (0, 200), (200, 0)]
            .into_iter()
            .enumerate()
            .map(|(i, (x, y))| DesktopPosition {
                target: app.items[i].target.clone(),
                x,
                y,
            })
            .collect();
        let view = BoxView { scale };
        app.select(0, false);
        assert_eq!(view.navigate(&app, Direction::Right), Some(3));
        assert_eq!(view.navigate(&app, Direction::Down), Some(2));
        assert_eq!(view.navigate(&app, Direction::Left), Some(0));
        app.navigate_selection(3, true, false, false);
        assert_eq!(app.selected, vec![0]);
        assert_eq!(app.focused, Some(app.items[3].target.clone()));
        app.navigate_selection(3, true, false, true);
        assert_eq!(app.selected, vec![0, 3]);
        app.navigate_selection(2, false, true, false);
        assert_eq!(app.selected, vec![2, 3]);
        view.reveal_item(&mut app, 2);
        let visible = view.item_rect(&app, 2);
        assert!(visible.height > 0);
        assert!(visible.y >= view.viewport(&app).y);
        app.focused = None;
        app.selected.clear();
        assert_eq!(view.navigate(&app, Direction::End), Some(3));
        app.layout.collapsed = true;
        assert_eq!(view.navigate(&app, Direction::Home), None);
    }
}

#[test]
fn list_keyboard_reveals_last_item_without_changing_layout_or_membership() {
    use desktop_organizer::ui::navigation::Direction;
    let mut app = BoxSession {
        items: (0..50)
            .map(|i| item(&format!("key-{i}.txt"), None, None))
            .collect(),
        ..Default::default()
    };
    app.presentation.view = ViewMode::List;
    let view = BoxView { scale: 1.25 };
    let layout = app.layout.clone();
    assert_eq!(view.navigate(&app, Direction::End), Some(49));
    view.reveal_item(&mut app, 49);
    assert!(app.scroll_position() > 0.);
    assert!(view.first_index(&app) <= 49);
    assert!(view.first_index(&app) + view.rows(&app) > 49);
    app.select(49, false);
    assert_eq!(view.navigate(&app, Direction::Down), Some(49));
    assert_eq!(view.navigate(&app, Direction::Up), Some(48));
    assert_eq!(app.layout, layout);
    assert_eq!(app.items.len(), 50);
}

#[test]
fn desktop_grid_reserves_saved_cells_resolves_collisions_and_rejects_atomically() {
    use desktop_organizer::domain::desktop_surface::{DesktopPosition, DesktopSurface};
    let targets: Vec<_> = (0..8)
        .map(|i| item(&format!("grid-{i}.txt"), None, None).target)
        .collect();
    let mut grid = DesktopSurface {
        positions: vec![
            DesktopPosition {
                target: targets[0].clone(),
                x: 158,
                y: 3,
            },
            DesktopPosition {
                target: targets[1].clone(),
                x: 160,
                y: 0,
            },
        ],
    };
    grid.reflow(&targets, 3, (80, 84)).unwrap();
    assert_eq!((grid.positions[0].x, grid.positions[0].y), (160, 0));
    assert_eq!((grid.positions[1].x, grid.positions[1].y), (0, 84));
    assert_eq!(
        grid.positions
            .iter()
            .map(|p| (p.x, p.y))
            .collect::<BTreeSet<_>>()
            .len(),
        8
    );
    let before = grid.clone();
    assert!(grid.reflow(&targets, 0, (80, 84)).is_err());
    assert_eq!(grid, before);
    assert!(
        grid.reflow(&[targets[0].clone(), targets[0].clone()], 3, (80, 84))
            .is_err()
    );
    assert_eq!(grid, before);
    grid.reflow(&targets, 2, (80, 84)).unwrap();
    assert!(
        grid.positions
            .iter()
            .all(|p| p.x % 80 == 0 && p.y % 84 == 0 && p.x < 160)
    );
    assert_eq!(
        grid.positions
            .iter()
            .map(|p| (p.x, p.y))
            .collect::<BTreeSet<_>>()
            .len(),
        8
    );
}

#[test]
fn self_draw_grid_preview_shares_drag_hit_scroll_and_preserves_box_free_coordinates() {
    use desktop_organizer::{
        domain::desktop_surface::DesktopSurface,
        ui::{free_move::FreeMove, navigation::Direction},
    };
    for scale in [1., 1.25, 1.5, 2.] {
        let mut app = BoxSession {
            desktop_preview: true,
            items: (0..20)
                .map(|i| item(&format!("grid-{i}.txt"), None, None))
                .collect(),
            ..Default::default()
        };
        app.presentation.view = ViewMode::MediumIcons;
        app.presentation.desktop = Some(DesktopSurface::default());
        app.layout.rect.width = (360. * scale) as i32;
        app.layout.rect.height = (300. * scale) as i32;
        let view = BoxView { scale };
        let targets: Vec<_> = app.items.iter().map(|i| i.target.clone()).collect();
        let columns = view.columns(&app) as i32;
        let grid_cell = (
            app.presentation.view.icon_size() + 48,
            app.presentation.view.icon_size() + 52,
        );
        app.presentation
            .desktop
            .as_mut()
            .unwrap()
            .reflow(&targets, columns, grid_cell)
            .unwrap();
        let original = app.presentation.desktop.clone();
        let free = app.presentation.free.clone();
        let r = view.item_rect(&app, 0);
        assert_eq!(view.hit(&app, r.x + 10, r.y + 10), Hit::Item(0));
        assert_eq!(
            view.hit(&app, app.layout.rect.width - view.px(15), view.px(15)),
            Hit::Close
        );
        let start = (r.x + 10, r.y + 10);
        let drag = FreeMove::begin(&mut app, &view, &targets[..1], start).unwrap();
        assert!(drag.update(
            &mut app,
            &view,
            (start.0 + view.px(115), start.1 + view.px(20))
        ));
        assert_eq!(app.presentation.desktop, original);
        let prediction = FreeMove::preview(&app, &view);
        assert_eq!(prediction.iter().filter(|p| !p.displaced).count(), 1);
        assert_eq!(prediction.iter().filter(|p| p.displaced).count(), 1);
        let DisplayEdit::DesktopPositions {
            expected,
            positions,
        } = drag.finish(&mut app, &view).unwrap()
        else {
            panic!("grid edit")
        };
        assert_eq!(Some(expected), original);
        // The requested cell is occupied by item 1. The dragged item must
        // land there; the occupant takes the vacated source, not a distant row.
        assert_eq!((positions[0].x, positions[0].y), (grid_cell.0, 0));
        assert_eq!((positions[1].x, positions[1].y), (0, 0));
        assert_eq!(&positions[2..], &original.as_ref().unwrap().positions[2..]);
        assert!(
            positions
                .iter()
                .all(|p| p.x % grid_cell.0 == 0 && p.y % grid_cell.1 == 0)
        );
        assert_eq!(
            positions
                .iter()
                .map(|p| (p.x, p.y))
                .collect::<BTreeSet<_>>()
                .len(),
            20
        );
        app.presentation.desktop = Some(DesktopSurface { positions });
        assert_eq!(
            prediction.iter().find(|p| !p.displaced).unwrap().bounds,
            view.item_bounds(&app, 0)
        );
        assert_eq!(
            prediction.iter().find(|p| p.displaced).unwrap().bounds,
            view.item_bounds(&app, 1)
        );
        assert!(FreeMove::preview(&app, &view).is_empty());
        assert_eq!(app.presentation.free, free);
        assert_eq!(view.navigate(&app, Direction::End), Some(19));
        view.reveal_item(&mut app, 19);
        assert!(app.scroll_position() > 0.);
        assert!(view.item_rect(&app, 19).height > 0);
        assert_eq!(
            app.items
                .iter()
                .map(|i| i.target.clone())
                .collect::<Vec<_>>(),
            targets
        );
    }
}

#[test]
fn drop_prediction_matches_multi_item_commit_with_scroll_and_clears_on_cancel() {
    use desktop_organizer::{domain::desktop_surface::DesktopSurface, ui::free_move::FreeMove};
    for scale in [1., 1.25, 1.5, 2.] {
        for grid in [false, true] {
            let mut app = BoxSession {
                desktop_preview: grid,
                items: (0..16)
                    .map(|i| item(&format!("predict-{i}.txt"), None, None))
                    .collect(),
                ..Default::default()
            };
            app.presentation.view = ViewMode::MediumIcons;
            app.layout.rect.width = (480. * scale) as i32;
            app.layout.rect.height = (400. * scale) as i32;
            app.layout.rect.x = -1920;
            let view = BoxView { scale };
            let targets: Vec<_> = app.items.iter().map(|i| i.target.clone()).collect();
            if grid {
                let mut desktop = DesktopSurface::default();
                app.presentation.desktop = Some(desktop.clone());
                let icon = app.presentation.view.icon_size();
                desktop
                    .reflow(&targets, view.columns(&app) as i32, (icon + 48, icon + 52))
                    .unwrap();
                app.presentation.desktop = Some(desktop);
            } else {
                app.presentation.free.enabled = true;
            }
            app.set_scroll_position(0.375);
            let selected = vec![targets[4].clone(), targets[5].clone()];
            let r = view.item_bounds(&app, 4);
            let start = (r.x + view.px(11), r.y + view.px(17));
            let before = app.presentation.clone();
            let drag = FreeMove::begin(&mut app, &view, &selected, start).unwrap();
            drag.update(
                &mut app,
                &view,
                (start.0 + view.px(100), start.1 + view.px(10)),
            );
            let prediction = FreeMove::preview(&app, &view);
            let landed: Vec<_> = prediction
                .iter()
                .filter(|p| !p.displaced)
                .map(|p| p.bounds)
                .collect();
            assert_eq!(landed.len(), 2);
            assert_eq!(app.presentation, before);
            match drag.finish(&mut app, &view).unwrap() {
                DisplayEdit::DesktopPositions { positions, .. } => {
                    app.presentation.desktop = Some(DesktopSurface { positions })
                }
                DisplayEdit::Place { positions, .. } => {
                    app.presentation.free.place(positions).unwrap()
                }
                _ => panic!("position edit"),
            }
            assert_eq!(
                landed,
                vec![view.item_bounds(&app, 4), view.item_bounds(&app, 5)]
            );
            assert!(FreeMove::preview(&app, &view).is_empty());
            let saved = app.presentation.clone();
            let drag = FreeMove::begin(&mut app, &view, &selected, start).unwrap();
            drag.update(&mut app, &view, (start.0, start.1 + view.px(100)));
            assert!(!FreeMove::preview(&app, &view).is_empty());
            FreeMove::cancel(&mut app);
            assert!(FreeMove::preview(&app, &view).is_empty());
            assert!(drag.finish(&mut app, &view).is_none());
            assert_eq!(app.presentation, saved);
        }
    }
}

#[test]
fn page_navigation_uses_viewport_and_reveals_focus_at_each_dpi() {
    use desktop_organizer::{
        domain::dock::{DockAnchor, DockOptions, DockPresentation},
        ui::navigation::Direction,
    };
    for scale in [1., 1.25, 1.5, 2.] {
        for mode in 0..4 {
            let mut app = BoxSession {
                items: (0..100)
                    .map(|i| item(&format!("page-{i}.txt"), None, None))
                    .collect(),
                ..Default::default()
            };
            app.layout.rect.width = (600. * scale) as i32;
            app.layout.rect.height = (300. * scale) as i32;
            app.presentation.view = if mode == 0 {
                ViewMode::List
            } else {
                ViewMode::MediumIcons
            };
            if mode >= 2 {
                app.presentation.dock = Some(DockPresentation {
                    options: DockOptions {
                        anchor: if mode == 2 {
                            DockAnchor::Bottom
                        } else {
                            DockAnchor::Left
                        },
                        ..Default::default()
                    },
                    box_layout: app.layout.clone(),
                });
            }
            let view = BoxView { scale };
            let viewport = view.viewport(&app);
            let extent = if mode == 2 {
                viewport.width
            } else {
                viewport.height
            };
            let step = (extent / view.stride(&app)).max(1) as usize * view.columns(&app);
            app.select(1, false);
            let original = app.presentation.clone();
            assert_eq!(view.navigate(&app, Direction::PageDown), Some(1 + step));
            app.navigate_selection(1 + step, true, false, false);
            assert_eq!(app.selected, vec![1]);
            view.reveal_item(&mut app, 1 + step);
            let rect = view.item_rect(&app, 1 + step - view.first_index(&app));
            assert!(
                rect.width > 0 && rect.height > 0,
                "mode={mode} scale={scale} rect={rect:?} viewport={viewport:?} scroll={}",
                app.scroll_position()
            );
            assert_eq!(view.navigate(&app, Direction::PageUp), Some(1));
            app.select(99, false);
            assert_eq!(view.navigate(&app, Direction::PageDown), Some(99));
            app.select(0, false);
            assert_eq!(view.navigate(&app, Direction::PageUp), Some(0));
            assert_eq!(app.presentation, original);
        }
    }
}

#[test]
fn spatial_page_navigation_skips_occluded_items_and_uses_page_distance() {
    use desktop_organizer::{
        domain::desktop_surface::{DesktopPosition, DesktopSurface},
        ui::navigation::Direction,
    };
    for scale in [1., 1.25, 1.5, 2.] {
        for desktop in [false, true] {
            let mut app = BoxSession {
                desktop_preview: desktop,
                items: (0..6)
                    .map(|i| item(&format!("spatial-{i}.txt"), None, None))
                    .collect(),
                ..Default::default()
            };
            app.layout.rect.width = (600. * scale) as i32;
            app.layout.rect.height = (300. * scale) as i32;
            app.presentation.view = ViewMode::MediumIcons;
            let positions = [(0, 0), (0, 84), (0, 252), (0, 252), (0, 504), (200, 252)]
                .into_iter()
                .enumerate()
                .map(|(i, (x, y))| DesktopPosition {
                    target: app.items[i].target.clone(),
                    x,
                    y,
                })
                .collect();
            if desktop {
                app.presentation.desktop = Some(DesktopSurface { positions });
            } else {
                app.presentation.free.enabled = true;
                app.presentation.free.positions = positions;
            }
            let view = BoxView { scale };
            app.select(0, false);
            assert_eq!(view.navigate(&app, Direction::Down), Some(1));
            assert_eq!(view.navigate(&app, Direction::PageDown), Some(3));
            app.select(3, false);
            view.reveal_item(&mut app, 3);
            assert_eq!(view.navigate(&app, Direction::PageDown), Some(4));
            assert_eq!(view.navigate(&app, Direction::PageUp), Some(0));
        }
    }
}

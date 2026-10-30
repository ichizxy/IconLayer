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

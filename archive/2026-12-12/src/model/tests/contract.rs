use organizer::{
    CatalogItem, Change, Command, DesktopPixels, DesktopPlacement, DesktopPlacementMode, ItemId,
    ItemPlacement, LayoutState, ModelError, Organizer, OriginWitness, Position,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process,
    time::SystemTime,
};

fn item(id: &str) -> CatalogItem {
    CatalogItem {
        id: ItemId::new(id),
        label: format!("{id}.txt"),
        source: PathBuf::from(format!("desktop/{id}.txt")),
    }
}

fn measured(item: &CatalogItem, x: i32, y: i32) -> DesktopPlacement {
    DesktopPlacement {
        item: item.id.clone(),
        pixels: DesktopPixels { x, y, dpi: 144 },
    }
}

fn place(items: Vec<DesktopPlacement>) -> Command {
    Command::PlaceDesktopItems {
        items,
        grid_stack: BTreeSet::new(),
    }
}

fn custom_icon(item: &CatalogItem, icon: &str) -> Command {
    Command::SetIcon {
        item: item.id.clone(),
        icon: Some(icon.into()),
    }
}

fn witness(source: &str, file: Option<&str>) -> OriginWitness {
    OriginWitness {
        source_key: ItemId::new(source),
        file_key: file.map(ItemId::new),
        retired: false,
    }
}

#[test]
fn layout_round_trip_uses_the_current_catalogue_without_touching_source_files() {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let source = std::env::temp_dir().join(format!("desktop-model-{}-{stamp}.txt", process::id()));
    struct TempFile(PathBuf);
    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    use std::io::Write;
    fs::File::create_new(&source)
        .unwrap()
        .write_all(b"original document")
        .unwrap();
    let _cleanup = TempFile(source.clone());
    let plan = CatalogItem {
        source: source.clone(),
        ..item("plan")
    };
    let mut model = Organizer::from_catalog([plan.clone()]).unwrap();
    let pixels = measured(&plan, 257, 183);
    model.apply(place(vec![pixels.clone()])).unwrap();
    model.apply(custom_icon(&plan, "art.png")).unwrap();
    model.remember_origins([(plan.id.clone(), witness("plan", Some("volume-file-1")))]);
    let snapshot = model.snapshot();
    assert_eq!(snapshot.items[0].item.source, source);
    assert_eq!(
        snapshot.items[0].position,
        Some(Position { x: 171, y: 122 })
    );
    assert_eq!(snapshot.items[0].desktop_pixels, Some(pixels.pixels));
    assert_eq!(model.icon_override(&plan.id), Some(Path::new("art.png")));
    let saved = serde_json::to_vec(model.layout()).unwrap();
    let mut restarted =
        Organizer::from_layout([], serde_json::from_slice(&saved).unwrap()).unwrap();
    assert!(restarted.snapshot().items.is_empty());
    assert!(restarted.layout().references_icon(Path::new("art.png")));
    assert!(!restarted.can_undo());
    restarted.update_catalog([plan]).unwrap();
    assert_eq!(restarted.snapshot(), snapshot);
    assert_eq!(fs::read(source).unwrap(), b"original document");
}

#[test]
fn measured_plans_keep_top_order_and_revoke_old_grid_overlap_permission() {
    let [a, b, c] = [item("a"), item("b"), item("c")];
    let mut model = Organizer::from_catalog([a.clone(), b.clone(), c.clone()]).unwrap();
    let stacked = Command::PlaceDesktopItems {
        items: vec![
            measured(&a, -2, 56),
            measured(&b, -2, 56),
            measured(&c, 85, 56),
        ],
        grid_stack: BTreeSet::from([a.id.clone(), b.id.clone()]),
    };
    model.apply(stacked.clone()).unwrap();
    let first = model.snapshot();
    assert_eq!(first.items[0].position, Some(Position { x: 0, y: 37 }));
    assert_eq!(first.items[0].desktop_pixels.unwrap().x, -2);
    assert_eq!(
        first.desktop_stack,
        [a.id.clone(), b.id.clone(), c.id.clone()]
    );
    let repeat = model.apply(stacked).unwrap();
    assert_eq!(repeat.change, None);
    assert_eq!(repeat.revision, first.revision);
    model.apply(place(vec![measured(&b, 170, 60)])).unwrap();
    let moved = model.snapshot();
    assert_eq!(moved.desktop_stack, [a.id.clone(), c.id, b.id.clone()]);
    assert_eq!(moved.desktop_grid_stack, BTreeSet::from([a.id]));
    model
        .apply(Command::SetDesktopPlacementMode {
            mode: DesktopPlacementMode::Free,
        })
        .unwrap();
    model.apply(Command::Undo).unwrap();
    let restored = model.snapshot();
    assert_eq!(restored.desktop_stack, first.desktop_stack);
    assert_eq!(restored.desktop_grid_stack, first.desktop_grid_stack);
    assert_eq!(restored.items, first.items);
    assert_eq!(restored.desktop_placement_mode, DesktopPlacementMode::Free);
}

#[test]
fn shell_arrivals_and_fallback_anchors_do_not_consume_move_undo() {
    let [a, new, neighbor] = [item("a"), item("new"), item("neighbor")];
    let mut model = Organizer::from_catalog([a.clone(), neighbor.clone()]).unwrap();
    model.apply(place(vec![measured(&a, 58, 24)])).unwrap();
    model.apply(custom_icon(&a, "color.png")).unwrap();
    let revision = model.revision();
    model
        .update_catalog([a, new.clone(), neighbor.clone()])
        .unwrap();
    let arrived = measured(&new, 257, 183);
    model.remember_desktop_arrivals(&[arrived.clone()]).unwrap();
    let anchor = Position { x: 18, y: 23 };
    model
        .retain_placement_anchors(&[(neighbor.id, anchor)])
        .unwrap();
    assert_eq!(model.revision(), revision);
    assert_eq!(
        model.apply(Command::Undo).unwrap().change,
        Some(Change::Undone)
    );
    let restored = model.snapshot();
    assert_eq!(restored.items[0].icon_override, None);
    assert_eq!(restored.items[0].desktop_pixels.unwrap().x, 58);
    assert_eq!(restored.items[1].position, Some(anchor));
    assert_eq!(restored.items[2].desktop_pixels, Some(arrived.pixels));
    model.apply(Command::Undo).unwrap();
    let restored = model.snapshot();
    assert_eq!(restored.items[0].position, None);
    assert_eq!(restored.items[2].desktop_pixels, Some(arrived.pixels));
    assert!(!model.can_undo());
}

#[test]
fn confirmed_rename_beats_stale_destination_and_preserves_undo_identity() {
    let [current, stale, fresh] = [item("current"), item("renamed"), item("replacement")];
    let mut model = Organizer::from_catalog([current.clone(), stale.clone()]).unwrap();
    model
        .apply(place(vec![
            measured(&current, 100, 90),
            measured(&stale, 20, 20),
        ]))
        .unwrap();
    model.apply(custom_icon(&current, "green.png")).unwrap();
    model.remember_origins([
        (current.id.clone(), witness("current", Some("file-key"))),
        (stale.id.clone(), witness("renamed", None)),
    ]);
    model.retire_tentative(&stale.id);
    model.retire_tentative(&current.id);
    assert!(model.layout().origin_witnesses()[&stale.id].retired);
    assert!(!model.layout().origin_witnesses()[&current.id].retired);

    model
        .retain_renamed_identity(&current.id, &stale.id)
        .unwrap();
    model.update_catalog([fresh, stale.clone()]).unwrap();
    let witness = witness("renamed", Some("file-key"));
    model.remember_origins([(stale.id.clone(), witness.clone())]);
    assert_eq!(
        model.layout().origin_witnesses().get(&stale.id),
        Some(&witness)
    );
    assert!(!model.layout().origin_witnesses().contains_key(&current.id));
    let snapshot = model.snapshot();
    assert_eq!(snapshot.desktop_stack, [stale.id.clone()]);
    assert_eq!(
        snapshot.items[0].desktop_pixels,
        Some(measured(&current, 100, 90).pixels)
    );
    assert_eq!(snapshot.items[0].icon_override, Some("green.png".into()));
    assert_eq!(snapshot.items[1].position, None);
    model.apply(Command::Undo).unwrap();
    assert_eq!(model.icon_override(&stale.id), None);
    assert_eq!(model.snapshot().items[0].desktop_pixels.unwrap().x, 100);
}

#[test]
fn invalid_catalogues_and_commands_do_not_publish_partial_state() {
    let a = item("a");
    let mut model = Organizer::from_catalog([a.clone()]).unwrap();
    let missing = item("missing");
    let row = measured(&a, 128, 75);
    let invalid_row = DesktopPlacement {
        pixels: DesktopPixels {
            dpi: 0,
            ..row.pixels
        },
        ..row.clone()
    };
    let initial = model.snapshot();
    assert_eq!(
        model.update_catalog([a.clone(), a.clone()]),
        Err(ModelError::DuplicateItem(a.id.clone()))
    );
    assert_eq!(
        model.apply(place(vec![row.clone(), measured(&missing, 20, 40)])),
        Err(ModelError::MissingItem(missing.id.clone()))
    );
    assert_eq!(
        model.apply(place(vec![row.clone(), row.clone()])),
        Err(ModelError::InvalidPlacement)
    );
    assert_eq!(
        model.apply(Command::PlaceDesktopItems {
            items: vec![row.clone()],
            grid_stack: BTreeSet::from([missing.id]),
        }),
        Err(ModelError::InvalidPlacement)
    );
    assert_eq!(
        model.apply(custom_icon(&a, "")),
        Err(ModelError::EmptyIconPath)
    );
    assert_eq!(
        model.remember_desktop_arrivals(&[row, invalid_row]),
        Err(ModelError::InvalidPlacement)
    );
    assert_eq!(model.snapshot(), initial);
    assert!(!model.can_undo());
    assert_eq!(model.apply(Command::Undo).unwrap().change, None);
    assert_eq!(
        model.apply(Command::MoveDesktopItems {
            items: vec![a.id],
            position: Position { x: 0, y: 0 },
        }),
        Err(ModelError::InvalidPlacement)
    );
}

#[test]
fn logical_placement_replaces_measurement_and_undo_restores_it() {
    let a = item("a");
    let mut model = Organizer::from_catalog([a.clone()]).unwrap();
    let row = measured(&a, 257, 183);
    model.apply(place(vec![row.clone()])).unwrap();
    let set = Command::SetDesktopPositions {
        items: vec![ItemPlacement {
            item: a.id,
            position: Some(Position { x: 32, y: 16 }),
        }],
    };
    model.apply(set.clone()).unwrap();
    let layout = model.snapshot();
    assert_eq!(layout.items[0].position, Some(Position { x: 32, y: 16 }));
    assert_eq!(layout.items[0].desktop_pixels, None);
    assert!(layout.desktop_stack.is_empty());
    assert_eq!(model.apply(set).unwrap().change, None);
    model.apply(Command::Undo).unwrap();
    assert_eq!(model.snapshot().items[0].desktop_pixels, Some(row.pixels));
}

#[test]
fn legacy_layout_adopts_native_desktop_records_but_not_imported_references() {
    let legacy = json!({
        "revision": 9, "next_box": 3, "next_separator": 0,
        "boxes": {"3": {"members": ["native", "boxed"], "ignored": "old boxes need not parse"}},
        "positions": {"native": {"x": 40, "y": 20}, "external": {"x": 40, "y": 20}},
        "desktop_placement_mode": "free",
        "desktop_pixels": {"native": {"x": 60, "y": 30, "dpi": 144}, "external": {"x": 60, "y": 30, "dpi": 144}},
        "desktop_stack": ["external", "native"], "desktop_grid_stack": ["external", "native"],
        "icons": {"native": "keep.ico", "external": "ignore.ico", "pin": "ditto.ico"},
        "dock": ["native", "external"],
        "origin_witnesses": {"native": witness("native", Some("real-file")), "external": witness("external", None)},
        "external": {"external": {"id": "external", "source": "elsewhere.txt", "filesystem": true}},
        "reference_only": ["pin"]
    });
    assert!(serde_json::from_value::<LayoutState>(legacy.clone()).is_err());
    let layout = LayoutState::from_legacy_json(legacy).unwrap();
    assert_eq!(
        layout.icon_paths().collect::<Vec<_>>(),
        [Path::new("keep.ico")]
    );
    assert_eq!(layout.origin_witnesses().len(), 1);
    let native = item("native");
    let boxed = item("boxed");
    let model = Organizer::from_layout([native.clone(), boxed], layout).unwrap();
    let snapshot = model.snapshot();
    assert_eq!(snapshot.revision, 9);
    assert_eq!(snapshot.desktop_placement_mode, DesktopPlacementMode::Free);
    assert_eq!(snapshot.desktop_stack, [native.id.clone()]);
    assert_eq!(snapshot.desktop_grid_stack, BTreeSet::from([native.id]));
    assert_eq!(snapshot.items.len(), 2);
    assert_eq!(snapshot.items[0].position, None);
    assert_eq!(snapshot.items[1].position, Some(Position { x: 40, y: 20 }));
    let value = serde_json::to_value(model.layout()).unwrap();
    assert!(value.get("boxes").is_none());
    assert!(value.get("external").is_none());
    assert!(value.get("dock").is_none());
    assert!(LayoutState::from_legacy_json(json!({"future_field": true})).is_err());
    assert!(LayoutState::from_legacy_json(json!([])).is_err());
}

#[test]
fn corrupt_saved_positions_and_non_desktop_agent_commands_are_rejected() {
    let bad = json!({
        "positions": {"a": {"x": 1, "y": 1}},
        "desktop_pixels": {"a": {"x": 1, "y": 1, "dpi": 1920}}
    });
    assert!(matches!(
        Organizer::from_layout([], serde_json::from_value(bad).unwrap()),
        Err(ModelError::InvalidLayout)
    ));
    assert!(
        serde_json::from_value::<Command>(
            json!({"kind": "set_pinned", "item": "a", "pinned": true})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<Command>(
            json!({"kind": "place_desktop_items", "items": [], "grid_stack": []})
        )
        .is_err()
    );
    assert_eq!(
        serde_json::from_value::<Command>(
            json!({"kind": "set_desktop_placement_mode", "mode": "free"})
        )
        .unwrap(),
        Command::SetDesktopPlacementMode {
            mode: DesktopPlacementMode::Free
        }
    );
}

#[test]
fn diagnostic_binary_outputs_desktop_deltas_and_rejects_live_flags() {
    let exe = env!("CARGO_BIN_EXE_organizer");
    let out = process::Command::new(exe).arg("smoke").output().unwrap();
    assert!(out.status.success());
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["scenario"], "desktop_placement");
    assert_eq!(value["arranged"]["desktop_stack"], json!(["sample-plan"]));
    assert_eq!(
        value["after_undo"]["items"][0]["position"],
        json!({"x": 200, "y": 140})
    );
    assert_eq!(value["after_undo"]["items"][1]["position"], Value::Null);
    let out = process::Command::new(exe)
        .arg("--takeover-desktop")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}

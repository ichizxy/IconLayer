use organizer::{
    BoxBackground, BoxId, CatalogItem, Change, Command, ContainerForm, Home, ItemId, ModelError,
    Organizer,
};
use serde_json::Value;
use std::{fs, path::PathBuf, process, slice::from_ref, time::SystemTime};

fn sample(id: &ItemId, source: PathBuf) -> CatalogItem {
    CatalogItem {
        id: id.clone(),
        label: "计划".into(),
        source,
    }
}

struct TempSource(PathBuf);
impl Drop for TempSource {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn shell_arrival_pixels_do_not_rehome_items_or_consume_layout_undo() {
    use organizer::{DesktopPixels, DesktopPlacement};
    let loose = ItemId::new("loose");
    let boxed = ItemId::new("boxed");
    let mut model =
        Organizer::from_catalog([&loose, &boxed].map(|id| sample(id, PathBuf::from("fixture"))))
            .unwrap();
    model
        .apply(Command::CreateBox {
            id: BoxId(1),
            title: "box".into(),
        })
        .unwrap();
    model
        .apply(Command::Place {
            item: boxed.clone(),
            home: Home::Box(BoxId(1)),
        })
        .unwrap();
    let pixels = DesktopPixels {
        x: 257,
        y: 183,
        dpi: 144,
    };
    model
        .remember_desktop_arrivals(
            &[loose.clone(), boxed.clone()].map(|item| DesktopPlacement { item, pixels }),
        )
        .unwrap();
    let snapshot = model.snapshot();
    let boxed_row = snapshot.items.iter().find(|r| r.item.id == boxed).unwrap();
    assert_eq!(boxed_row.home, Home::Box(BoxId(1)));
    assert_eq!(boxed_row.desktop_pixels, None);
    model.apply(Command::Undo).unwrap();
    let snapshot = model.snapshot();
    assert_eq!(
        snapshot
            .items
            .iter()
            .find(|r| r.item.id == boxed)
            .unwrap()
            .home,
        Home::Desktop
    );
    assert_eq!(
        snapshot
            .items
            .iter()
            .find(|r| r.item.id == loose)
            .unwrap()
            .desktop_pixels,
        Some(pixels)
    );
}

#[test]
fn organizer_round_trip_never_moves_or_changes_the_source() -> Result<(), Box<dyn std::error::Error>>
{
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_nanos();
    let source =
        std::env::temp_dir().join(format!("organizer-source-{}-{stamp}.txt", process::id()));
    use std::io::Write;
    fs::File::create_new(&source)?.write_all(b"original document")?;
    let _cleanup = TempSource(source.clone());
    let id = ItemId::new("stable-catalog-item");
    let box_id = BoxId(1);
    let mut model = Organizer::from_catalog([sample(&id, source.clone())])?;
    let created = model.apply(Command::CreateBox {
        id: box_id,
        title: " 待办 ".into(),
    })?;
    assert_eq!(
        created.change,
        Some(Change::BoxCreated {
            id: box_id,
            title: "待办".into()
        })
    );
    let move_to_box = model.apply(Command::Place {
        item: id.clone(),
        home: Home::Box(box_id),
    })?;
    assert_eq!(
        move_to_box.change,
        Some(Change::HomeChanged {
            item: id.clone(),
            from: Home::Desktop,
            to: Home::Box(box_id)
        })
    );
    model.apply(Command::SetPinned {
        item: id.clone(),
        pinned: true,
    })?;
    let icon = PathBuf::from("application-artwork/plan.ico");
    model.apply(Command::SetIcon {
        item: id.clone(),
        icon: Some(icon.clone()),
    })?;
    let organized = model.snapshot();
    assert_eq!(organized.items.len(), 1);
    assert_eq!(organized.items[0].item.source, source);
    assert_eq!(organized.items[0].home, Home::Box(box_id));
    assert_eq!(organized.items[0].icon_override, Some(icon));
    assert_eq!(organized.dock.as_slice(), from_ref(&id));
    let restored = model.apply(Command::SetIcon {
        item: id.clone(),
        icon: None,
    })?;
    assert_eq!(
        restored.change,
        Some(Change::IconChanged {
            item: id.clone(),
            icon_override: None
        })
    );
    assert_eq!(model.snapshot().items[0].home, Home::Box(box_id));
    assert_eq!(model.snapshot().dock.as_slice(), from_ref(&id));
    model.apply(Command::Place {
        item: id.clone(),
        home: Home::Desktop,
    })?;
    assert_eq!(model.snapshot().dock.as_slice(), from_ref(&id));
    model.apply(Command::SetPinned {
        item: id,
        pinned: false,
    })?;
    let released = model.snapshot();
    assert_eq!(released.revision, 7);
    assert_eq!(released.items[0].item.source, source);
    assert_eq!(released.items[0].home, Home::Desktop);
    assert_eq!(released.items[0].icon_override, None);
    assert!(released.dock.is_empty());
    assert_eq!(fs::read(&source)?, b"original document");
    Ok(())
}

#[test]
fn invalid_and_idempotent_commands_do_not_publish_a_new_revision() {
    let id = ItemId::new("stable");
    let original = sample(&id, "same-source.txt".into());
    assert!(matches!(
        Organizer::from_catalog([original.clone(), original.clone()]),
        Err(ModelError::DuplicateItem(duplicate)) if duplicate == id
    ));
    let mut model = Organizer::from_catalog([original]).unwrap();
    let start = model.snapshot();
    assert_eq!(
        model.apply(Command::Place {
            item: id.clone(),
            home: Home::Box(BoxId(999))
        }),
        Err(ModelError::MissingBox(BoxId(999)))
    );
    assert!(matches!(
        model.apply(Command::SetPinned {
            item: ItemId::new("unknown"),
            pinned: true
        }),
        Err(ModelError::MissingItem(_))
    ));
    assert_eq!(
        model.apply(Command::SetIcon {
            item: id.clone(),
            icon: Some(PathBuf::new())
        }),
        Err(ModelError::EmptyIconPath)
    );
    assert_eq!(
        model
            .apply(Command::Place {
                item: id.clone(),
                home: Home::Desktop
            })
            .unwrap()
            .change,
        None
    );
    assert_eq!(model.snapshot(), start);
    model
        .apply(Command::SetPinned {
            item: id.clone(),
            pinned: true,
        })
        .unwrap();
    let repeated = model
        .apply(Command::SetPinned {
            item: id.clone(),
            pinned: true,
        })
        .unwrap();
    assert_eq!(repeated.change, None);
    assert_eq!(repeated.revision, 1);
    assert_eq!(model.snapshot().dock, [id]);
}

#[test]
fn box_background_defaults_for_legacy_layout_and_survives_dock_and_undo()
-> Result<(), Box<dyn std::error::Error>> {
    let id = BoxId(1);
    let mut model = Organizer::from_catalog([])?;
    model.apply(Command::CreateBox {
        id,
        title: "项目".into(),
    })?;
    let mut old = serde_json::to_value(model.layout())?;
    assert!(
        old["boxes"]["1"]
            .as_object_mut()
            .unwrap()
            .remove("background")
            .is_some()
    );
    let mut model = Organizer::from_layout([], serde_json::from_value(old)?)?;
    let original = model.snapshot();
    assert_eq!(original.boxes[0].background, BoxBackground::Opaque);
    let command =
        serde_json::from_str(r#"{"kind":"set_box_background","id":1,"background":"transparent"}"#)?;
    model.apply(command)?;
    model.apply(Command::SetContainerForm {
        id,
        form: ContainerForm::Dock,
        first_box_bounds: None,
    })?;
    let mut model = Organizer::from_layout(
        [],
        serde_json::from_value(serde_json::to_value(model.layout())?)?,
    )?;
    model.apply(Command::SetContainerForm {
        id,
        form: ContainerForm::Box,
        first_box_bounds: None,
    })?;
    assert_eq!(model.snapshot().boxes[0].bounds, original.boxes[0].bounds);
    assert_eq!(
        model.snapshot().boxes[0].background,
        BoxBackground::Transparent
    );
    let change = Command::SetBoxBackground {
        id,
        background: BoxBackground::Translucent,
    };
    model.apply(change.clone())?;
    assert!(model.apply(change)?.change.is_none());
    model.apply(Command::Undo)?;
    assert_eq!(
        model.snapshot().boxes[0].background,
        BoxBackground::Transparent
    );
    Ok(())
}

#[test]
fn default_binary_emits_a_model_projection_and_rejects_live_flags() {
    let exe = env!("CARGO_BIN_EXE_organizer");
    let output = process::Command::new(exe).output().unwrap();
    assert!(output.status.success());
    let snapshot: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(snapshot["changes"].as_array().unwrap().len(), 7);
    assert_eq!(snapshot["organized"]["dock"][0], "sample-plan");
    assert_eq!(snapshot["after_icon_restore"]["dock"][0], "sample-plan");
    assert_eq!(snapshot["after_release"]["dock"], serde_json::json!([]));
    let output = process::Command::new(exe)
        .arg("--takeover-desktop")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

#[test]
fn persisted_boxes_preserve_geometry_order_and_independent_references() {
    use organizer::{Bounds, ItemPlacement, LayoutState, Position};
    let ids = [ItemId::new("a"), ItemId::new("b"), ItemId::new("c")];
    let catalog = [
        sample(&ids[0], "A.txt".into()),
        sample(&ids[1], "B.txt".into()),
        sample(&ids[2], "C.txt".into()),
    ];
    let mut model = Organizer::from_catalog(catalog.clone()).unwrap();
    let bounds = Bounds {
        x: 24,
        y: 40,
        width: 256,
        height: 232,
    };
    model
        .apply(Command::AddBox {
            title: "项目".into(),
            bounds,
        })
        .unwrap();
    model
        .apply(Command::AddBox {
            title: "材料".into(),
            bounds,
        })
        .unwrap();
    let a = |position| ItemPlacement {
        item: ids[0].clone(),
        position,
    };
    let b = || ItemPlacement {
        item: ids[1].clone(),
        position: None,
    };
    model
        .apply(Command::PlaceItems {
            items: vec![a(Some(Position { x: 48, y: 56 }))],
            home: Home::Desktop,
            before: None,
        })
        .unwrap();
    model
        .apply(Command::PlaceItems {
            items: vec![a(None)],
            home: Home::Box(BoxId(1)),
            before: None,
        })
        .unwrap();
    model
        .apply(Command::PlaceItems {
            items: vec![b()],
            home: Home::Box(BoxId(1)),
            before: Some(ids[0].clone()),
        })
        .unwrap();
    model
        .apply(Command::SetPinned {
            item: ids[0].clone(),
            pinned: true,
        })
        .unwrap();
    model
        .apply(Command::SetIcon {
            item: ids[0].clone(),
            icon: Some("red.ico".into()),
        })
        .unwrap();
    let moved = Bounds {
        x: 144,
        y: 96,
        width: 320,
        ..bounds
    };
    model
        .apply(Command::SetBoxBounds {
            id: BoxId(1),
            bounds: moved,
        })
        .unwrap();
    let snapshot = model.snapshot();
    assert_eq!(snapshot.boxes[0].members, [ids[1].clone(), ids[0].clone()]);
    assert_eq!(snapshot.boxes[0].bounds, moved);
    assert_eq!(snapshot.items[2].home, Home::Desktop);
    assert_eq!(snapshot.items[0].position, Some(Position { x: 48, y: 56 }));
    assert_eq!(snapshot.items[0].icon_override, Some("red.ico".into()));
    assert_eq!(snapshot.dock, [ids[0].clone()]);
    let bytes = serde_json::to_vec(model.layout()).unwrap();
    let layout: LayoutState = serde_json::from_slice(&bytes).unwrap();
    let mut restarted = Organizer::from_layout(catalog.iter().skip(1).cloned(), layout).unwrap();
    assert_eq!(
        restarted.snapshot().boxes[0].members,
        snapshot.boxes[0].members
    );
    assert!(!restarted.can_undo());
    restarted.update_catalog(catalog).unwrap();
    assert_eq!(restarted.snapshot(), snapshot);
    restarted
        .apply(Command::DissolveBox { id: BoxId(1) })
        .unwrap();
    let dissolved = restarted.snapshot();
    assert_eq!(dissolved.items[0].home, Home::Desktop);
    assert_eq!(dissolved.dock, snapshot.dock);
    assert_eq!(
        dissolved.items[0].icon_override,
        snapshot.items[0].icon_override
    );
    let undone = restarted.apply(Command::Undo).unwrap();
    assert_eq!(undone.revision, snapshot.revision + 2);
    assert_eq!(restarted.snapshot().boxes, snapshot.boxes);
    assert_eq!(restarted.snapshot().items, snapshot.items);
}

#[test]
fn placement_is_atomic_and_undo_never_recycles_box_ids() {
    use organizer::{Bounds, ItemPlacement};
    let id = ItemId::new("visible");
    let mut model = Organizer::from_catalog([sample(&id, "A.txt".into())]).unwrap();
    let create = || Command::AddBox {
        title: "盒子".into(),
        bounds: Bounds::default(),
    };
    model.apply(create()).unwrap();
    let before = model.snapshot();
    assert!(matches!(
        model.apply(Command::PlaceItems {
            items: vec![
                ItemPlacement {
                    item: id.clone(),
                    position: None
                },
                ItemPlacement {
                    item: ItemId::new("missing"),
                    position: None
                },
            ],
            home: Home::Box(BoxId(1)),
            before: None,
        }),
        Err(ModelError::MissingItem(_))
    ));
    assert_eq!(model.snapshot(), before);
    model.apply(Command::Undo).unwrap();
    model.apply(create()).unwrap();
    assert_eq!(model.snapshot().boxes[0].id, BoxId(2));
}

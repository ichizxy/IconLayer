use organizer::{BoxId, CatalogItem, Change, Command, Home, ItemId, ModelError, Organizer};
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

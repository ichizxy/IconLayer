use desktop_organizer::{
    application::{ports::FileCatalog, workspace::Workspace},
    domain::{
        catalog::*,
        layout::{BoxLayout, Monitor, Rect},
        organizer::{Config, GroupKind},
    },
    infrastructure::catalog::FsCatalog,
};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop")
}
fn monitor() -> Monitor {
    Monitor {
        name: "test".into(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        work: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1040,
        },
        dpi: 96,
        primary: true,
    }
}
fn model() -> Workspace {
    let mut model = Workspace::new(Config::default(), vec![root()]).unwrap();
    model.refresh(vec![FsCatalog.scan(&root())]);
    model
}
fn native(model: &mut Workspace) -> (u64, Item) {
    let item = FsCatalog
        .scan(&root())
        .items
        .into_iter()
        .find(|item| item.name == "计划.txt")
        .unwrap();
    let group = model
        .release_to_desktop(std::slice::from_ref(&item.target), &monitor(), (500, 500))
        .unwrap();
    (group, item)
}
fn missing(model: &mut Workspace) {
    // Model-only completed scan, deliberately does not delete the fixture file.
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: Vec::new(),
    }]);
}
fn external(model: &mut Workspace, group: u64) -> ItemTarget {
    let path = std::path::absolute("README.md").unwrap();
    let target = ItemTarget::FileSystem(path.clone());
    model
        .map_drop(std::slice::from_ref(&target), group)
        .unwrap();
    model.refresh(vec![FsCatalog.scan(path.parent().unwrap())]);
    target
}

#[test]
fn legacy_external_native_reference_is_rescued_without_moving_its_source() {
    let mut model = model();
    let (native, item) = native(&mut model);
    let target = external(&mut model, native);
    let bytes = std::fs::read(target.file_path().unwrap()).unwrap();
    let changes = model.reconcile_native_references(&[monitor()]).unwrap();
    assert_eq!((changes.rescued, changes.returned), (1, 0));
    let recovery = model.config().native_recovery_group.unwrap();
    let projection = model
        .project()
        .into_iter()
        .find(|p| p.group.id == recovery)
        .unwrap();
    assert!(projection.presentation.desktop.is_none());
    assert!(projection.items.iter().any(|item| item.target == target));
    assert_eq!(model.config().classify(&item), native);
    assert_eq!(model.config().native_recoveries[0].previous_group, native);
    assert_eq!(std::fs::read(target.file_path().unwrap()).unwrap(), bytes);
    assert!(
        !model
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .changed()
    );
}

#[test]
fn confirmed_missing_native_file_is_visible_then_returns_to_its_saved_membership() {
    let mut model = model();
    let (native, item) = native(&mut model);
    let bytes = std::fs::read(item.target.file_path().unwrap()).unwrap();
    missing(&mut model);
    assert_eq!(
        model
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .rescued,
        1
    );
    let recovery = model.config().native_recovery_group.unwrap();
    let view = model
        .project()
        .into_iter()
        .find(|p| p.group.id == recovery)
        .unwrap();
    assert_eq!(view.items[0].target, item.target);
    assert_eq!(view.items[0].availability, Availability::Missing);
    let snapshot = model.backup_snapshot().unwrap();
    let encoded = serde_json::to_vec(&snapshot).unwrap();
    let mut restored =
        Workspace::new(serde_json::from_slice(&encoded).unwrap(), vec![root()]).unwrap();
    assert!(
        !restored
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .changed()
    );
    restored.refresh(vec![FsCatalog.scan(&root())]);
    let result = restored.reconcile_native_references(&[monitor()]).unwrap();
    assert_eq!((result.rescued, result.returned), (0, 1));
    assert_eq!(restored.config().classify(&item), native);
    assert!(restored.config().native_recoveries.is_empty());
    assert_eq!(
        std::fs::read(item.target.file_path().unwrap()).unwrap(),
        bytes
    );
}

#[test]
fn pending_inaccessible_and_partial_scans_never_trigger_a_missing_reassignment() {
    let mut model = model();
    let (native, item) = native(&mut model);
    for state in [
        DirectoryState::Inaccessible("拒绝访问".into()),
        DirectoryState::Partial("读取中断".into()),
    ] {
        model.refresh(vec![DirectorySnapshot {
            root: root(),
            state,
            items: Vec::new(),
        }]);
        assert!(
            !model
                .reconcile_native_references(&[monitor()])
                .unwrap()
                .changed()
        );
        assert_eq!(model.config().classify(&item), native);
        assert!(model.config().native_recovery_group.is_none());
        assert!(model.missing_references().is_empty());
    }
}

#[test]
fn explicit_file_assignment_cancels_the_return_hint_even_for_the_current_recovery_box() {
    let mut model = model();
    let (_, item) = native(&mut model);
    missing(&mut model);
    model.reconcile_native_references(&[monitor()]).unwrap();
    let recovery = model.config().native_recovery_group.unwrap();
    model
        .assign_targets(std::slice::from_ref(&item.target), recovery)
        .unwrap();
    assert!(model.config().native_recoveries.is_empty());
    model.refresh(vec![FsCatalog.scan(&root())]);
    assert!(
        !model
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .changed()
    );
    assert_eq!(model.config().classify(&item), recovery);
}

#[test]
fn missing_system_item_preserves_identity_and_explicit_assignment_wins() {
    let mut model = model();
    let item = Item {
        target: ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into()),
        name: "此电脑".into(),
        kind: ItemKind::Shell,
        availability: Availability::Available,
        metadata: Default::default(),
    };
    model.refresh_shell(vec![item.clone()]);
    let native = model
        .release_to_desktop(std::slice::from_ref(&item.target), &monitor(), (500, 500))
        .unwrap();
    model
        .restore_backup(model.backup_snapshot().unwrap(), &[monitor()])
        .unwrap();
    model.refresh_shell(Vec::new());
    model.reconcile_native_references(&[monitor()]).unwrap();
    let recovery = model.config().native_recovery_group.unwrap();
    assert_eq!(model.config().native_recoveries[0].previous_group, native);
    assert_eq!(
        model
            .project()
            .into_iter()
            .find(|p| p.group.id == recovery)
            .unwrap()
            .items[0]
            .name,
        "此电脑"
    );
    model
        .assign_targets(std::slice::from_ref(&item.target), recovery)
        .unwrap();
    assert!(model.config().native_recoveries.is_empty());
    model.refresh_shell(vec![item.clone()]);
    assert!(
        !model
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .changed()
    );
    assert_eq!(model.config().classify(&item), recovery);
}

#[test]
fn dissolving_the_recovery_box_unmaps_broken_references_without_recreating_it() {
    let mut model = model();
    let (native, item) = native(&mut model);
    let outside = external(&mut model, native);
    missing(&mut model);
    model.reconcile_native_references(&[monitor()]).unwrap();
    let recovery = model.config().native_recovery_group.unwrap();
    model.dissolve_group(recovery, &[monitor()]).unwrap();
    assert!(model.config().native_recovery_group.is_none());
    assert!(model.config().native_recoveries.is_empty());
    assert!(
        !model
            .config()
            .references
            .contains(item.target.file_path().unwrap())
    );
    assert!(
        !model
            .config()
            .references
            .contains(outside.file_path().unwrap())
    );
    assert!(
        !model
            .reconcile_native_references(&[monitor()])
            .unwrap()
            .changed()
    );
    assert!(item.target.file_path().unwrap().is_file());
    assert!(outside.file_path().unwrap().is_file());
}

#[test]
fn invalid_recovery_metadata_is_rejected_and_full_capacity_failure_is_atomic() {
    let mut model = model();
    let (_, item) = native(&mut model);
    missing(&mut model);
    model.reconcile_native_references(&[monitor()]).unwrap();
    let mut invalid = model.config().clone();
    invalid
        .native_recoveries
        .push(invalid.native_recoveries[0].clone());
    assert!(invalid.validate().is_err());
    invalid = model.config().clone();
    invalid.native_recovery_group = Some(invalid.native_recoveries[0].previous_group);
    assert!(invalid.validate().is_err());
    invalid = model.config().clone();
    invalid.native_recoveries[0].previous_group = 2;
    assert!(invalid.validate().is_err());
    let mut filled = model.config().clone();
    filled.native_recoveries.clear();
    filled.native_recovery_group = None;
    filled
        .assign_target(
            item.target.clone(),
            filled
                .groups
                .iter()
                .find(|g| {
                    filled
                        .presentation
                        .get(&g.id)
                        .is_some_and(|p| p.desktop.is_some())
                })
                .unwrap()
                .id,
        )
        .unwrap();
    let mut filled = Workspace::new(filled, vec![root()]).unwrap();
    while filled.config().groups.len() < 128 {
        filled
            .create_group(
                "容量".into(),
                GroupKind::Classification,
                BoxLayout::default(),
            )
            .unwrap();
    }
    let mut config = filled.config().clone();
    for group in &config.groups {
        config.presentation.entry(group.id).or_default().desktop = Some(Default::default());
    }
    let mut filled = Workspace::new(config, vec![root()]).unwrap();
    missing(&mut filled);
    let before = serde_json::to_value(filled.config()).unwrap();
    assert!(filled.reconcile_native_references(&[monitor()]).is_err());
    assert_eq!(serde_json::to_value(filled.config()).unwrap(), before);
}

use super::*;

#[test]
fn legacy_empty_grid_is_populated_once_and_membership_refresh_prunes_old_cells() {
    let mut model = model();
    let id = model
        .release_to_desktop(&[item().target], &monitor(), (-1300, 600))
        .unwrap();
    let mut legacy = model.config().clone();
    legacy
        .presentation
        .get_mut(&id)
        .unwrap()
        .desktop
        .as_mut()
        .unwrap()
        .positions
        .clear();
    let unaffected = legacy.preferences.clone();
    let rules = serde_json::to_value(&legacy.rules).unwrap();
    let manual = legacy.manual.clone();
    let bytes = serde_json::to_vec(&legacy).unwrap();
    let legacy: Config = serde_json::from_slice(&bytes).unwrap();
    model.restore_organization(legacy).unwrap();
    assert!(model.layout_desktops(&[monitor()]).unwrap());
    assert_eq!(
        model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .len(),
        1
    );
    assert!(!model.layout_desktops(&[monitor()]).unwrap());
    assert_eq!(
        serde_json::to_value(&model.config().preferences).unwrap(),
        serde_json::to_value(unaffected).unwrap()
    );
    assert_eq!(serde_json::to_value(&model.config().rules).unwrap(), rules);
    assert_eq!(model.config().manual, manual);
    model.map_drop(&[item().target], 2).unwrap();
    assert!(model.layout_desktops(&[monitor()]).unwrap());
    assert!(
        model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .is_empty()
    );
}

#[test]
fn incomplete_sources_and_disconnected_monitors_preserve_saved_coordinates() {
    let mut model = model();
    let id = model
        .release_to_desktop(&[item().target], &monitor(), (-1300, 600))
        .unwrap();
    let positions = model.config().presentation[&id].desktop.clone();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Partial("unreadable entry".into()),
        items: vec![],
    }]);
    assert!(!model.layout_desktops(&[monitor()]).unwrap());
    assert_eq!(model.config().presentation[&id].desktop, positions);
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item()],
    }]);
    let before = serde_json::to_value(model.config()).unwrap();
    assert!(!model.layout_desktops(&[]).unwrap());
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
    let mut changed_monitor = monitor();
    changed_monitor.work.width = 600;
    assert!(model.layout_desktops(&[changed_monitor.clone()]).unwrap());
    let position = &model.config().presentation[&id]
        .desktop
        .as_ref()
        .unwrap()
        .positions[0];
    assert!(position.x < 400);
    assert_eq!(
        model
            .config()
            .groups
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .layout
            .rect,
        changed_monitor.work
    );
}

#[test]
fn monitor_validation_failure_rolls_back_all_desktop_reflows() {
    let mut model = model();
    let mut second = item();
    second.target = root().join("second.txt").into();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item(), second.clone()],
    }]);
    model
        .release_to_desktop(&[item().target], &monitor(), (-1300, 600))
        .unwrap();
    let mut right = monitor();
    right.name = "right".into();
    right.work.x = 0;
    model
        .release_to_desktop(&[second.target], &right, (500, 500))
        .unwrap();
    let before = serde_json::to_value(model.config()).unwrap();
    let mut left = monitor();
    left.work.width = 600;
    right.dpi = 0;
    assert!(model.layout_desktops(&[left, right]).is_err());
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
}

#[test]
fn saved_shell_coordinates_wait_for_the_first_shell_snapshot() {
    let mut model = model();
    let mut shell = item();
    shell.target = ItemTarget::Shell("::{test-item}".into());
    shell.kind = ItemKind::Shell;
    model.refresh_shell(vec![shell.clone()]);
    let id = model
        .release_to_desktop(&[shell.target.clone()], &monitor(), (-1300, 600))
        .unwrap();
    let config = model.config().clone();
    let positions = config.presentation[&id].desktop.clone();
    let mut restarted = Workspace::new(config, vec![root()]).unwrap();
    restarted.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item()],
    }]);
    assert!(!restarted.layout_desktops(&[monitor()]).unwrap());
    assert_eq!(restarted.config().presentation[&id].desktop, positions);
    restarted.refresh_shell(vec![shell]);
    assert!(!restarted.layout_desktops(&[monitor()]).unwrap());
    assert_eq!(restarted.config().presentation[&id].desktop, positions);
}

#[test]
fn migrated_grid_save_keeps_the_valid_legacy_config_in_backup() {
    use desktop_organizer::{
        application::ports::ConfigRepository, infrastructure::config::JsonConfig,
    };
    let mut original = model();
    let id = original
        .release_to_desktop(&[item().target], &monitor(), (-1300, 600))
        .unwrap();
    let mut legacy = original.config().clone();
    legacy
        .presentation
        .get_mut(&id)
        .unwrap()
        .desktop
        .as_mut()
        .unwrap()
        .positions
        .clear();
    legacy.preferences.double_click_desktop = false;
    let output = std::env::current_dir()
        .unwrap()
        .join("test/output/desktop-grid-migration")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    let path = output.join("workspace.json");
    let repository = JsonConfig::new(path.clone());
    repository.save(&legacy).unwrap();
    let mut migrated =
        Workspace::new(repository.load().unwrap().unwrap().config, vec![root()]).unwrap();
    migrated.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item()],
    }]);
    assert!(migrated.layout_desktops(&[monitor()]).unwrap());
    repository.save(migrated.config()).unwrap();
    let current = repository.load().unwrap().unwrap().config;
    assert_eq!(
        current.presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .len(),
        1
    );
    assert!(!current.preferences.double_click_desktop);
    let backup: Config =
        serde_json::from_slice(&std::fs::read(path.with_extension("json.bak")).unwrap()).unwrap();
    backup.validate().unwrap();
    assert_eq!(
        serde_json::to_value(backup).unwrap(),
        serde_json::to_value(legacy).unwrap()
    );
}

#[test]
fn desktop_readiness_requires_complete_observation_of_every_root() {
    let first = root();
    let second = first.join("public-desktop");
    let mut workspace =
        Workspace::new(Config::default(), vec![first.clone(), second.clone()]).unwrap();
    assert!(!workspace.desktop_sources_ready());
    let snapshot = |root: PathBuf, state| DirectorySnapshot {
        root,
        state,
        items: vec![],
    };
    workspace.refresh(vec![snapshot(first.clone(), DirectoryState::Ready)]);
    assert!(!workspace.desktop_sources_ready());
    for state in [
        DirectoryState::Partial("entry denied".into()),
        DirectoryState::Inaccessible("root denied".into()),
    ] {
        workspace.refresh(vec![
            snapshot(first.clone(), DirectoryState::Ready),
            snapshot(second.clone(), state),
        ]);
        assert!(!workspace.desktop_sources_ready());
    }
    workspace.refresh(vec![
        snapshot(first.clone(), DirectoryState::Ready),
        snapshot(second.clone(), DirectoryState::Missing),
    ]);
    assert!(workspace.desktop_sources_ready());
    workspace.refresh(vec![
        snapshot(first.clone(), DirectoryState::Partial("new failure".into())),
        snapshot(second.clone(), DirectoryState::Ready),
    ]);
    assert!(!workspace.desktop_sources_ready());
    workspace.refresh(vec![
        snapshot(first, DirectoryState::Ready),
        snapshot(second, DirectoryState::Ready),
    ]);
    assert!(workspace.desktop_sources_ready());
}

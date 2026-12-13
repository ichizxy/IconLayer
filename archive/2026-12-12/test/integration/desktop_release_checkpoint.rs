use super::*;
use desktop_organizer::{application::ports::ConfigRepository, infrastructure::config::JsonConfig};
use std::{fs, path::Path};

#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    desktop_organizer::platform::windows::atomic_file::publish(from, to)
}
#[cfg(not(windows))]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}
fn fixture() -> (PathBuf, Config, Config) {
    let dir = std::env::current_dir()
        .unwrap()
        .join("test/output/desktop-checkpoint")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    let mut model = model();
    let before = model.config().clone();
    model
        .release_to_desktop(&[item().target], &monitor(), (-1300, 600))
        .unwrap();
    (dir.join("workspace.json"), before, model.config().clone())
}
fn checkpoint(path: &Path) -> PathBuf {
    path.with_extension("json.before-self-draw.json")
}

#[test]
fn permanent_checkpoint_survives_normal_backup_rotation() {
    let (path, before, mut migrated) = fixture();
    let repository = JsonConfig::new(path.clone()).with_desktop_checkpoint(publish);
    repository.save(&before).unwrap();
    assert!(!checkpoint(&path).exists());
    repository.save(&migrated).unwrap();
    let initial = fs::read(checkpoint(&path)).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&initial).unwrap(),
        serde_json::to_value(before).unwrap()
    );
    for opacity in [30, 60, 90] {
        migrated.groups[0].layout.opacity = opacity;
        repository.save(&migrated).unwrap();
        assert_eq!(fs::read(checkpoint(&path)).unwrap(), initial);
    }
    assert_ne!(fs::read(path.with_extension("json.bak")).unwrap(), initial);
    JsonConfig::new(checkpoint(&path))
        .load()
        .unwrap()
        .unwrap()
        .config
        .validate()
        .unwrap();
}
#[test]
fn checkpoint_publish_failure_leaves_primary_and_backup_untouched() {
    fn fail(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "injected publish failure",
        ))
    }
    let (path, before, migrated) = fixture();
    let repository = JsonConfig::new(path.clone());
    repository.save(&before).unwrap();
    repository.save(&before).unwrap();
    let primary = fs::read(&path).unwrap();
    let backup = fs::read(path.with_extension("json.bak")).unwrap();
    let repository = repository.with_desktop_checkpoint(fail);
    assert!(repository.save(&migrated).is_err());
    assert_eq!(fs::read(&path).unwrap(), primary);
    assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), backup);
    assert!(!checkpoint(&path).exists());
    assert!(!fs::read_dir(path.parent().unwrap()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .contains("before-self-draw.pending")
    }));
}
#[test]
fn invalid_existing_checkpoint_is_preserved_and_blocks_migration_save() {
    let (path, before, migrated) = fixture();
    let repository = JsonConfig::new(path.clone()).with_desktop_checkpoint(publish);
    repository.save(&before).unwrap();
    fs::write(checkpoint(&path), b"invalid checkpoint sentinel").unwrap();
    let primary = fs::read(&path).unwrap();
    assert!(repository.save(&migrated).is_err());
    assert_eq!(fs::read(&path).unwrap(), primary);
    assert_eq!(
        fs::read(checkpoint(&path)).unwrap(),
        b"invalid checkpoint sentinel"
    );
}
#[test]
fn recovered_primary_uses_valid_backup_as_checkpoint_baseline() {
    let (path, before, migrated) = fixture();
    let repository = JsonConfig::new(path.clone()).with_desktop_checkpoint(publish);
    repository.save(&before).unwrap();
    repository.save(&before).unwrap();
    fs::write(&path, b"broken primary").unwrap();
    assert!(repository.load().unwrap().unwrap().recovered_backup);
    repository.save(&migrated).unwrap();
    let baseline = JsonConfig::new(checkpoint(&path))
        .load()
        .unwrap()
        .unwrap()
        .config;
    assert_eq!(
        serde_json::to_value(baseline).unwrap(),
        serde_json::to_value(before).unwrap()
    );
}
#[test]
fn missing_legacy_state_is_not_invented_but_new_workspace_can_save_initial_state() {
    let (path, _, migrated) = fixture();
    let repository = JsonConfig::new(path.clone()).with_desktop_checkpoint(publish);
    repository.save(&migrated).unwrap();
    let baseline = JsonConfig::new(checkpoint(&path))
        .load()
        .unwrap()
        .unwrap()
        .config;
    assert_eq!(
        serde_json::to_value(baseline).unwrap(),
        serde_json::to_value(&migrated).unwrap()
    );
    let (broken, before, _) = fixture();
    let repository = JsonConfig::new(broken.clone()).with_desktop_checkpoint(publish);
    repository.save(&before).unwrap();
    fs::write(&broken, b"cannot infer previous state").unwrap();
    assert!(repository.save(&migrated).is_err());
    assert_eq!(fs::read(broken).unwrap(), b"cannot infer previous state");
}

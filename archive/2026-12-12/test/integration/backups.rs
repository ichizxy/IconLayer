use desktop_organizer::{
    application::{ports::BackupRepository, workspace::Workspace},
    domain::{
        catalog::*,
        layout::{BoxLayout, Monitor, Rect},
        organizer::{Config, GroupKind},
    },
    infrastructure::backup::LocalBackups,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[path = "backups/worker.rs"]
mod worker;

struct Fixture {
    root: PathBuf,
    base: PathBuf,
}
static FIXTURE_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
impl Fixture {
    fn new() -> Self {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        fs::create_dir_all(&base).unwrap();
        let root = base.join(format!(
            "backup-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            FIXTURE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self { root, base }
    }
    fn repository(&self) -> LocalBackups {
        LocalBackups::new(self.root.join("backups"), publish)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let (Ok(root), Ok(base)) = (self.root.canonicalize(), self.base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("backup-test-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    desktop_organizer::platform::windows::backup_files::publish(from, to)
}
#[cfg(not(windows))]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}
fn item(root: &Path, name: &str, kind: ItemKind) -> Item {
    Item {
        target: root.join(name).into(),
        name: name.into(),
        kind,
        availability: Availability::Available,
        metadata: Default::default(),
    }
}
fn snapshot(root: &Path, state: DirectoryState, items: Vec<Item>) -> DirectorySnapshot {
    DirectorySnapshot {
        root: root.into(),
        state,
        items,
    }
}

#[test]
fn backup_roundtrip_is_independent_and_remembers_automatic_items_without_directory_leaks() {
    let fixture = Fixture::new();
    let desktop = fixture.root.join("desktop");
    let directory = fixture.root.join("directory");
    let mut model = Workspace::new(Config::default(), vec![desktop.clone()]).unwrap();
    let id = model
        .create_group(
            "目录".into(),
            GroupKind::Directory {
                root: directory.clone(),
            },
            BoxLayout::default(),
        )
        .unwrap();
    model.refresh(vec![
        snapshot(
            &desktop,
            DirectoryState::Ready,
            vec![item(&desktop, "link.lnk", ItemKind::Shortcut)],
        ),
        snapshot(
            &directory,
            DirectoryState::Ready,
            vec![item(&directory, "private.txt", ItemKind::File)],
        ),
    ]);
    let config = model.backup_snapshot().unwrap();
    assert_eq!(config.remembered.len(), 1);
    assert_eq!(config.references.len(), 1);
    assert!(model.config().references.is_empty());
    assert_eq!(
        model
            .project()
            .into_iter()
            .find(|g| g.group.id == id)
            .unwrap()
            .items
            .len(),
        1
    );
    let repository = fixture.repository();
    let path = repository.create(&config).unwrap();
    let bytes = fs::read(&path).unwrap();
    let other = repository.create(&config).unwrap();
    assert_ne!(path, other);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        serde_json::to_value(repository.read(&path).unwrap()).unwrap(),
        serde_json::to_value(config).unwrap()
    );
    assert!(
        fs::read_dir(path.parent().unwrap()).unwrap().all(|e| e
            .unwrap()
            .path()
            .extension()
            .unwrap()
            == "json")
    );
}

#[test]
fn corrupted_unknown_oversized_and_invalid_backups_do_not_change_a_valid_snapshot() {
    let fixture = Fixture::new();
    let repository = fixture.repository();
    let good = repository.create(&Config::default()).unwrap();
    let original = fs::read(&good).unwrap();
    let bad = fixture.root.join("bad.json");
    fs::write(&bad, b"{truncated").unwrap();
    assert!(repository.read(&bad).is_err());
    let mut value: serde_json::Value = serde_json::from_slice(&original).unwrap();
    value["version"] = 99.into();
    fs::write(&bad, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(repository.read(&bad).is_err());
    value["version"] = 1.into();
    value["config"]["groups"][0]["name"] = "".into();
    fs::write(&bad, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(repository.read(&bad).is_err());
    fs::File::create(&bad)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    assert!(repository.read(&bad).is_err());
    let mut config = Config::default();
    config.references.insert(PathBuf::from("relative"));
    assert!(repository.create(&config).is_err());
    assert_eq!(fs::read(&good).unwrap(), original);
    repository.read(&good).unwrap();
}

#[test]
fn publishing_never_replaces_an_existing_backup_and_keeps_complete_pending_data() {
    let fixture = Fixture::new();
    let pending = fixture.root.join("x.pending");
    let target = fixture.root.join("x.json");
    fs::write(&pending, b"new-complete-backup").unwrap();
    fs::write(&target, b"original-backup").unwrap();
    assert!(publish(&pending, &target).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"original-backup");
    assert_eq!(fs::read(&pending).unwrap(), b"new-complete-backup");
    fs::remove_file(&target).unwrap();
    publish(&pending, &target).unwrap();
    assert!(!pending.exists());
    assert_eq!(fs::read(target).unwrap(), b"new-complete-backup");
}

#[test]
fn restored_missing_files_and_system_items_wait_for_validation_and_keep_their_identity() {
    let fixture = Fixture::new();
    let root = fixture.root.join("desktop");
    let mut model = Workspace::new(Config::default(), vec![root.clone()]).unwrap();
    model.refresh(vec![snapshot(
        &root,
        DirectoryState::Ready,
        vec![
            item(&root, "Tool.lnk", ItemKind::Shortcut),
            item(&root, "folder", ItemKind::Folder),
        ],
    )]);
    let shell = Item {
        target: ItemTarget::Shell("::{backup-test}".into()),
        name: "系统项目".into(),
        kind: ItemKind::Shell,
        availability: Availability::Available,
        metadata: Default::default(),
    };
    model.refresh_shell(vec![shell.clone()]);
    let backup = model.backup_snapshot().unwrap();
    let mut restored = Workspace::new(Config::default(), vec![root.clone()]).unwrap();
    restored.restore_backup(backup, &[]).unwrap();
    assert_eq!(restored.clean_missing_references().unwrap(), 0);
    assert!(
        restored
            .project()
            .iter()
            .flat_map(|g| &g.items)
            .all(|i| matches!(i.availability, Availability::Inaccessible(_)))
    );
    restored.refresh(vec![snapshot(&root, DirectoryState::Ready, vec![])]);
    assert_eq!(restored.missing_references().len(), 2);
    let items: Vec<_> = restored
        .project()
        .into_iter()
        .flat_map(|g| g.items)
        .collect();
    assert!(items.iter().any(|i| i.name == "Tool.lnk"
        && i.kind == ItemKind::Shortcut
        && i.availability == Availability::Missing));
    assert!(items.iter().any(|i| i.name == "folder"
        && i.kind == ItemKind::Folder
        && i.availability == Availability::Missing));
    restored.refresh_shell(vec![]);
    assert_eq!(restored.missing_references().len(), 3);
    assert_eq!(restored.clean_missing_references().unwrap(), 3);
    assert!(restored.config().remembered.is_empty());
    assert!(restored.config().references.is_empty());
    assert!(
        restored
            .project()
            .iter()
            .flat_map(|g| &g.items)
            .next()
            .is_none()
    );
}

#[test]
fn cleanup_skips_inaccessible_partial_and_available_items_and_can_be_undone() {
    use desktop_organizer::{
        application::{
            history::{UndoHistory, UndoStep},
            workspace::DisplayEdit,
        },
        domain::presentation::SortKey,
    };
    let fixture = Fixture::new();
    let ready = fixture.root.join("ready");
    let denied = fixture.root.join("denied");
    let partial = fixture.root.join("partial");
    let mut config = Config::default();
    for root in [&ready, &denied, &partial] {
        config.assign(root.join("missing.lnk"), 7).unwrap();
    }
    let available = item(&ready, "available.txt", ItemKind::File);
    config
        .assign(available.target.file_path().unwrap().into(), 2)
        .unwrap();
    let mut model = Workspace::new(config, vec![]).unwrap();
    model.refresh(vec![
        snapshot(&ready, DirectoryState::Ready, vec![available.clone()]),
        snapshot(
            &denied,
            DirectoryState::Inaccessible("offline".into()),
            vec![],
        ),
        snapshot(
            &partial,
            DirectoryState::Partial("interrupted".into()),
            vec![],
        ),
    ]);
    let missing: ItemTarget = ready.join("missing.lnk").into();
    model
        .edit_display(7, DisplayEdit::Hide(vec![missing.clone()]))
        .unwrap();
    model
        .edit_display(7, DisplayEdit::Sort(SortKey::Manual))
        .unwrap();
    let before = model.config().clone();
    assert_eq!(model.clean_missing_references().unwrap(), 1);
    assert!(
        !model
            .config()
            .references
            .contains(missing.file_path().unwrap())
    );
    assert!(
        model
            .config()
            .references
            .contains(available.target.file_path().unwrap())
    );
    assert!(
        model
            .config()
            .references
            .contains(&denied.join("missing.lnk"))
    );
    assert!(
        model
            .config()
            .references
            .contains(&partial.join("missing.lnk"))
    );
    assert!(model.config().presentation[&7].hidden.is_empty());
    let mut history = UndoHistory::default();
    history
        .record_organization(before, Default::default(), model.config())
        .unwrap();
    let UndoStep::Organization { config, .. } = history.latest().unwrap().unwrap() else {
        panic!()
    };
    model.restore_organization(*config).unwrap();
    assert!(model.config().presentation[&7].hidden.contains(&missing));
}

#[test]
fn restore_validates_atomically_clamps_layout_and_keeps_directory_contents_live() {
    let fixture = Fixture::new();
    let root = fixture.root.join("directory");
    let mut model = Workspace::new(Config::default(), vec![]).unwrap();
    let id = model
        .create_group(
            "目录".into(),
            GroupKind::Directory { root: root.clone() },
            BoxLayout::default(),
        )
        .unwrap();
    model.refresh(vec![snapshot(
        &root,
        DirectoryState::Ready,
        vec![item(&root, "new.txt", ItemKind::File)],
    )]);
    let before = serde_json::to_value(model.config()).unwrap();
    let mut invalid = model.config().clone();
    invalid.groups[0].name.clear();
    assert!(model.restore_backup(invalid, &[]).is_err());
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
    let mut config = model.backup_snapshot().unwrap();
    config.groups[0].layout.rect.x = 100000;
    let work = Rect {
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
    };
    let monitor = Monitor {
        name: "current".into(),
        bounds: work,
        work,
        dpi: 96,
        primary: true,
    };
    model.restore_backup(config, &[monitor]).unwrap();
    assert!(model.config().groups[0].layout.rect.x < 1280);
    assert_eq!(
        model
            .project()
            .into_iter()
            .find(|g| g.group.id == id)
            .unwrap()
            .items[0]
            .name,
        "new.txt"
    );
}

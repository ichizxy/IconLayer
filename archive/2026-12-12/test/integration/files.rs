use desktop_organizer::{
    application::{
        box_session::BoxSession,
        ports::{ConfigRepository, FileCatalog},
    },
    domain::{catalog::*, layout::BoxLayout, organizer::*},
    infrastructure::{catalog::FsCatalog, config::JsonConfig, watch::CatalogFeed},
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        fs::create_dir_all(&base).unwrap();
        let unique = format!(
            "contract-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let root = base.join(unique);
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn file(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, b"fixture contents").unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .canonicalize()
            .unwrap();
        let target = self.0.canonicalize().unwrap();
        assert!(target.starts_with(&base) && target != base);
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn old_config_defaults_hotkey_and_new_preference_survives_save() {
    let fixture = Fixture::new();
    let path = fixture.0.join("workspace.json");
    let mut legacy = serde_json::to_value(Config::default()).unwrap();
    legacy.as_object_mut().unwrap().remove("preferences");
    legacy.as_object_mut().unwrap().remove("shell_manual");
    legacy["schema"] = 1.into();
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let repository = JsonConfig::new(path);
    let loaded = repository.load().unwrap().unwrap();
    assert!(loaded.config.preferences.hotkey_enabled);
    assert_eq!(loaded.config.preferences.animation_fps.fps(), 60);
    assert!(loaded.config.shell_manual.is_empty());
    assert_eq!(loaded.config.schema, CURRENT_SCHEMA);
    let mut workspace = desktop_organizer::application::workspace::Workspace::new(
        loaded.config,
        vec![fixture.0.clone()],
    )
    .unwrap();
    workspace.set_hotkey_enabled(false);
    workspace.set_animation_fps(desktop_organizer::domain::preferences::FrameRate::Fps120);
    repository.save(workspace.config()).unwrap();
    let restored = repository.load().unwrap().unwrap();
    assert!(!restored.config.preferences.hotkey_enabled);
    assert_eq!(restored.config.preferences.animation_fps.fps(), 120);
    assert_eq!(
        serde_json::to_value(restored.config).unwrap(),
        serde_json::to_value(workspace.config()).unwrap()
    );
}

#[test]
fn frame_rates_are_typed_and_older_preferences_keep_default_rate() {
    use desktop_organizer::domain::preferences::FrameRate;
    for rate in FrameRate::ALL {
        let encoded = serde_json::to_value(rate).unwrap();
        assert_eq!(encoded, rate.fps());
        assert_eq!(serde_json::from_value::<FrameRate>(encoded).unwrap(), rate);
    }
    for invalid in [0, 59, 61, 144, 65535] {
        assert!(serde_json::from_value::<FrameRate>(invalid.into()).is_err());
    }
    let preferences: Preferences = serde_json::from_str(r#"{"hotkey_enabled":false}"#).unwrap();
    assert!(!preferences.hotkey_enabled);
    assert_eq!(preferences.animation_fps, FrameRate::Fps60);
}

#[test]
fn classification_and_group_removal_never_change_files() {
    let fixture = Fixture::new();
    let document = fixture.file("计划.PDF");
    let unknown = fixture.file("unmatched.odd");
    let mut config = Config::default();
    let snapshot = FsCatalog.scan(&fixture.0);
    let item = snapshot
        .items
        .iter()
        .find(|item| item.target.file_path() == Some(document.as_path()))
        .unwrap();
    assert_eq!(config.classify(item), 2);
    config.rules.insert(
        0,
        Rule {
            priority: 200,
            target: 3,
            matcher: Matcher::NameContains("计划".into()),
        },
    );
    assert_eq!(config.classify(item), 3);
    config.assign(document.clone(), 4).unwrap();
    assert_eq!(config.classify(item), 4);
    config.remove_group(4);
    assert_eq!(config.classify(item), 3);
    config.remove_reference(&document);
    config.remove_group(config.fallback);
    config.validate().unwrap();
    let unmatched = snapshot
        .items
        .iter()
        .find(|item| item.target.file_path() == Some(unknown.as_path()))
        .unwrap();
    assert_eq!(config.classify(unmatched), config.fallback);
    assert_eq!(fs::read(&document).unwrap(), b"fixture contents");
    assert_eq!(fs::read(&unknown).unwrap(), b"fixture contents");
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
}

#[test]
fn directory_rejects_reference_and_keeps_original_structure() {
    let fixture = Fixture::new();
    let external = fixture.file("external.txt");
    let directory = fixture.0.join("mapped");
    fs::create_dir(&directory).unwrap();
    fs::create_dir(directory.join("nested")).unwrap();
    fs::write(directory.join("nested/inner.txt"), "inside").unwrap();
    let mut config = Config::default();
    config.groups.push(Group {
        id: 20,
        name: "Mapped".into(),
        kind: GroupKind::Directory {
            root: directory.clone(),
        },
        layout: BoxLayout::default(),
    });
    assert!(config.assign(external.clone(), 20).is_err());
    assert!(config.references.is_empty());
    let snapshot = FsCatalog.scan(&directory);
    assert_eq!(snapshot.state, DirectoryState::Ready);
    assert_eq!(snapshot.items.len(), 1);
    assert_eq!(snapshot.items[0].kind, ItemKind::Folder);
    config.remove_group(20);
    assert!(external.is_file());
    assert!(directory.join("nested/inner.txt").is_file());
}

#[test]
fn empty_missing_and_unreadable_directory_are_distinct() {
    let fixture = Fixture::new();
    assert_eq!(FsCatalog.scan(&fixture.0).state, DirectoryState::Ready);
    assert_eq!(
        FsCatalog.scan(&fixture.0.join("absent")).state,
        DirectoryState::Missing
    );
    let file = fixture.file("not-directory");
    assert!(matches!(
        FsCatalog.scan(&file).state,
        DirectoryState::Inaccessible(_)
    ));
}

#[test]
fn config_replaces_atomically_and_recovers_valid_backup() {
    let fixture = Fixture::new();
    let path = fixture.0.join("config.json");
    let repository = JsonConfig::new(path.clone());
    assert!(repository.load().unwrap().is_none());
    let mut config = Config::default();
    repository.save(&config).unwrap();
    config.groups[0].name = "重命名".into();
    repository.save(&config).unwrap();
    assert_eq!(
        repository.load().unwrap().unwrap().config.groups[0].name,
        "重命名"
    );
    fs::write(&path, "{partial").unwrap();
    fs::write(fixture.0.join("config.json.pending"), "interrupted write").unwrap();
    let loaded = repository.load().unwrap().unwrap();
    assert!(loaded.recovered_backup);
    assert_eq!(loaded.config.groups[0].name, "其他");
    repository.save(&loaded.config).unwrap();
    assert!(!repository.load().unwrap().unwrap().recovered_backup);
    fs::write(&path, "broken").unwrap();
    assert!(repository.load().unwrap().unwrap().recovered_backup);
}

#[test]
fn invalid_config_is_not_written_over_last_good_state() {
    let fixture = Fixture::new();
    let path = fixture.0.join("config.json");
    let repository = JsonConfig::new(path.clone());
    let mut config = Config::default();
    repository.save(&config).unwrap();
    let before = fs::read(&path).unwrap();
    config.rules[0].target = 9999;
    assert!(repository.save(&config).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(repository.load().unwrap().is_some());
}

#[test]
fn preview_preserves_selection_by_path_across_rescans() {
    let fixture = Fixture::new();
    let selected = fixture.file("b.txt");
    let mut session = BoxSession::preview("Test".into());
    session.apply_snapshots(vec![FsCatalog.scan(&fixture.0)], &Config::default(), true);
    session.select(0, false);
    fixture.file("a.txt");
    session.apply_snapshots(vec![FsCatalog.scan(&fixture.0)], &Config::default(), true);
    assert_eq!(session.selected, vec![1]);
    assert_eq!(session.selection_anchor, Some(1));
    assert_eq!(
        session.items[session.selected[0]]
            .target
            .file_path()
            .unwrap(),
        selected
    );
    // Removes only a file created by this test, never a real desktop file.
    fs::remove_file(selected).unwrap();
    session.apply_snapshots(vec![FsCatalog.scan(&fixture.0)], &Config::default(), false);
    assert!(session.selected.is_empty());
    assert_eq!(session.selection_anchor, None);
}

#[test]
fn native_watcher_updates_created_and_renamed_fixture_files() {
    let fixture = Fixture::new();
    let (send, receive) = mpsc::channel();
    let feed = CatalogFeed::start(vec![fixture.0.clone()], move || {
        let _ = send.send(());
    })
    .unwrap();
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(feed.take_latest().unwrap().watch_errors.is_empty());
    let first = fixture.file("created.txt");
    wait_for(&feed, &receive, "created.txt");
    fs::rename(first, fixture.0.join("renamed.txt")).unwrap();
    wait_for(&feed, &receive, "renamed.txt");
    drop(feed);
}

#[test]
fn newer_schema_is_not_silently_downgraded_to_backup() {
    let fixture = Fixture::new();
    let path = fixture.0.join("config.json");
    let repository = JsonConfig::new(path.clone());
    repository.save(&Config::default()).unwrap();
    repository.save(&Config::default()).unwrap();
    let future = b"{\"schema\":999,\"new-data\":\"keep\"}";
    fs::write(&path, future).unwrap();
    assert!(repository.load().is_err());
    assert!(repository.save(&Config::default()).is_err());
    assert_eq!(fs::read(&path).unwrap(), future);
}

#[test]
fn missing_mapped_directory_is_rewatched_after_recreation() {
    let fixture = Fixture::new();
    let root = fixture.0.join("mapped");
    fs::create_dir(&root).unwrap();
    let (send, receive) = mpsc::channel();
    let feed = CatalogFeed::start(vec![root.clone()], move || {
        let _ = send.send(());
    })
    .unwrap();
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    feed.take_latest();
    fs::rename(&root, fixture.0.join("moved-by-test")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        if feed
            .take_latest()
            .is_some_and(|u| u.snapshots[0].state == DirectoryState::Missing)
        {
            break;
        }
        assert!(Instant::now() < deadline, "directory removal not observed");
    }
    fs::create_dir(&root).unwrap();
    fs::write(root.join("recreated.txt"), "fixture").unwrap();
    wait_for(&feed, &receive, "recreated.txt");
    fs::write(root.join("subsequent.txt"), "fixture").unwrap();
    wait_for(&feed, &receive, "subsequent.txt");
}

#[test]
fn background_saver_flushes_last_layout_before_exit() {
    use desktop_organizer::infrastructure::save_worker::ConfigSaver;
    let fixture = Fixture::new();
    let path = fixture.0.join("config.json");
    let saver = ConfigSaver::start(JsonConfig::new(path.clone()), || {}).unwrap();
    for index in 0..100 {
        let mut config = Config::default();
        config.groups[0].name = format!("Layout {index}");
        saver.submit(config);
    }
    saver.finish().unwrap();
    assert_eq!(
        JsonConfig::new(path).load().unwrap().unwrap().config.groups[0].name,
        "Layout 99"
    );
}

fn wait_for(feed: &CatalogFeed, receive: &mpsc::Receiver<()>, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Some(update) = feed.take_latest() {
            if update
                .snapshots
                .iter()
                .any(|s| s.items.iter().any(|i| i.name == name))
            {
                return;
            }
        }
        let _ = receive.recv_timeout(Duration::from_millis(300));
    }
    panic!("native watcher did not report {name}");
}

#[test]
fn changing_watched_roots_switches_snapshots_and_observes_new_root() {
    let fixture = Fixture::new();
    let first = fixture.0.join("first");
    let second = fixture.0.join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let (send, receive) = mpsc::channel();
    let feed = CatalogFeed::start(vec![first.clone()], move || {
        let _ = send.send(());
    })
    .unwrap();
    receive.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(feed.take_latest().unwrap().snapshots[0].root, first);
    feed.set_roots(vec![second.clone()]);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        receive.recv_timeout(Duration::from_secs(5)).unwrap();
        if feed.take_latest().is_some_and(|u| {
            u.snapshots.len() == 1 && u.snapshots[0].root == second && u.watch_errors.is_empty()
        }) {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    fs::write(second.join("new-root.txt"), b"fixture").unwrap();
    wait_for(&feed, &receive, "new-root.txt");
    drop(feed);
}

#[test]
fn workspace_reloads_names_manual_assignments_directory_mapping_and_layout() {
    use desktop_organizer::application::workspace::Workspace;
    let fixture = Fixture::new();
    let desktop = fixture.0.join("desktop");
    let directory = fixture.0.join("mapped");
    fs::create_dir(&desktop).unwrap();
    fs::create_dir(&directory).unwrap();
    let path = desktop.join("report.txt");
    fs::write(&path, b"keep me").unwrap();
    fs::write(directory.join("inside.txt"), b"inside").unwrap();
    let repository = JsonConfig::new(fixture.0.join("workspace.json"));
    let mut workspace = Workspace::new(Config::default(), vec![desktop.clone()]).unwrap();
    let layout = BoxLayout {
        collapsed: true,
        pass_blank: true,
        opacity: 0,
        ..BoxLayout::default()
    };
    let group = workspace
        .create_group("手动项目".into(), GroupKind::Classification, layout)
        .unwrap();
    workspace
        .assign(std::slice::from_ref(&path), group)
        .unwrap();
    workspace
        .create_group(
            "映射目录".into(),
            GroupKind::Directory {
                root: directory.clone(),
            },
            BoxLayout::default(),
        )
        .unwrap();
    workspace.rename_group(group, "工作".into()).unwrap();
    // Editor changes survive persistence and affect automatic items, while the
    // explicitly assigned report still belongs to its manual group.
    workspace
        .replace_rules(vec![Rule {
            priority: 27,
            target: 3,
            matcher: Matcher::NameContains("report".into()),
        }])
        .unwrap();
    repository.save(workspace.config()).unwrap();
    let mut restarted =
        Workspace::new(repository.load().unwrap().unwrap().config, vec![desktop]).unwrap();
    restarted.refresh(
        restarted
            .scan_roots()
            .iter()
            .map(|root| FsCatalog.scan(root))
            .collect(),
    );
    let groups = restarted.project();
    assert_eq!(restarted.config().rules[0].priority, 27);
    let automatic = Item {
        target: fixture.0.join("report-new.txt").into(),
        name: "report-new.txt".into(),
        kind: ItemKind::File,
        availability: Availability::Available,
        metadata: Default::default(),
    };
    assert_eq!(restarted.config().classify(&automatic), 3);
    let manual = groups.iter().find(|g| g.group.id == group).unwrap();
    assert_eq!(manual.group.name, "工作");
    assert_eq!(manual.items[0].target.file_path().unwrap(), path);
    assert!(manual.group.layout.collapsed && manual.group.layout.pass_blank);
    assert_eq!(manual.group.layout.opacity, 0);
    let mapped = groups.iter().find(|g| g.group.name == "映射目录").unwrap();
    assert_eq!(
        mapped.items[0].target.file_path().unwrap(),
        directory.join("inside.txt")
    );
    assert_eq!(fs::read(path).unwrap(), b"keep me");
}

#[test]
fn background_saver_requires_current_success_before_enable() {
    use desktop_organizer::infrastructure::save_worker::ConfigSaver;
    let fixture = Fixture::new();
    let path = fixture.0.join("enable-config.json");
    let (notify, receive) = mpsc::channel();
    let saver = ConfigSaver::start(JsonConfig::new(path.clone()), move || {
        notify.send(()).unwrap();
    })
    .unwrap();
    let original = Config::default();
    assert!(!saver.is_saved(&original));
    saver.submit(original.clone());
    receive.recv_timeout(Duration::from_secs(6)).unwrap();
    assert!(saver.take_outcome().unwrap().is_ok());
    assert!(saver.is_saved(&original));
    let mut changed = original.clone();
    changed.groups[0].name = "尚未保存的新配置".into();
    assert!(!saver.is_saved(&changed));
    // A future-version primary makes the real repository reject this write.
    fs::write(&path, br#"{"schema":999999}"#).unwrap();
    saver.submit(changed.clone());
    assert!(!saver.is_saved(&original));
    receive.recv_timeout(Duration::from_secs(6)).unwrap();
    assert!(saver.take_outcome().unwrap().is_err());
    assert!(!saver.is_saved(&changed));
    assert!(!saver.is_saved(&original));
    fs::remove_file(&path).unwrap();
    saver.submit(changed.clone());
    receive.recv_timeout(Duration::from_secs(6)).unwrap();
    assert!(saver.take_outcome().unwrap().is_ok());
    assert!(saver.is_saved(&changed));
    assert!(!saver.is_saved(&original));
    saver.finish().unwrap();
}

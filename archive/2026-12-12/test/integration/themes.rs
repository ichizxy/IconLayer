use desktop_organizer::{
    application::{
        AppResult,
        background_job::BackgroundJob,
        ports::ThemeRepository,
        themes::{ThemeCompletion, ThemeExchange, ThemeRequest},
    },
    domain::appearance::{Appearance, Rgb},
    infrastructure::themes::{LocalThemes, THEME_LIMIT},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
static SERIAL: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    base: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        fs::create_dir_all(&base).unwrap();
        let root = base.join(format!(
            "theme-test-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self { root, base }
    }
    fn repository(&self) -> LocalThemes {
        LocalThemes::new(publish)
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
                    .starts_with("theme-test-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    desktop_organizer::platform::windows::atomic_file::publish(from, to)
}
#[cfg(not(windows))]
fn publish(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::hard_link(from, to)?;
    fs::remove_file(from)
}
fn style() -> Appearance {
    let mut style = Appearance::light();
    style.body.color = Rgb::new(10, 20, 30);
    style.body.opacity = 1;
    style.title_visible = false;
    style
}
#[test]
fn portable_theme_roundtrip_contains_only_appearance_and_creates_unique_files() {
    let fixture = Fixture::new();
    let repository = fixture.repository();
    let expected = style();
    let first = repository.export(&fixture.root, &expected).unwrap();
    let second = repository.export(&fixture.root, &expected).unwrap();
    assert_ne!(first, second);
    assert_eq!(first.extension().unwrap(), "deskbox-theme");
    assert_eq!(repository.import(&first).unwrap(), expected);
    assert_eq!(repository.import(&second).unwrap(), expected);
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(first).unwrap()).unwrap();
    assert_eq!(raw.as_object().unwrap().len(), 3);
    assert_eq!(raw["format"], "desktop-organizer-theme");
    assert_eq!(raw["version"], 1);
    assert!(
        raw.get("groups").is_none()
            && raw.get("paths").is_none()
            && raw.get("preferences").is_none()
    );
    assert_eq!(raw["appearance"]["body"]["opacity"], 1);
}
#[test]
fn future_wrong_unknown_nested_and_malformed_theme_fields_are_rejected() {
    let fixture = Fixture::new();
    let repository = fixture.repository();
    let valid = repository.export(&fixture.root, &style()).unwrap();
    let original: serde_json::Value = serde_json::from_slice(&fs::read(valid).unwrap()).unwrap();
    let invalid = fixture.root.join("invalid.deskbox-theme");
    for (pointer, value) in [
        ("/version", serde_json::json!(2)),
        ("/format", serde_json::json!("desktop-organizer-backup")),
        ("/paths", serde_json::json!(["C:/unrelated"])),
        ("/appearance/image", serde_json::json!("file:///image.png")),
        ("/appearance/body/extra", serde_json::json!(true)),
        ("/appearance/body/color", serde_json::json!("#oops")),
        ("/appearance/title/opacity", serde_json::json!(300)),
        ("/appearance/corner_radius", serde_json::json!(49)),
    ] {
        let mut raw = original.clone();
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let container = if parent.is_empty() {
            &mut raw
        } else {
            raw.pointer_mut(parent).unwrap()
        };
        container.as_object_mut().unwrap().insert(key.into(), value);
        fs::write(&invalid, serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(repository.import(&invalid).is_err(), "{pointer}");
    }
}
#[test]
fn oversized_relative_and_invalid_export_inputs_fail_before_creating_files() {
    let fixture = Fixture::new();
    let repository = fixture.repository();
    let path = fixture.root.join("large.deskbox-theme");
    fs::write(&path, vec![b' '; THEME_LIMIT as usize + 1]).unwrap();
    assert!(repository.import(&path).is_err());
    assert!(
        repository
            .import(Path::new("relative.deskbox-theme"))
            .is_err()
    );
    let before = fs::read_dir(&fixture.root).unwrap().count();
    let invalid = Appearance {
        corner_radius: 49,
        ..Default::default()
    };
    assert!(repository.export(&fixture.root, &invalid).is_err());
    assert!(repository.export(Path::new("relative"), &style()).is_err());
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), before);
}
#[test]
fn failed_publish_preserves_existing_theme_and_leaves_only_its_own_pending_file() {
    fn fail(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "injected publish failure",
        ))
    }
    let fixture = Fixture::new();
    let original = fixture
        .repository()
        .export(&fixture.root, &style())
        .unwrap();
    let before = fs::read(&original).unwrap();
    assert!(
        LocalThemes::new(fail)
            .export(&fixture.root, &Appearance::default())
            .is_err()
    );
    assert_eq!(fs::read(&original).unwrap(), before);
    let pending = fs::read_dir(&fixture.root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|v| v == "theme-pending"))
        .count();
    assert_eq!(pending, 1);
    assert_eq!(fixture.repository().import(&original).unwrap(), style());
}
#[test]
fn atomic_publisher_never_replaces_a_theme_or_other_existing_file() {
    let fixture = Fixture::new();
    let pending = fixture.root.join("owned.theme-pending");
    let existing = fixture.root.join("existing.deskbox-theme");
    fs::write(&pending, b"new").unwrap();
    fs::write(&existing, b"keep").unwrap();
    assert!(publish(&pending, &existing).is_err());
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    assert_eq!(fs::read(pending).unwrap(), b"new");
}
#[test]
fn exchange_exports_and_imports_the_exact_draft_without_any_workspace_restore() {
    let fixture = Fixture::new();
    let exchange = ThemeExchange::new(fixture.repository());
    let (notify, ready) = mpsc::channel();
    let job = exchange
        .start(
            ThemeRequest::Export {
                directory: fixture.root.clone(),
                appearance: style(),
            },
            move || {
                let _ = notify.send(());
            },
        )
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    let Some(Ok(ThemeCompletion::Exported(path))) = job.take_result() else {
        panic!("export did not finish")
    };
    assert!(job.take_result().is_none());
    let (notify, ready) = mpsc::channel();
    let job = exchange
        .start(ThemeRequest::Import(path), move || {
            let _ = notify.send(());
        })
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    let Some(Ok(ThemeCompletion::Imported(appearance))) = job.take_result() else {
        panic!("import did not finish")
    };
    assert_eq!(appearance, style());
}
#[test]
fn exchange_validates_both_directions_even_if_a_repository_returns_invalid_data() {
    struct Invalid(Arc<AtomicUsize>);
    impl ThemeRepository for Invalid {
        fn import(&self, _: &Path) -> AppResult<Appearance> {
            Ok(Appearance {
                corner_radius: 49,
                ..Default::default()
            })
        }
        fn export(&self, _: &Path, _: &Appearance) -> AppResult<PathBuf> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(PathBuf::from("must-not-run"))
        }
    }
    let writes = Arc::new(AtomicUsize::new(0));
    let exchange = ThemeExchange::new(Invalid(writes.clone()));
    let (notify, ready) = mpsc::channel();
    let job = exchange
        .start(ThemeRequest::Import(PathBuf::new()), move || {
            let _ = notify.send(());
        })
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(job.take_result().unwrap().is_err());
    assert!(
        exchange
            .start(
                ThemeRequest::Export {
                    directory: PathBuf::new(),
                    appearance: Appearance {
                        corner_radius: 49,
                        ..Default::default()
                    }
                },
                || {}
            )
            .is_err()
    );
    assert_eq!(writes.load(Ordering::SeqCst), 0);
}
#[test]
fn background_error_result_is_delivered_once_and_does_not_require_ui_polling() {
    let (notify, ready) = mpsc::channel();
    let job = BackgroundJob::<u8>::start(
        "theme-test-error",
        || Err("injected read error".into()),
        move || {
            let _ = notify.send(());
        },
    )
    .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(job.take_result(), Some(Err("injected read error".into())));
    assert_eq!(job.take_result(), None);
}
#[test]
fn closing_a_blocked_background_job_does_not_wait_or_notify_a_closed_ui() {
    struct Finish(mpsc::Sender<()>);
    impl Drop for Finish {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (entered, seen) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (finished, gone) = mpsc::channel();
    let finish = Finish(finished);
    let callbacks = Arc::new(AtomicUsize::new(0));
    let count = callbacks.clone();
    let job = BackgroundJob::start(
        "theme-test-blocked",
        move || {
            entered.send(()).unwrap();
            wait.recv().unwrap();
            Ok(7u8)
        },
        move || {
            count.fetch_add(1, Ordering::SeqCst);
            drop(finish);
        },
    )
    .unwrap();
    seen.recv_timeout(Duration::from_secs(3)).unwrap();
    // Drop must finish while the external call is still blocked, proven without
    // timing a scheduler-dependent millisecond threshold.
    let (closed, closed_seen) = mpsc::channel();
    std::thread::spawn(move || {
        drop(job);
        closed.send(()).unwrap();
    });
    closed_seen.recv_timeout(Duration::from_secs(3)).unwrap();
    release.send(()).unwrap();
    gone.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(callbacks.load(Ordering::SeqCst), 0);
}

#[test]
fn closing_and_reopening_theme_dialogs_cannot_accumulate_blocked_storage_threads() {
    struct Blocked {
        entered: mpsc::Sender<()>,
        release: std::sync::Mutex<mpsc::Receiver<()>>,
    }
    impl ThemeRepository for Blocked {
        fn import(&self, _: &Path) -> AppResult<Appearance> {
            self.entered.send(())?;
            self.release.lock().unwrap().recv()?;
            Ok(Appearance::default())
        }
        fn export(&self, _: &Path, _: &Appearance) -> AppResult<PathBuf> {
            Ok(PathBuf::from("owned-theme"))
        }
    }
    let (entered, seen) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let exchange = ThemeExchange::new(Blocked {
        entered,
        release: std::sync::Mutex::new(wait),
    });
    let reopened = exchange.clone();
    let job = exchange
        .start(ThemeRequest::Import(PathBuf::new()), || {})
        .unwrap();
    seen.recv_timeout(Duration::from_secs(3)).unwrap();
    drop(job);
    for _ in 0..20 {
        assert!(
            reopened
                .start(ThemeRequest::Import(PathBuf::new()), || {})
                .is_err()
        );
    }
    release.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let (notify, ready) = mpsc::channel();
    let job = loop {
        let notify = notify.clone();
        match reopened.start(
            ThemeRequest::Export {
                directory: PathBuf::new(),
                appearance: Appearance::default(),
            },
            move || {
                let _ = notify.send(());
            },
        ) {
            Ok(job) => break job,
            Err(_) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(error) => panic!("permit was not released: {error}"),
        }
    };
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(
        job.take_result(),
        Some(Ok(ThemeCompletion::Exported(_)))
    ));
}

use desktop_organizer::{
    application::{AppResult, image_cache::ImageCache, images::*, ports::ThemeRepository},
    domain::{
        appearance::{Appearance, Rgb},
        background::*,
    },
    infrastructure::{images::LocalImages, themes::LocalThemes},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn id(value: u32) -> ImageId {
    ImageId::try_from(format!("{value:048x}")).unwrap()
}
fn image() -> RasterImage {
    RasterImage {
        width: 2,
        height: 1,
        pixels: vec![0xffff0000, 0x80004000],
    }
}
struct Decoder;
impl ImageDecoder for Decoder {
    fn decode(&self, data: &[u8]) -> AppResult<RasterImage> {
        if data == b"fixture" {
            Ok(image())
        } else {
            Err("bad image".into())
        }
    }
}
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "image-test-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn repo(&self, name: &str) -> LocalImages {
        LocalImages::new(self.0.join(name), Decoder, publish)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .canonicalize()
            .unwrap();
        if let Ok(root) = self.0.canonicalize() {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("image-test-")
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
#[test]
fn asset_keys_reject_paths_and_pixel_validation_rejects_invalid_alpha() {
    for key in [
        "../image",
        "C:\\image.png",
        &"z".repeat(48),
        &"a".repeat(47),
    ] {
        assert!(ImageId::try_from(key.to_string()).is_err());
    }
    assert_eq!(
        ImageId::try_from("A".repeat(48)).unwrap().key(),
        "a".repeat(48)
    );
    for invalid in [
        RasterImage {
            width: 0,
            height: 1,
            pixels: vec![],
        },
        RasterImage {
            width: 1025,
            height: 1,
            pixels: vec![0; 1025],
        },
        RasterImage {
            width: 1,
            height: 1,
            pixels: vec![0x00400000],
        },
        RasterImage {
            width: 2,
            height: 1,
            pixels: vec![0],
        },
    ] {
        assert!(invalid.validate().is_err());
    }
    image().validate().unwrap();
}
#[test]
fn image_import_is_a_private_copy_and_missing_or_corrupt_assets_fail() {
    let fixture = Fixture::new();
    let repo = fixture.repo("images");
    let source = fixture.0.join("source.bin");
    fs::write(&source, b"fixture").unwrap();
    let (asset, expected) = repo.import(&source).unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"fixture");
    fs::remove_file(&source).unwrap(); // This source is exclusively a project fixture.
    assert_eq!(repo.load(&asset).unwrap(), expected);
    fs::write(
        fixture
            .0
            .join("images")
            .join(format!("{}.dbimg", asset.key())),
        b"truncated",
    )
    .unwrap();
    assert!(repo.load(&asset).is_err());
    assert!(repo.load(&id(9)).is_err());
    let source = fixture.0.join("huge.bin");
    let file = fs::File::create(&source).unwrap();
    file.set_len(SOURCE_LIMIT + 1).unwrap();
    assert!(repo.import(&source).is_err());
}
#[test]
fn palette_unpremultiplies_translucency_and_auto_theme_preserves_manual_options() {
    assert_eq!(palette(&[0x80400000, 0]), Some(Rgb::new(127, 0, 0)));
    assert_eq!(palette(&[0, 0x01010101]), None);
    let mut style = Appearance {
        background: Some(Background {
            asset: id(1),
            fit: ImageFit::Contain,
            opacity: 37,
            auto_theme: true,
        }),
        title_visible: false,
        ..Default::default()
    };
    style.title.opacity = 13;
    let result = themed(style.clone(), Some(Rgb::new(255, 255, 255)));
    assert_eq!(result.body.color, Rgb::new(255, 255, 255));
    assert_eq!(result.text, Rgb::new(18, 24, 32));
    assert_eq!(result.background, style.background);
    assert_eq!(result.title.opacity, 13);
    assert!(!result.title_visible);
    assert_eq!(themed(style.clone(), None), style);
}
#[test]
fn portable_image_theme_restores_into_an_independent_library() {
    let fixture = Fixture::new();
    let first = Arc::new(fixture.repo("first"));
    let second = Arc::new(fixture.repo("second"));
    let original = first.store(&image()).unwrap();
    let mut appearance = Appearance::light();
    appearance.background = Some(Background {
        asset: original.clone(),
        fit: ImageFit::Contain,
        opacity: 19,
        auto_theme: true,
    });
    let themes = LocalThemes::new(publish).with_images(first);
    let path = themes.export(&fixture.0, &appearance).unwrap();
    let data = fs::read_to_string(&path).unwrap();
    assert!(!data.contains(&fixture.0.to_string_lossy().replace('\\', "\\\\")));
    assert!(data.contains("\"version\": 2"));
    let restored = LocalThemes::new(publish)
        .with_images(second.clone())
        .import(&path)
        .unwrap();
    let new_asset = restored.background.as_ref().unwrap().asset.clone();
    assert_ne!(new_asset, original);
    assert_eq!(second.load(&new_asset).unwrap(), image());
    let mut equivalent = restored;
    equivalent.background.as_mut().unwrap().asset = original;
    assert_eq!(equivalent, appearance);
    let mut invalid: serde_json::Value = serde_json::from_str(&data).unwrap();
    invalid["image"]["bgra"] = "ffffffff".into();
    fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(
        LocalThemes::new(publish)
            .with_images(second)
            .import(&path)
            .is_err()
    );
}
struct MemoryRepo {
    loads: Arc<AtomicUsize>,
    gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    big: bool,
}
impl ImageRepository for MemoryRepo {
    fn import(&self, _: &Path) -> AppResult<(ImageId, RasterImage)> {
        unreachable!()
    }
    fn store(&self, _: &RasterImage) -> AppResult<ImageId> {
        unreachable!()
    }
    fn load(&self, _: &ImageId) -> AppResult<RasterImage> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            let (lock, cv) = &**gate;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
        }
        Ok(if self.big {
            RasterImage {
                width: MAX_EDGE,
                height: MAX_EDGE,
                pixels: vec![0xff204060; PIXEL_LIMIT],
            }
        } else {
            image()
        })
    }
}
#[test]
fn cache_enforces_one_shared_budget_and_does_not_reload_at_idle() {
    let loads = Arc::new(AtomicUsize::new(0));
    let mut cache = ImageCache::new(Arc::new(MemoryRepo {
        loads: loads.clone(),
        gate: None,
        big: true,
    }));
    cache.desired((1..=9).map(id).collect());
    let (tx, rx) = mpsc::channel();
    cache
        .start(move || {
            tx.send(()).unwrap();
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    cache.complete().unwrap().unwrap();
    assert_eq!(cache.allocated_bytes(), CACHE_LIMIT);
    assert_eq!(loads.load(Ordering::SeqCst), 8);
    assert!(cache.get(&id(9)).unwrap().is_err());
    let a = cache.get(&id(1)).unwrap().as_ref().unwrap().clone();
    let b = cache.get(&id(1)).unwrap().as_ref().unwrap().clone();
    assert!(Arc::ptr_eq(&a, &b));
    cache.start(|| panic!("idle reload")).unwrap();
    assert_eq!(loads.load(Ordering::SeqCst), 8);
    cache.desired(Default::default());
    assert_eq!(cache.allocated_bytes(), 0);
}
#[test]
fn stale_image_batch_cannot_replace_a_new_configuration() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let loads = Arc::new(AtomicUsize::new(0));
    let mut cache = ImageCache::new(Arc::new(MemoryRepo {
        loads: loads.clone(),
        gate: Some(gate.clone()),
        big: false,
    }));
    cache.desired([id(1)].into());
    let (tx, rx) = mpsc::channel();
    cache
        .start(move || {
            tx.send(()).unwrap();
        })
        .unwrap();
    cache.desired([id(2)].into());
    {
        let (lock, cv) = &*gate;
        *lock.lock().unwrap() = true;
        cv.notify_all();
    }
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    cache.complete().unwrap().unwrap();
    assert!(cache.get(&id(1)).is_none());
    assert!(cache.get(&id(2)).is_none());
    let (tx, rx) = mpsc::channel();
    cache
        .start(move || {
            tx.send(()).unwrap();
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    cache.complete().unwrap().unwrap();
    assert!(cache.get(&id(2)).unwrap().is_ok());
    assert_eq!(loads.load(Ordering::SeqCst), 2);
}

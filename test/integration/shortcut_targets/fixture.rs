use desktop_organizer::domain::catalog::*;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub struct Fixture {
    pub base: PathBuf,
    pub root: PathBuf,
    pub desktop: PathBuf,
    pub outside: PathBuf,
}
static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
impl Fixture {
    pub fn new() -> Self {
        let base: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .components()
            .collect();
        fs::create_dir_all(&base).unwrap();
        let root = base.join(format!(
            "shortcut-targets-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let fixture = Self {
            desktop: root.join("desktop"),
            outside: root.join("targets"),
            root,
            base,
        };
        fs::create_dir_all(&fixture.desktop).unwrap();
        fs::create_dir(&fixture.outside).unwrap();
        fixture
    }
    pub fn item(&self, root: &Path, name: &str) -> Item {
        let path = root.join(name);
        fs::write(
            &path,
            b"synthetic model shortcut; not opened as a native link",
        )
        .unwrap();
        Item {
            target: path.into(),
            name: name.into(),
            kind: ItemKind::Shortcut,
            availability: Availability::Available,
            metadata: Default::default(),
        }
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
                    .starts_with("shortcut-targets-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
pub fn snapshot(root: &Path, items: Vec<Item>) -> DirectorySnapshot {
    DirectorySnapshot {
        root: root.into(),
        state: DirectoryState::Ready,
        items,
    }
}

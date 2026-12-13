use super::*;
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
pub struct Fixture {
    pub root: PathBuf,
    pub desktop: PathBuf,
    pub other: PathBuf,
}
impl Fixture {
    pub fn new() -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "file-sync-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
        let desktop = root.join("desktop");
        let other = root.join("other");
        fs::create_dir_all(&desktop).unwrap();
        fs::create_dir_all(&other).unwrap();
        Self {
            root,
            desktop,
            other,
        }
    }
    pub fn workspace(&self) -> Workspace {
        let mut workspace = Workspace::new(Config::default(), vec![self.desktop.clone()]).unwrap();
        workspace
            .create_group(
                "真实目录".into(),
                GroupKind::Directory {
                    root: self.other.clone(),
                },
                Default::default(),
            )
            .unwrap();
        workspace
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        if let (Ok(base), Ok(root)) = (base.canonicalize(), self.root.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("file-sync-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
pub fn item(path: &Path, id: u8) -> Item {
    Item {
        target: path.to_owned().into(),
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        kind: ItemKind::File,
        availability: Availability::Available,
        metadata: ItemMetadata {
            identity: Some(FileIdentity {
                volume: "volume-one".into(),
                file_id: [id; 16],
                created_ticks: 100,
            }),
            ..Default::default()
        },
    }
}
pub fn snapshot(root: &Path, items: Vec<Item>) -> DirectorySnapshot {
    DirectorySnapshot {
        root: root.to_owned(),
        items,
        state: DirectoryState::Ready,
    }
}

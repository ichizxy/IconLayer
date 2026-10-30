use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// File paths and namespace identities cannot be accidentally interchanged by
/// file operations. The opaque namespace name contains no native handle/PIDL.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ItemTarget {
    FileSystem(PathBuf),
    Shell(String),
}
impl ItemTarget {
    pub fn file_path(&self) -> Option<&Path> {
        match self {
            Self::FileSystem(path) => Some(path),
            Self::Shell(_) => None,
        }
    }
}
impl From<PathBuf> for ItemTarget {
    fn from(path: PathBuf) -> Self {
        Self::FileSystem(path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemKind {
    File,
    Folder,
    Shortcut,
    Shell,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Availability {
    Available,
    Missing,
    Inaccessible(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub target: ItemTarget,
    pub name: String,
    pub kind: ItemKind,
    pub availability: Availability,
    #[serde(default)]
    pub metadata: ItemMetadata,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<super::shortcut::ShortcutStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<FileIdentity>,
    pub size_bytes: Option<u64>,
    /// Milliseconds since Unix epoch; None for unavailable metadata/Shell items.
    pub modified_ms: Option<u64>,
}
/// Opaque volume key, file ID and creation clock from the same native handle.
/// A path/name/size match alone never supplies this identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileIdentity {
    pub volume: String,
    pub file_id: [u8; 16],
    pub created_ticks: u64,
}
impl FileIdentity {
    pub fn usable(&self) -> bool {
        !self.volume.is_empty()
            && self.volume.len() <= 256
            && !self.volume.contains('\0')
            && self.created_ticks > 0
            && self.file_id != [0; 16]
            && self.file_id != [255; 16]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectoryState {
    Ready,
    Missing,
    Inaccessible(String),
    Partial(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DirectorySnapshot {
    pub root: PathBuf,
    pub state: DirectoryState,
    pub items: Vec<Item>,
}

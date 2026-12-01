//! Logical desktop organization. Nothing here opens, changes, or moves files.
//! Catalogue identities are supplied by the host, never by a paint or hit-test.

use serde::Serialize;
use std::{collections::BTreeMap, fmt, path::PathBuf};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ItemId(String);

impl ItemId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct BoxId(pub u64);

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CatalogItem {
    pub id: ItemId,
    pub label: String,
    /// Locator observed by the host, not identity and not a move destination.
    pub source: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "box_id", rename_all = "snake_case")]
pub enum Home {
    Desktop,
    Box(BoxId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct BoxView {
    pub id: BoxId,
    pub title: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: CatalogItem,
    pub home: Home,
    /// Application artwork only; None uses the host's normal icon.
    pub icon_override: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub revision: u64,
    pub boxes: Vec<BoxView>,
    pub items: Vec<ItemView>,
    /// Ordered references to the same items; pinning creates no second owner.
    pub dock: Vec<ItemId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Command {
    CreateBox { id: BoxId, title: String },
    Place { item: ItemId, home: Home },
    SetPinned { item: ItemId, pinned: bool },
    SetIcon { item: ItemId, icon: Option<PathBuf> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    BoxCreated {
        id: BoxId,
        title: String,
    },
    HomeChanged {
        item: ItemId,
        from: Home,
        to: Home,
    },
    PinChanged {
        item: ItemId,
        pinned: bool,
    },
    IconChanged {
        item: ItemId,
        icon_override: Option<PathBuf>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Commit {
    pub revision: u64,
    /// None means the requested state already held; there is no repaint delta.
    pub change: Option<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelError {
    EmptyItemId,
    EmptySource,
    DuplicateItem(ItemId),
    MissingItem(ItemId),
    MissingBox(BoxId),
    DuplicateBox(BoxId),
    EmptyBoxTitle,
    EmptyIconPath,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyItemId => f.write_str("项目标识不能为空"),
            Self::EmptySource => f.write_str("项目缺少来源路径"),
            Self::DuplicateItem(id) => write!(f, "项目标识重复：{}", id.0),
            Self::MissingItem(id) => write!(f, "项目不存在：{}", id.0),
            Self::MissingBox(id) => write!(f, "盒子不存在：{}", id.0),
            Self::DuplicateBox(id) => write!(f, "盒子已存在：{}", id.0),
            Self::EmptyBoxTitle => f.write_str("盒子名称不能为空"),
            Self::EmptyIconPath => f.write_str("图标路径不能为空；恢复外观时不指定路径"),
        }
    }
}

impl std::error::Error for ModelError {}

pub struct Organizer {
    revision: u64,
    boxes: BTreeMap<BoxId, BoxView>,
    items: BTreeMap<ItemId, ItemView>,
    dock: Vec<ItemId>,
}

impl Organizer {
    pub fn from_catalog(items: impl IntoIterator<Item = CatalogItem>) -> Result<Self, ModelError> {
        let mut catalog = BTreeMap::new();
        for item in items {
            if item.id.0.trim().is_empty() {
                return Err(ModelError::EmptyItemId);
            }
            if item.source.as_os_str().is_empty() {
                return Err(ModelError::EmptySource);
            }
            let id = item.id.clone();
            if catalog.contains_key(&id) {
                return Err(ModelError::DuplicateItem(id));
            }
            catalog.insert(
                id,
                ItemView {
                    item,
                    home: Home::Desktop,
                    icon_override: None,
                },
            );
        }
        Ok(Self {
            revision: 0,
            boxes: BTreeMap::new(),
            items: catalog,
            dock: Vec::new(),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            boxes: self.boxes.values().cloned().collect(),
            items: self.items.values().cloned().collect(),
            dock: self.dock.clone(),
        }
    }

    pub fn apply(&mut self, command: Command) -> Result<Commit, ModelError> {
        let change = match command {
            Command::CreateBox { id, title } => {
                let title = title.trim();
                if title.is_empty() {
                    return Err(ModelError::EmptyBoxTitle);
                }
                if self.boxes.contains_key(&id) {
                    return Err(ModelError::DuplicateBox(id));
                }
                let title = title.to_owned();
                self.boxes.insert(
                    id,
                    BoxView {
                        id,
                        title: title.clone(),
                    },
                );
                Some(Change::BoxCreated { id, title })
            }
            Command::Place { item, home } => {
                if let Home::Box(id) = home {
                    if !self.boxes.contains_key(&id) {
                        return Err(ModelError::MissingBox(id));
                    }
                }
                let view = self
                    .items
                    .get_mut(&item)
                    .ok_or_else(|| ModelError::MissingItem(item.clone()))?;
                (view.home != home).then(|| {
                    let from = std::mem::replace(&mut view.home, home);
                    Change::HomeChanged {
                        item,
                        from,
                        to: home,
                    }
                })
            }
            Command::SetPinned { item, pinned } => {
                if !self.items.contains_key(&item) {
                    return Err(ModelError::MissingItem(item));
                }
                match (pinned, self.dock.iter().position(|id| id == &item)) {
                    (true, None) => {
                        self.dock.push(item.clone());
                        Some(Change::PinChanged { item, pinned })
                    }
                    (false, Some(index)) => {
                        self.dock.remove(index);
                        Some(Change::PinChanged { item, pinned })
                    }
                    _ => None,
                }
            }
            Command::SetIcon { item, icon } => {
                if icon
                    .as_ref()
                    .is_some_and(|path| path.as_os_str().is_empty())
                {
                    return Err(ModelError::EmptyIconPath);
                }
                let view = self
                    .items
                    .get_mut(&item)
                    .ok_or_else(|| ModelError::MissingItem(item.clone()))?;
                (view.icon_override != icon).then(|| {
                    view.icon_override = icon.clone();
                    Change::IconChanged {
                        item,
                        icon_override: icon,
                    }
                })
            }
        };
        if change.is_some() {
            self.revision += 1;
        }
        Ok(Commit {
            revision: self.revision,
            change,
        })
    }
}

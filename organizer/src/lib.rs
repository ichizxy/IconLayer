//! Logical desktop organization. Nothing here opens, changes, or moves files.
//! Catalogue identities are supplied by the host, never by a paint or hit-test.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::PathBuf,
};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ItemId(String);

impl ItemId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct BoxId(pub u64);

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CatalogItem {
    pub id: ItemId,
    pub label: String,
    /// Locator observed by the host, not identity and not a move destination.
    pub source: PathBuf,
}

/// Workspace-relative coordinates in 96-DPI units, not screen pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Default for Bounds {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 256,
            height: 232,
        }
    }
}

impl Bounds {
    pub fn is_valid(self) -> bool {
        const LIMIT: i32 = 32_768;
        (0..LIMIT).contains(&self.x)
            && (0..LIMIT).contains(&self.y)
            && (1..=LIMIT).contains(&self.width)
            && (1..=LIMIT).contains(&self.height)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "box_id", rename_all = "snake_case")]
pub enum Home {
    Desktop,
    Box(BoxId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BoxView {
    pub id: BoxId,
    pub title: String,
    pub bounds: Bounds,
    /// Ordered ownership, never a second copy of the project.
    pub members: Vec<ItemId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: CatalogItem,
    pub home: Home,
    /// Preferred loose position, kept when the project enters a box.
    pub position: Option<Position>,
    /// Application artwork only; None uses the host's normal icon.
    pub icon_override: Option<PathBuf>,
    pub external_reference: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub revision: u64,
    pub boxes: Vec<BoxView>,
    pub items: Vec<ItemView>,
    /// Ordered references to the same items; pinning creates no second owner.
    pub dock: Vec<ItemId>,
}

/// Durable Shell locator for an item deliberately added by reference.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExternalSource {
    pub id: ItemId,
    pub source: PathBuf,
    pub filesystem: bool,
}
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ItemPlacement {
    pub item: ItemId,
    #[serde(default)]
    pub position: Option<Position>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    CreateBox {
        id: BoxId,
        title: String,
    },
    AddBox {
        title: String,
        bounds: Bounds,
    },
    RenameBox {
        id: BoxId,
        title: String,
    },
    SetBoxBounds {
        id: BoxId,
        bounds: Bounds,
    },
    DissolveBox {
        id: BoxId,
    },
    Place {
        item: ItemId,
        home: Home,
    },
    PlaceItems {
        items: Vec<ItemPlacement>,
        home: Home,
        #[serde(default)]
        before: Option<ItemId>,
    },
    SetPinned {
        item: ItemId,
        pinned: bool,
    },
    SetIcon {
        item: ItemId,
        icon: Option<PathBuf>,
    },
    AttachExternal {
        sources: Vec<ExternalSource>,
        items: Vec<ItemId>,
        home: Home,
    },
    ForgetExternal {
        item: ItemId,
    },
    Undo,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    BoxCreated {
        id: BoxId,
        title: String,
    },
    BoxRenamed {
        id: BoxId,
        title: String,
    },
    BoxReshaped {
        id: BoxId,
        bounds: Bounds,
    },
    BoxDissolved {
        id: BoxId,
    },
    HomeChanged {
        item: ItemId,
        from: Home,
        to: Home,
    },
    ItemsPlaced {
        items: Vec<ItemId>,
        home: Home,
    },
    PinChanged {
        item: ItemId,
        pinned: bool,
    },
    IconChanged {
        item: ItemId,
        icon_override: Option<PathBuf>,
    },
    ExternalAttached {
        items: Vec<ItemId>,
        home: Home,
    },
    ExternalForgotten {
        item: ItemId,
    },
    Undone,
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
    InvalidBoxTitle,
    InvalidBounds,
    InvalidPlacement,
    EmptyIconPath,
    InvalidLayout,
    RevisionLimit,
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
            Self::InvalidBoxTitle => f.write_str("盒子名称不能超过 80 个字符或包含控制字符"),
            Self::InvalidBounds => f.write_str("盒子的尺寸或位置无效"),
            Self::InvalidPlacement => f.write_str("项目位置或顺序无效"),
            Self::EmptyIconPath => f.write_str("图标路径不能为空；恢复外观时不指定路径"),
            Self::InvalidLayout => f.write_str("布局包含重复归属或无效记录"),
            Self::RevisionLimit => f.write_str("布局版本已到上限"),
        }
    }
}
impl std::error::Error for ModelError {}

/// Evidence about the file at a particular Shell parsing name. A locator
/// observed in the catalogue is still required for Shell operations.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OriginWitness {
    pub source_key: ItemId,
    pub file_key: Option<ItemId>,
    #[serde(default)]
    pub retired: bool,
}

/// Disk state contains logical records only; paths of observed catalogue items
/// never become restore instructions. Absent items keep their records.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutState {
    revision: u64,
    next_box: u64,
    boxes: BTreeMap<BoxId, BoxView>,
    positions: BTreeMap<ItemId, Position>,
    icons: BTreeMap<ItemId, PathBuf>,
    dock: Vec<ItemId>,
    origin_witnesses: BTreeMap<ItemId, OriginWitness>,
    external: BTreeMap<ItemId, ExternalSource>,
}

impl LayoutState {
    pub fn external(&self) -> &BTreeMap<ItemId, ExternalSource> {
        &self.external
    }
    pub fn references_icon(&self, path: &std::path::Path) -> bool {
        self.icons.values().any(|icon| icon == path)
    }

    pub fn origin_witnesses(&self) -> &BTreeMap<ItemId, OriginWitness> {
        &self.origin_witnesses
    }

    fn uses(&self, item: &ItemId) -> bool {
        self.external.contains_key(item)
            || self.positions.contains_key(item)
            || self.icons.contains_key(item)
            || self.dock.contains(item)
            || self.home(item) != Home::Desktop
    }
    fn validate(&self) -> Result<(), ModelError> {
        let mut members = BTreeSet::new();
        for (id, view) in &self.boxes {
            title(&view.title)?;
            if *id != view.id
                || !view.bounds.is_valid()
                || view
                    .members
                    .iter()
                    .any(|item| item.0.is_empty() || !members.insert(item))
            {
                return Err(ModelError::InvalidLayout);
            }
        }
        if self.boxes.keys().any(|id| id.0 > self.next_box)
            || self.dock.iter().collect::<BTreeSet<_>>().len() != self.dock.len()
            || self.dock.iter().any(|id| id.0.is_empty())
            || self
                .positions
                .iter()
                .any(|(id, position)| id.0.is_empty() || !valid_position(*position))
            || self
                .icons
                .iter()
                .any(|(id, icon)| id.0.is_empty() || icon.as_os_str().is_empty())
        {
            return Err(ModelError::InvalidLayout);
        }
        Ok(())
    }

    fn home(&self, item: &ItemId) -> Home {
        self.boxes
            .values()
            .find(|view| view.members.contains(item))
            .map_or(Home::Desktop, |view| Home::Box(view.id))
    }

    fn rekey(&mut self, old: &ItemId, new: &ItemId) {
        self.origin_witnesses.remove(old);
        if let Some(mut source) = self.external.remove(old) {
            source.id = new.clone();
            self.external.insert(new.clone(), source);
        }
        if let Some(position) = self.positions.remove(old) {
            self.positions.insert(new.clone(), position);
        }
        if let Some(icon) = self.icons.remove(old) {
            self.icons.insert(new.clone(), icon);
        }
        for list in self
            .boxes
            .values_mut()
            .map(|view| &mut view.members)
            .chain([&mut self.dock])
        {
            for item in list {
                if item == old {
                    *item = new.clone();
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct Organizer {
    catalogue: BTreeMap<ItemId, CatalogItem>,
    layout: LayoutState,
    undo: Vec<LayoutState>,
}

fn title(value: &str) -> Result<String, ModelError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(ModelError::EmptyBoxTitle);
    }
    if value.chars().count() > 80 || value.chars().any(char::is_control) {
        return Err(ModelError::InvalidBoxTitle);
    }
    Ok(value.into())
}

fn valid_position(position: Position) -> bool {
    (0..32_768).contains(&position.x) && (0..32_768).contains(&position.y)
}

impl Organizer {
    pub fn from_catalog(items: impl IntoIterator<Item = CatalogItem>) -> Result<Self, ModelError> {
        Self::from_layout(items, LayoutState::default())
    }

    pub fn from_layout(
        items: impl IntoIterator<Item = CatalogItem>,
        layout: LayoutState,
    ) -> Result<Self, ModelError> {
        layout.validate()?;
        Ok(Self {
            catalogue: Self::catalogue(items)?,
            layout,
            undo: Vec::new(),
        })
    }

    fn catalogue(
        items: impl IntoIterator<Item = CatalogItem>,
    ) -> Result<BTreeMap<ItemId, CatalogItem>, ModelError> {
        let mut catalog = BTreeMap::new();
        for item in items {
            if item.id.0.trim().is_empty() {
                return Err(ModelError::EmptyItemId);
            }
            if item.source.as_os_str().is_empty() {
                return Err(ModelError::EmptySource);
            }
            let id = item.id.clone();
            if catalog.insert(id.clone(), item).is_some() {
                return Err(ModelError::DuplicateItem(id));
            }
        }
        Ok(catalog)
    }

    pub fn update_catalog(
        &mut self,
        items: impl IntoIterator<Item = CatalogItem>,
    ) -> Result<(), ModelError> {
        self.catalogue = Self::catalogue(items)?;
        Ok(())
    }

    /// Called only after the host has confirmed the exact renamed Shell object.
    pub fn retain_renamed_identity(
        &mut self,
        old: &ItemId,
        new: &ItemId,
    ) -> Result<(), ModelError> {
        if old != new {
            for layout in self.undo.iter_mut().chain([&mut self.layout]) {
                // A retired record for this path cannot own the confirmed object.
                layout.origin_witnesses.remove(new);
                layout.external.remove(new);
                layout.positions.remove(new);
                layout.icons.remove(new);
                layout.dock.retain(|item| item != new);
                for view in layout.boxes.values_mut() {
                    view.members.retain(|item| item != new);
                }
                layout.rekey(old, new);
            }
        }
        Ok(())
    }

    pub fn update_external_locator(&mut self, item: &ItemId, source: &std::path::Path) {
        for state in self.undo.iter_mut().chain([&mut self.layout]) {
            if let Some(binding) = state.external.get_mut(item) {
                binding.source = source.to_owned();
            }
        }
    }
    pub fn remember_origins(&mut self, current: impl IntoIterator<Item = (ItemId, OriginWitness)>) {
        let current: Vec<_> = current.into_iter().collect();
        for layout in self.undo.iter_mut().chain([&mut self.layout]) {
            let stale: Vec<_> = layout
                .origin_witnesses
                .iter()
                .filter(|(id, origin)| !origin.retired && !layout.uses(id))
                .map(|(id, _)| id.clone())
                .collect();
            for id in stale {
                layout.origin_witnesses.remove(&id);
            }
            for (id, origin) in &current {
                if layout.uses(id) {
                    layout.origin_witnesses.retain(|other, known| {
                        *other == *id || known.retired || known.source_key != origin.source_key
                    });
                    layout.origin_witnesses.insert(id.clone(), origin.clone());
                }
            }
        }
    }

    pub fn retire_tentative(&mut self, item: &ItemId) {
        for layout in self.undo.iter_mut().chain([&mut self.layout]) {
            if let Some(witness) = layout.origin_witnesses.get_mut(item)
                && witness.file_key.is_none()
            {
                witness.retired = true;
            }
        }
    }
    pub fn revision(&self) -> u64 {
        self.layout.revision
    }
    pub fn layout(&self) -> &LayoutState {
        &self.layout
    }
    pub fn member_count(&self, id: BoxId) -> Option<usize> {
        self.layout.boxes.get(&id).map(|view| view.members.len())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.layout.revision,
            boxes: self.layout.boxes.values().cloned().collect(),
            items: self
                .catalogue
                .values()
                .map(|item| ItemView {
                    item: item.clone(),
                    home: self.layout.home(&item.id),
                    position: self.layout.positions.get(&item.id).copied(),
                    icon_override: self.layout.icons.get(&item.id).cloned(),
                    external_reference: self.layout.external.contains_key(&item.id),
                })
                .collect(),
            dock: self.layout.dock.clone(),
        }
    }

    pub fn apply(&mut self, command: Command) -> Result<Commit, ModelError> {
        let mut next = self.layout.clone();
        let change = if command == Command::Undo {
            self.undo.last().map(|before| {
                next = before.clone();
                // Box handles are never recycled, even following an undo.
                next.next_box = self.layout.next_box;
                Change::Undone
            })
        } else {
            self.change(&mut next, command)?
        };
        if change.is_some() {
            next.revision = self
                .layout
                .revision
                .checked_add(1)
                .ok_or(ModelError::RevisionLimit)?;
            let before = std::mem::replace(&mut self.layout, next);
            if change == Some(Change::Undone) {
                self.undo.pop();
            } else {
                if self.undo.len() >= 32 {
                    self.undo.remove(0);
                }
                self.undo.push(before);
            }
        }
        Ok(Commit {
            revision: self.layout.revision,
            change,
        })
    }

    fn change(
        &self,
        next: &mut LayoutState,
        command: Command,
    ) -> Result<Option<Change>, ModelError> {
        Ok(match command {
            Command::CreateBox { id, title } => {
                Some(Self::create(next, id, title, Bounds::default())?)
            }
            Command::AddBox { title, bounds } => {
                let id = BoxId(
                    next.next_box
                        .checked_add(1)
                        .ok_or(ModelError::RevisionLimit)?,
                );
                Some(Self::create(next, id, title, bounds)?)
            }
            Command::RenameBox { id, title: value } => {
                let title = title(&value)?;
                let view = next.boxes.get_mut(&id).ok_or(ModelError::MissingBox(id))?;
                (view.title != title).then(|| {
                    view.title.clone_from(&title);
                    Change::BoxRenamed { id, title }
                })
            }
            Command::SetBoxBounds { id, bounds } => {
                if !bounds.is_valid() {
                    return Err(ModelError::InvalidBounds);
                }
                let view = next.boxes.get_mut(&id).ok_or(ModelError::MissingBox(id))?;
                (view.bounds != bounds).then(|| {
                    view.bounds = bounds;
                    Change::BoxReshaped { id, bounds }
                })
            }
            Command::DissolveBox { id } => {
                next.boxes.remove(&id).ok_or(ModelError::MissingBox(id))?;
                Some(Change::BoxDissolved { id })
            }
            Command::Place { item, home } => {
                self.require(&item)?;
                Self::require_box(next, home)?;
                let from = next.home(&item);
                (from != home).then(|| {
                    for view in next.boxes.values_mut() {
                        view.members.retain(|id| *id != item);
                    }
                    if let Home::Box(id) = home {
                        next.boxes.get_mut(&id).unwrap().members.push(item.clone());
                    }
                    Change::HomeChanged {
                        item,
                        from,
                        to: home,
                    }
                })
            }
            Command::PlaceItems {
                items,
                home,
                before,
            } => {
                Self::require_box(next, home)?;
                let mut moving = BTreeSet::new();
                for row in &items {
                    self.require(&row.item)?;
                    if !moving.insert(row.item.clone())
                        || row
                            .position
                            .is_some_and(|point| home != Home::Desktop || !valid_position(point))
                    {
                        return Err(ModelError::InvalidPlacement);
                    }
                }
                if let Some(item) = &before
                    && (home == Home::Desktop || next.home(item) != home || moving.contains(item))
                {
                    return Err(ModelError::InvalidPlacement);
                }
                for view in next.boxes.values_mut() {
                    view.members.retain(|id| !moving.contains(id));
                }
                if let Home::Box(id) = home {
                    let members = &mut next.boxes.get_mut(&id).unwrap().members;
                    let index = before
                        .as_ref()
                        .and_then(|item| members.iter().position(|id| id == item))
                        .unwrap_or(members.len());
                    members.splice(index..index, items.iter().map(|row| row.item.clone()));
                } else {
                    for row in &items {
                        if let Some(point) = row.position {
                            next.positions.insert(row.item.clone(), point);
                        }
                    }
                }
                (*next != self.layout).then(|| Change::ItemsPlaced {
                    items: items.into_iter().map(|row| row.item).collect(),
                    home,
                })
            }
            Command::SetPinned { item, pinned } => {
                self.require(&item)?;
                match (pinned, next.dock.iter().position(|id| id == &item)) {
                    (true, None) => {
                        next.dock.push(item.clone());
                        Some(Change::PinChanged { item, pinned })
                    }
                    (false, Some(index)) => {
                        next.dock.remove(index);
                        Some(Change::PinChanged { item, pinned })
                    }
                    _ => None,
                }
            }
            Command::SetIcon { item, icon } => {
                self.require(&item)?;
                if icon
                    .as_ref()
                    .is_some_and(|path| path.as_os_str().is_empty())
                {
                    return Err(ModelError::EmptyIconPath);
                }
                (next.icons.get(&item) != icon.as_ref()).then(|| {
                    if let Some(path) = &icon {
                        next.icons.insert(item.clone(), path.clone());
                    } else {
                        next.icons.remove(&item);
                    }
                    Change::IconChanged {
                        item,
                        icon_override: icon,
                    }
                })
            }
            Command::AttachExternal {
                sources,
                items,
                home,
            } => {
                Self::require_box(next, home)?;
                let moving: BTreeSet<_> = items.iter().collect();
                if moving.len() != items.len() {
                    return Err(ModelError::InvalidPlacement);
                }
                for id in &items {
                    self.require(id)?;
                }
                for source in sources {
                    if !moving.contains(&source.id)
                        || self
                            .catalogue
                            .get(&source.id)
                            .is_none_or(|item| item.source != source.source)
                    {
                        return Err(ModelError::InvalidPlacement);
                    }
                    next.external.insert(source.id.clone(), source);
                }
                // Preserve order of members already at this destination.
                let changes: Vec<_> = items.iter().filter(|id| next.home(id) != home).collect();
                for view in next.boxes.values_mut() {
                    view.members.retain(|id| !changes.contains(&id));
                }
                if let Home::Box(box_id) = home {
                    next.boxes
                        .get_mut(&box_id)
                        .unwrap()
                        .members
                        .extend(changes.into_iter().cloned());
                }
                (*next != self.layout).then_some(Change::ExternalAttached { items, home })
            }
            Command::ForgetExternal { item } => {
                if next.external.remove(&item).is_none() {
                    return Err(ModelError::MissingItem(item));
                }
                for view in next.boxes.values_mut() {
                    view.members.retain(|id| *id != item);
                }
                next.positions.remove(&item);
                Some(Change::ExternalForgotten { item })
            }
            Command::Undo => unreachable!(),
        })
    }

    fn require(&self, item: &ItemId) -> Result<(), ModelError> {
        self.catalogue
            .contains_key(item)
            .then_some(())
            .ok_or_else(|| ModelError::MissingItem(item.clone()))
    }

    fn require_box(layout: &LayoutState, home: Home) -> Result<(), ModelError> {
        if let Home::Box(id) = home
            && !layout.boxes.contains_key(&id)
        {
            return Err(ModelError::MissingBox(id));
        }
        Ok(())
    }

    fn create(
        layout: &mut LayoutState,
        id: BoxId,
        value: String,
        bounds: Bounds,
    ) -> Result<Change, ModelError> {
        let title = title(&value)?;
        if !bounds.is_valid() {
            return Err(ModelError::InvalidBounds);
        }
        if layout.boxes.contains_key(&id) {
            return Err(ModelError::DuplicateBox(id));
        }
        layout.boxes.insert(
            id,
            BoxView {
                id,
                title: title.clone(),
                bounds,
                members: Vec::new(),
            },
        );
        layout.next_box = layout.next_box.max(id.0);
        Ok(Change::BoxCreated { id, title })
    }
}

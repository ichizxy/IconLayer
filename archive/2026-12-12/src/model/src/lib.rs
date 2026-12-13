//! Layout and appearance for Shell items observed on the desktop.
//! The host supplies identities and locators; the model never accesses files.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Path, PathBuf},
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CatalogItem {
    pub id: ItemId,
    pub label: String,
    /// Current Shell locator, not an identity or a move destination.
    pub source: PathBuf,
}

/// Workspace-relative coordinates in 96-DPI units, not screen pixels.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Position {
    pub x: i32,
    pub y: i32,
}

impl Position {
    fn valid(self) -> bool {
        (0..32_768).contains(&self.x) && (0..32_768).contains(&self.y)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopPlacementMode {
    #[default]
    Grid,
    Free,
}

impl DesktopPlacementMode {
    fn is_grid(&self) -> bool {
        *self == Self::Grid
    }
}

/// A measured workspace point. Its recorded DPI preserves exact pixels at
/// the original scale while retaining a logical position on other DPIs.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopPixels {
    pub x: i32,
    pub y: i32,
    pub dpi: u32,
}

impl DesktopPixels {
    fn valid(self) -> bool {
        (96..=1536).contains(&self.dpi)
            && (-32_768..32_768).contains(&self.x)
            && (-32_768..32_768).contains(&self.y)
    }

    fn logical(self) -> Position {
        let dpi = i64::from(self.dpi);
        let dip = |v: i32| ((i64::from(v).max(0) * 96 + dpi / 2) / dpi) as i32;
        Position {
            x: dip(self.x),
            y: dip(self.y),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopPlacement {
    pub item: ItemId,
    pub pixels: DesktopPixels,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: CatalogItem,
    pub position: Option<Position>,
    pub desktop_pixels: Option<DesktopPixels>,
    /// Application artwork only; None uses the Shell's icon.
    pub icon_override: Option<PathBuf>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub revision: u64,
    pub desktop_placement_mode: DesktopPlacementMode,
    /// Back-to-front authored stacking order.
    pub desktop_stack: Vec<ItemId>,
    /// Items whose exact measured overlap is also allowed in Grid mode.
    pub desktop_grid_stack: BTreeSet<ItemId>,
    pub items: Vec<ItemView>,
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
    SetDesktopPlacementMode {
        mode: DesktopPlacementMode,
    },
    /// The host interprets the position of the first selected item, then
    /// resolves a complete placement plan against the actual screen.
    MoveDesktopItems {
        items: Vec<ItemId>,
        position: Position,
    },
    /// Complete measured plan, ordered back-to-front, including shifted neighbors.
    #[serde(skip_deserializing)]
    PlaceDesktopItems {
        items: Vec<DesktopPlacement>,
        grid_stack: BTreeSet<ItemId>,
    },
    /// Set logical positions where exact measured coordinates are unavailable.
    SetDesktopPositions {
        items: Vec<ItemPlacement>,
    },
    SetIcon {
        item: ItemId,
        icon: Option<PathBuf>,
    },
    Undo,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    DesktopPlacementModeChanged {
        mode: DesktopPlacementMode,
    },
    ItemsPlaced {
        items: Vec<ItemId>,
    },
    IconChanged {
        item: ItemId,
        icon_override: Option<PathBuf>,
    },
    Undone,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Commit {
    pub revision: u64,
    /// None means the operation made no change.
    pub change: Option<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelError {
    EmptyItemId,
    EmptySource,
    DuplicateItem(ItemId),
    MissingItem(ItemId),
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
            Self::InvalidPlacement => f.write_str("项目位置或顺序无效"),
            Self::EmptyIconPath => f.write_str("图标路径不能为空；恢复外观时不指定路径"),
            Self::InvalidLayout => f.write_str("桌面布局包含无效记录"),
            Self::RevisionLimit => f.write_str("布局版本已到上限"),
        }
    }
}

impl std::error::Error for ModelError {}

/// Evidence about the item at a Shell parsing name, used when re-enumerating.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct OriginWitness {
    pub source_key: ItemId,
    pub file_key: Option<ItemId>,
    #[serde(default)]
    pub retired: bool,
}

/// Durable desktop records, retained even when a known item is absent.
/// Observed catalogue locators are not persisted as restore instructions.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutState {
    revision: u64,
    positions: BTreeMap<ItemId, Position>,
    #[serde(skip_serializing_if = "DesktopPlacementMode::is_grid")]
    desktop_placement_mode: DesktopPlacementMode,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    desktop_pixels: BTreeMap<ItemId, DesktopPixels>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    desktop_stack: Vec<ItemId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    desktop_grid_stack: BTreeSet<ItemId>,
    icons: BTreeMap<ItemId, PathBuf>,
    origin_witnesses: BTreeMap<ItemId, OriginWitness>,
}

impl LayoutState {
    pub fn empty_with_desktop_mode(desktop_placement_mode: DesktopPlacementMode) -> Self {
        Self {
            desktop_placement_mode,
            ..Self::default()
        }
    }

    /// Project a version-1 legacy wrapper's `layout` object into desktop state.
    /// Old memberships are ignored: the host enumerates actual desktop items.
    pub fn from_legacy_json(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        let mut fields: serde_json::Map<String, serde_json::Value> = serde_json::from_value(value)?;
        let mut excluded = BTreeSet::new();
        if let Some(external) = fields.remove("external") {
            let bindings: BTreeMap<ItemId, serde::de::IgnoredAny> =
                serde_json::from_value(external)?;
            excluded.extend(bindings.into_keys());
        }
        if let Some(references) = fields.remove("reference_only") {
            excluded.extend(serde_json::from_value::<BTreeSet<ItemId>>(references)?);
        }
        for field in ["next_box", "next_separator", "boxes", "dock"] {
            fields.remove(field);
        }
        let mut layout: Self = serde_json::from_value(fields.into())?;
        for id in excluded {
            layout.remove_item(&id);
        }
        Ok(layout)
    }

    pub fn references_icon(&self, path: &Path) -> bool {
        self.icon_paths().any(|icon| icon == path)
    }

    pub fn icon_paths(&self) -> impl Iterator<Item = &Path> {
        self.icons.values().map(PathBuf::as_path)
    }

    pub fn origin_witnesses(&self) -> &BTreeMap<ItemId, OriginWitness> {
        &self.origin_witnesses
    }

    fn uses(&self, item: &ItemId) -> bool {
        self.positions.contains_key(item) || self.icons.contains_key(item)
    }

    fn validate(&self) -> Result<(), ModelError> {
        let stack: BTreeSet<_> = self.desktop_stack.iter().collect();
        if self
            .positions
            .iter()
            .any(|(id, position)| id.0.trim().is_empty() || !position.valid())
            || self.desktop_pixels.iter().any(|(id, pixels)| {
                !pixels.valid() || self.positions.get(id) != Some(&pixels.logical())
            })
            || stack.len() != self.desktop_stack.len()
            || stack
                .iter()
                .any(|id| !self.desktop_pixels.contains_key(*id))
            || self
                .desktop_grid_stack
                .iter()
                .any(|id| !self.desktop_pixels.contains_key(id))
            || self
                .icons
                .iter()
                .any(|(id, icon)| id.0.trim().is_empty() || icon.as_os_str().is_empty())
        {
            return Err(ModelError::InvalidLayout);
        }
        Ok(())
    }

    fn clear_measurement(&mut self, item: &ItemId) {
        self.desktop_pixels.remove(item);
        self.desktop_stack.retain(|id| id != item);
        self.desktop_grid_stack.remove(item);
    }

    fn remove_item(&mut self, item: &ItemId) {
        self.clear_measurement(item);
        self.origin_witnesses.remove(item);
        self.positions.remove(item);
        self.icons.remove(item);
    }

    fn set_measurement(&mut self, row: &DesktopPlacement) {
        self.positions
            .insert(row.item.clone(), row.pixels.logical());
        self.desktop_pixels.insert(row.item.clone(), row.pixels);
    }

    fn rekey(&mut self, old: &ItemId, new: &ItemId) {
        self.origin_witnesses.remove(old);
        if let Some(position) = self.positions.remove(old) {
            self.positions.insert(new.clone(), position);
        }
        if let Some(pixels) = self.desktop_pixels.remove(old) {
            self.desktop_pixels.insert(new.clone(), pixels);
        }
        if self.desktop_grid_stack.remove(old) {
            self.desktop_grid_stack.insert(new.clone());
        }
        if let Some(icon) = self.icons.remove(old) {
            self.icons.insert(new.clone(), icon);
        }
        if let Some(item) = self.desktop_stack.iter_mut().find(|item| *item == old) {
            *item = new.clone();
        }
    }
}

#[derive(Clone)]
pub struct Organizer {
    catalogue: BTreeMap<ItemId, CatalogItem>,
    layout: LayoutState,
    undo: Vec<LayoutState>,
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

    /// Move layout history to the new identity after the host confirms the
    /// same Shell object was renamed. The host also supplies the new catalogue.
    pub fn retain_renamed_identity(
        &mut self,
        old: &ItemId,
        new: &ItemId,
    ) -> Result<(), ModelError> {
        if new.0.trim().is_empty() {
            return Err(ModelError::EmptyItemId);
        }
        if old != new {
            for state in self.history() {
                // A previous record for the new name is not the renamed object.
                state.remove_item(new);
                state.rekey(old, new);
            }
        }
        Ok(())
    }

    pub fn remember_origins(&mut self, current: impl IntoIterator<Item = (ItemId, OriginWitness)>) {
        let current: Vec<_> = current.into_iter().collect();
        for state in self.history() {
            let positions = &state.positions;
            let icons = &state.icons;
            state.origin_witnesses.retain(|id, origin| {
                origin.retired || positions.contains_key(id) || icons.contains_key(id)
            });
            for (id, origin) in &current {
                if state.uses(id) {
                    state.origin_witnesses.retain(|other, known| {
                        other == id || known.retired || known.source_key != origin.source_key
                    });
                    state.origin_witnesses.insert(id.clone(), origin.clone());
                }
            }
        }
    }

    /// Keep positions of untouched rows stable across the last placement and its undo.
    pub fn retain_placement_anchors(
        &mut self,
        anchors: &[(ItemId, Position)],
    ) -> Result<(), ModelError> {
        for (item, position) in anchors {
            self.require(item)?;
            if !position.valid() {
                return Err(ModelError::InvalidPlacement);
            }
        }
        for state in self.undo.last_mut().into_iter().chain([&mut self.layout]) {
            for (item, position) in anchors {
                state.positions.entry(item.clone()).or_insert(*position);
            }
        }
        Ok(())
    }

    /// Record initial Shell placement without adding an undo entry. Older
    /// history receives the measured position only where the item had none.
    pub fn remember_desktop_arrivals(
        &mut self,
        rows: &[DesktopPlacement],
    ) -> Result<(), ModelError> {
        self.validate_measurements(rows)?;
        for state in &mut self.undo {
            for row in rows {
                if !state.positions.contains_key(&row.item) {
                    state.set_measurement(row);
                }
            }
        }
        for row in rows {
            self.layout.set_measurement(row);
        }
        Ok(())
    }

    pub fn retire_tentative(&mut self, item: &ItemId) {
        for state in self.history() {
            if let Some(witness) = state.origin_witnesses.get_mut(item) {
                if witness.file_key.is_none() {
                    witness.retired = true;
                }
            }
        }
    }

    pub fn revision(&self) -> u64 {
        self.layout.revision
    }

    pub fn layout(&self) -> &LayoutState {
        &self.layout
    }

    pub fn icon_override(&self, id: &ItemId) -> Option<&Path> {
        self.layout.icons.get(id).map(PathBuf::as_path)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.layout.revision,
            desktop_placement_mode: self.layout.desktop_placement_mode,
            desktop_stack: self.layout.desktop_stack.clone(),
            desktop_grid_stack: self.layout.desktop_grid_stack.clone(),
            items: self
                .catalogue
                .values()
                .map(|item| ItemView {
                    item: item.clone(),
                    position: self.layout.positions.get(&item.id).copied(),
                    desktop_pixels: self.layout.desktop_pixels.get(&item.id).copied(),
                    icon_override: self.layout.icons.get(&item.id).cloned(),
                })
                .collect(),
        }
    }

    pub fn apply(&mut self, command: Command) -> Result<Commit, ModelError> {
        let mut next = self.layout.clone();
        let change = if command == Command::Undo {
            self.undo.last().map(|before| {
                next.clone_from(before);
                Change::Undone
            })
        } else {
            let change = self.change(&mut next, command)?;
            (next != self.layout).then_some(change)
        };
        if let Some(change) = &change {
            next.revision = self
                .layout
                .revision
                .checked_add(1)
                .ok_or(ModelError::RevisionLimit)?;
            let before = std::mem::replace(&mut self.layout, next);
            match change {
                Change::Undone => {
                    self.undo.pop();
                }
                Change::DesktopPlacementModeChanged { mode } => {
                    // Placement mode is a preference, not an undoable move.
                    for state in &mut self.undo {
                        state.desktop_placement_mode = *mode;
                    }
                }
                _ => {
                    if self.undo.len() >= 32 {
                        self.undo.remove(0);
                    }
                    self.undo.push(before);
                }
            }
        }
        Ok(Commit {
            revision: self.layout.revision,
            change,
        })
    }

    fn change(&self, next: &mut LayoutState, command: Command) -> Result<Change, ModelError> {
        Ok(match command {
            Command::SetDesktopPlacementMode { mode } => {
                next.desktop_placement_mode = mode;
                Change::DesktopPlacementModeChanged { mode }
            }
            Command::MoveDesktopItems { .. } => return Err(ModelError::InvalidPlacement),
            Command::PlaceDesktopItems { items, grid_stack } => {
                let moving = self.validate_measurements(&items)?;
                if !grid_stack.iter().all(|id| moving.contains(id)) {
                    return Err(ModelError::InvalidPlacement);
                }
                next.desktop_stack.retain(|id| !moving.contains(id));
                next.desktop_grid_stack.retain(|id| !moving.contains(id));
                for row in &items {
                    next.set_measurement(row);
                    next.desktop_stack.push(row.item.clone());
                }
                next.desktop_grid_stack.extend(grid_stack);
                Change::ItemsPlaced {
                    items: items.into_iter().map(|row| row.item).collect(),
                }
            }
            Command::SetDesktopPositions { items } => {
                let mut moving = BTreeSet::new();
                for row in &items {
                    self.require(&row.item)?;
                    if !moving.insert(&row.item) || row.position.is_some_and(|point| !point.valid())
                    {
                        return Err(ModelError::InvalidPlacement);
                    }
                    if let Some(point) = row.position {
                        next.clear_measurement(&row.item);
                        next.positions.insert(row.item.clone(), point);
                    }
                }
                Change::ItemsPlaced {
                    items: items.into_iter().map(|row| row.item).collect(),
                }
            }
            Command::SetIcon { item, icon } => {
                self.require(&item)?;
                if let Some(path) = &icon {
                    if path.as_os_str().is_empty() {
                        return Err(ModelError::EmptyIconPath);
                    }
                    next.icons.insert(item.clone(), path.clone());
                } else {
                    next.icons.remove(&item);
                }
                Change::IconChanged {
                    item,
                    icon_override: icon,
                }
            }
            Command::Undo => unreachable!(),
        })
    }

    fn history(&mut self) -> impl Iterator<Item = &mut LayoutState> {
        self.undo.iter_mut().chain([&mut self.layout])
    }

    fn require(&self, item: &ItemId) -> Result<(), ModelError> {
        if self.catalogue.contains_key(item) {
            Ok(())
        } else {
            Err(ModelError::MissingItem(item.clone()))
        }
    }

    fn validate_measurements<'a>(
        &self,
        rows: &'a [DesktopPlacement],
    ) -> Result<BTreeSet<&'a ItemId>, ModelError> {
        let mut moving = BTreeSet::new();
        for row in rows {
            self.require(&row.item)?;
            if !row.pixels.valid() || !moving.insert(&row.item) {
                return Err(ModelError::InvalidPlacement);
            }
        }
        Ok(moving)
    }
}

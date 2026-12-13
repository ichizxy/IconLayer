//! Logical desktop organization. Nothing here opens, changes, or moves files.
//! Catalogue identities are supplied by the host, never by a paint or hit-test.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::PathBuf,
};
mod dock;
pub use dock::{ContainerForm, ContainerTile, DockEdge, DockSettings, TileKey};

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
    #[serde(default)]
    pub background: BoxBackground,
    /// Ordered ownership, never a second copy of the project.
    pub members: Vec<ItemId>,
    #[serde(default)]
    pub form: ContainerForm,
    #[serde(default)]
    pub dock_settings: DockSettings,
    #[serde(default)]
    pub tiles: Vec<ContainerTile>,
    #[serde(default = "box_home")]
    pub has_box_home: bool,
    #[serde(default)]
    hidden_in_dock: BTreeSet<ItemId>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxBackground {
    #[default]
    Opaque,
    Translucent,
    Transparent,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopPlacementMode {
    #[default]
    Grid,
    Free,
}

/// A workspace-relative measured point. Its recorded DPI preserves pixels
/// at the original scale while retaining a logical position on other DPIs.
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
            && (-32768..32768).contains(&self.x)
            && (-32768..32768).contains(&self.y)
    }
    fn logical(self) -> Position {
        let dip = |v: i32| {
            ((i64::from(v).max(0) * 96 + i64::from(self.dpi) / 2) / i64::from(self.dpi)) as i32
        };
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
pub struct BoxSelectionItem {
    pub item: ItemId,
    pub reference_from: Option<BoxId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: CatalogItem,
    pub home: Home,
    /// Preferred loose position, kept when the project enters a box.
    pub position: Option<Position>,
    pub desktop_pixels: Option<DesktopPixels>,
    /// Application artwork only; None uses the host's normal icon.
    pub icon_override: Option<PathBuf>,
    pub external_reference: bool,
    /// Imported solely as a pin; never projected as a new loose icon.
    pub reference_only: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub revision: u64,
    pub desktop_placement_mode: DesktopPlacementMode,
    pub desktop_stack: Vec<ItemId>,
    pub desktop_grid_stack: BTreeSet<ItemId>,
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
    AddDock {
        title: String,
        bounds: Bounds,
        #[serde(default)]
        settings: DockSettings,
    },
    SetContainerForm {
        id: BoxId,
        form: ContainerForm,
        #[serde(default)]
        first_box_bounds: Option<Bounds>,
    },
    SetDockSettings {
        id: BoxId,
        settings: DockSettings,
    },
    PinItems {
        id: BoxId,
        items: Vec<ItemId>,
        #[serde(default)]
        sources: Vec<ExternalSource>,
        #[serde(default)]
        before: Option<TileKey>,
    },
    UnpinItem {
        id: BoxId,
        item: ItemId,
    },
    AddSeparator {
        id: BoxId,
        #[serde(default)]
        before: Option<TileKey>,
    },
    RemoveSeparator {
        id: BoxId,
        separator: u64,
    },
    MoveContainerTile {
        id: BoxId,
        key: TileKey,
        #[serde(default)]
        before: Option<TileKey>,
    },
    RenameBox {
        id: BoxId,
        title: String,
    },
    SetBoxBounds {
        id: BoxId,
        bounds: Bounds,
    },
    SetBoxBackground {
        id: BoxId,
        background: BoxBackground,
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
    SetDesktopPlacementMode {
        mode: DesktopPlacementMode,
    },
    /// User or Agent requests the position of the first selected item.
    MoveDesktopItems {
        items: Vec<ItemId>,
        position: Position,
    },
    /// Complete world-space plan resolved by the Windows host. Includes any
    /// shifted neighbors in back-to-front order, followed by the dragged set.
    #[serde(skip_deserializing)]
    PlaceDesktopItems {
        items: Vec<DesktopPlacement>,
        grid_stack: BTreeSet<ItemId>,
    },
    PlaceBoxItems {
        id: BoxId,
        items: Vec<ItemId>,
        #[serde(default)]
        before: Option<TileKey>,
    },
    MoveBoxReference {
        from: BoxId,
        to: BoxId,
        item: ItemId,
        #[serde(default)]
        before: Option<TileKey>,
    },
    #[serde(skip_deserializing)]
    PlaceBoxSelection {
        id: BoxId,
        items: Vec<BoxSelectionItem>,
        before: Option<TileKey>,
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
    BoxSelectionPlaced {
        id: BoxId,
        items: Vec<BoxSelectionItem>,
    },
    DesktopPlacementModeChanged {
        mode: DesktopPlacementMode,
    },
    DockCreated {
        id: BoxId,
        title: String,
    },
    ContainerChanged {
        id: BoxId,
    },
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
    BoxReferenceMoved {
        item: ItemId,
        from: BoxId,
        to: BoxId,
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
    next_separator: u64,
    boxes: BTreeMap<BoxId, BoxView>,
    positions: BTreeMap<ItemId, Position>,
    #[serde(skip_serializing_if = "default_grid")]
    desktop_placement_mode: DesktopPlacementMode,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    desktop_pixels: BTreeMap<ItemId, DesktopPixels>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    desktop_stack: Vec<ItemId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    desktop_grid_stack: BTreeSet<ItemId>,
    icons: BTreeMap<ItemId, PathBuf>,
    dock: Vec<ItemId>,
    origin_witnesses: BTreeMap<ItemId, OriginWitness>,
    external: BTreeMap<ItemId, ExternalSource>,
    reference_only: BTreeSet<ItemId>,
}

fn default_grid(mode: &DesktopPlacementMode) -> bool {
    *mode == DesktopPlacementMode::Grid
}

impl LayoutState {
    /// Empty workspace with the host's initial mode and no editing history.
    pub fn empty_with_desktop_mode(desktop_placement_mode: DesktopPlacementMode) -> Self {
        Self {
            desktop_placement_mode,
            ..Self::default()
        }
    }

    pub fn external(&self) -> &BTreeMap<ItemId, ExternalSource> {
        &self.external
    }
    pub fn references_icon(&self, path: &std::path::Path) -> bool {
        self.icons.values().any(|icon| icon == path)
    }
    pub fn is_reference_only(&self, item: &ItemId) -> bool {
        self.reference_only.contains(item)
    }

    pub fn origin_witnesses(&self) -> &BTreeMap<ItemId, OriginWitness> {
        &self.origin_witnesses
    }

    fn uses(&self, item: &ItemId) -> bool {
        self.external.contains_key(item)
            || self.positions.contains_key(item)
            || self.icons.contains_key(item)
            || self.dock.contains(item)
            || self.boxes.values().any(|view| view.uses_tile(item))
    }
    fn validate(&self) -> Result<(), ModelError> {
        let mut members = BTreeSet::new();
        let mut separators = BTreeSet::new();
        for (id, view) in &self.boxes {
            title(&view.title)?;
            if *id != view.id
                || !view.bounds.is_valid()
                || !view.tiles_valid()
                || view.tiles.iter().any(|tile| matches!(tile, ContainerTile::Separator {id} if *id > self.next_separator || !separators.insert(id)))
                || view
                    .members
                    .iter()
                    .any(|item| item.0.is_empty() || !members.insert(item))
            {
                return Err(ModelError::InvalidLayout);
            }
        }
        if self.boxes.keys().any(|id| id.0 > self.next_box)
            || self
                .reference_only
                .iter()
                .any(|id| !self.external.contains_key(id) || members.contains(id))
            || self.dock.iter().collect::<BTreeSet<_>>().len() != self.dock.len()
            || self.dock.iter().any(|id| id.0.is_empty())
            || self
                .positions
                .iter()
                .any(|(id, position)| id.0.is_empty() || !valid_position(*position))
            || self.desktop_pixels.iter().any(|(id, pixels)| {
                !pixels.valid() || self.positions.get(id) != Some(&pixels.logical())
            })
            || self.desktop_stack.iter().collect::<BTreeSet<_>>().len() != self.desktop_stack.len()
            || self
                .desktop_stack
                .iter()
                .any(|id| !self.desktop_pixels.contains_key(id))
            || self
                .desktop_grid_stack
                .iter()
                .any(|id| !self.desktop_pixels.contains_key(id))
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
        if self.reference_only.remove(old) {
            self.reference_only.insert(new.clone());
        }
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
        for list in self
            .boxes
            .values_mut()
            .map(|view| &mut view.members)
            .chain([&mut self.dock, &mut self.desktop_stack])
        {
            for item in list {
                if item == old {
                    *item = new.clone();
                }
            }
        }
        for view in self.boxes.values_mut() {
            view.rekey_tiles(old, new);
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

fn box_home() -> bool {
    true
}

impl Organizer {
    pub fn from_catalog(items: impl IntoIterator<Item = CatalogItem>) -> Result<Self, ModelError> {
        Self::from_layout(items, LayoutState::default())
    }

    pub fn from_layout(
        items: impl IntoIterator<Item = CatalogItem>,
        mut layout: LayoutState,
    ) -> Result<Self, ModelError> {
        for view in layout.boxes.values_mut() {
            view.migrate_tiles();
        }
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
                layout.reference_only.remove(new);
                layout.positions.remove(new);
                layout.desktop_pixels.remove(new);
                layout.desktop_stack.retain(|item| item != new);
                layout.desktop_grid_stack.remove(new);
                layout.icons.remove(new);
                layout.dock.retain(|item| item != new);
                for view in layout.boxes.values_mut() {
                    view.purge_tile(new);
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

    /// Settle host-derived fallback cells as part of the pending placement.
    /// The fallback was already on screen before that placement, so undoing
    /// it restores the moved items without relocating these untouched rows.
    pub fn retain_placement_anchors(
        &mut self,
        anchors: &[(ItemId, Position)],
    ) -> Result<(), ModelError> {
        for (item, position) in anchors {
            self.require(item)?;
            if !valid_position(*position) {
                return Err(ModelError::InvalidPlacement);
            }
        }
        for (item, position) in anchors {
            for layout in self.undo.last_mut().into_iter().chain([&mut self.layout]) {
                if layout.home(item) == Home::Desktop && !layout.reference_only.contains(item) {
                    layout.positions.entry(item.clone()).or_insert(*position);
                }
            }
        }
        Ok(())
    }

    /// A Shell creation has an initial on-screen position, not a move from a
    /// previous seat. Record it without creating an undo step or changing home.
    pub fn remember_desktop_arrivals(&mut self, rows: &[DesktopPlacement]) -> Result<(), ModelError> {
        for row in rows {
            self.require(&row.item)?;
            if !row.pixels.valid() { return Err(ModelError::InvalidPlacement); }
        }
        for row in rows {
            let loose = |s: &LayoutState| s.home(&row.item) == Home::Desktop && !s.is_reference_only(&row.item);
            if !loose(&self.layout) { continue; }
            for state in self.undo.iter_mut().filter(|s| loose(s) && !s.positions.contains_key(&row.item))
                .chain([&mut self.layout])
            {
                state.positions.insert(row.item.clone(), row.pixels.logical());
                state.desktop_pixels.insert(row.item.clone(), row.pixels);
            }
        }
        Ok(())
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
    pub fn container_view(&self, id: BoxId) -> Option<&BoxView> {
        self.layout.boxes.get(&id)
    }
    pub fn containers(&self) -> impl Iterator<Item = &BoxView> {
        self.layout.boxes.values()
    }
    pub fn icon_override(&self, id: &ItemId) -> Option<&std::path::Path> {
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
            boxes: self.layout.boxes.values().cloned().collect(),
            items: self
                .catalogue
                .values()
                .map(|item| ItemView {
                    item: item.clone(),
                    home: self.layout.home(&item.id),
                    position: self.layout.positions.get(&item.id).copied(),
                    desktop_pixels: self.layout.desktop_pixels.get(&item.id).copied(),
                    icon_override: self.layout.icons.get(&item.id).cloned(),
                    external_reference: self.layout.external.contains_key(&item.id),
                    reference_only: self.layout.reference_only.contains(&item.id),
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
                next.next_separator = self.layout.next_separator;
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
            } else if let Some(Change::DesktopPlacementModeChanged { mode }) = change.as_ref() {
                for layout in &mut self.undo {
                    layout.desktop_placement_mode = *mode;
                }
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
            Command::AddDock {
                title,
                bounds,
                settings,
            } => {
                let id = BoxId(
                    next.next_box
                        .checked_add(1)
                        .ok_or(ModelError::RevisionLimit)?,
                );
                Self::create(next, id, title, bounds)?;
                let view = next.boxes.get_mut(&id).unwrap();
                view.form = ContainerForm::Dock;
                view.dock_settings = settings;
                view.has_box_home = false;
                Some(Change::DockCreated {
                    id,
                    title: view.title.clone(),
                })
            }
            Command::SetContainerForm {
                id,
                form,
                first_box_bounds,
            } => {
                let view = Self::container(next, id)?;
                if let Some(bounds) = first_box_bounds {
                    if view.has_box_home || form != ContainerForm::Box || !bounds.is_valid() {
                        return Err(ModelError::InvalidBounds);
                    }
                    view.bounds = bounds;
                }
                view.has_box_home |= form == ContainerForm::Box;
                view.form = form;
                (*next != self.layout).then_some(Change::ContainerChanged { id })
            }
            Command::SetDockSettings { id, settings } => {
                Self::container(next, id)?.dock_settings = settings;
                (*next != self.layout).then_some(Change::ContainerChanged { id })
            }
            Command::PinItems {
                id,
                items,
                sources,
                before,
            } => {
                self.validate_incoming(&items, &sources)?;
                for source in sources {
                    if !next.external.contains_key(&source.id)
                        && next.home(&source.id) == Home::Desktop
                    {
                        next.reference_only.insert(source.id.clone());
                    }
                    next.external.insert(source.id.clone(), source);
                }
                Self::container(next, id)?.pin(items, before)?;
                (*next != self.layout).then_some(Change::ContainerChanged { id })
            }
            Command::UnpinItem { id, item } => {
                Self::container(next, id)?.unpin(&item);
                (*next != self.layout).then_some(Change::ContainerChanged { id })
            }
            Command::AddSeparator { id, before } => {
                let separator = next
                    .next_separator
                    .checked_add(1)
                    .ok_or(ModelError::RevisionLimit)?;
                Self::container(next, id)?.add_separator(separator, before)?;
                next.next_separator = separator;
                Some(Change::ContainerChanged { id })
            }
            Command::RemoveSeparator { id, separator } => {
                Self::container(next, id)?.remove_separator(separator);
                (*next != self.layout).then_some(Change::ContainerChanged { id })
            }
            Command::MoveContainerTile { id, key, before } => {
                Self::container(next, id)?.move_tile(key, before)?;
                (*next != self.layout).then_some(Change::ContainerChanged { id })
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
                if view.form == ContainerForm::Dock {
                    return Err(ModelError::InvalidBounds);
                }
                (view.bounds != bounds).then(|| {
                    view.bounds = bounds;
                    Change::BoxReshaped { id, bounds }
                })
            }
            Command::SetBoxBackground { id, background } => {
                let view = Self::container(next, id)?;
                (view.background != background).then(|| {
                    view.background = background;
                    Change::ContainerChanged { id }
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
                (from != home || (home == Home::Desktop && next.reference_only.contains(&item)))
                    .then(|| {
                        for view in next.boxes.values_mut() {
                            view.remove_members(|id| *id == item);
                        }
                        if let Home::Box(id) = home {
                            next.boxes
                                .get_mut(&id)
                                .unwrap()
                                .move_members_here([item.clone()], None);
                        }
                        next.reference_only.remove(&item);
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
            } => self.place_items(next, items, home, before.map(|item| TileKey::Item { item }))?,
            Command::SetDesktopPlacementMode { mode } => {
                if next.desktop_placement_mode == mode {
                    None
                } else {
                    next.desktop_placement_mode = mode;
                    Some(Change::DesktopPlacementModeChanged { mode })
                }
            }
            Command::MoveDesktopItems { .. } => return Err(ModelError::InvalidPlacement),
            Command::PlaceDesktopItems { items, grid_stack } => {
                if items.iter().any(|row| !row.pixels.valid())
                    || grid_stack
                        .iter()
                        .any(|id| !items.iter().any(|row| &row.item == id))
                {
                    return Err(ModelError::InvalidPlacement);
                }
                self.place_items(
                    next,
                    items
                        .iter()
                        .map(|row| ItemPlacement {
                            item: row.item.clone(),
                            position: Some(row.pixels.logical()),
                        })
                        .collect(),
                    Home::Desktop,
                    None,
                )?;
                for row in &items {
                    next.desktop_pixels.insert(row.item.clone(), row.pixels);
                    next.desktop_stack.retain(|id| id != &row.item);
                    next.desktop_stack.push(row.item.clone());
                }
                next.desktop_grid_stack.extend(grid_stack);
                (*next != self.layout).then(|| Change::ItemsPlaced {
                    items: items.into_iter().map(|row| row.item).collect(),
                    home: Home::Desktop,
                })
            }
            Command::PlaceBoxItems { id, items, before } => self.place_items(
                next,
                items
                    .into_iter()
                    .map(|item| ItemPlacement {
                        item,
                        position: None,
                    })
                    .collect(),
                Home::Box(id),
                before,
            )?,
            Command::MoveBoxReference {
                from,
                to,
                item,
                before,
            } => {
                self.move_box_reference(next, from, to, &item, before)?;
                (*next != self.layout).then_some(Change::BoxReferenceMoved { item, from, to })
            }
            Command::PlaceBoxSelection { id, items, before } => {
                let keys: BTreeSet<_> = items.iter().map(|row| &row.item).collect();
                if keys.len() != items.len() || items.is_empty() {
                    return Err(ModelError::InvalidPlacement);
                }
                let owners: Vec<_> = items
                    .iter()
                    .filter(|row| row.reference_from.is_none())
                    .map(|row| ItemPlacement {
                        item: row.item.clone(),
                        position: None,
                    })
                    .collect();
                if !owners.is_empty() {
                    self.place_items(next, owners, Home::Box(id), before.clone())?;
                }
                // Apply the same global insertion anchor in picked order.
                // This places pins and owners in one transaction, not one
                // move (and one undo record) per displayed instance.
                for row in &items {
                    if let Some(from) = row.reference_from {
                        self.move_box_reference(next, from, id, &row.item, before.clone())?;
                    } else {
                        Self::container(next, id)?.move_tile(
                            TileKey::Item {
                                item: row.item.clone(),
                            },
                            before.clone(),
                        )?;
                    }
                }
                (*next != self.layout).then_some(Change::BoxSelectionPlaced { id, items })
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
                let moving = self.validate_incoming(&items, &sources)?;
                next.reference_only.retain(|item| !moving.contains(item));
                for source in sources {
                    next.external.insert(source.id.clone(), source);
                }
                // Preserve order of members already at this destination.
                let changes: Vec<_> = items.iter().filter(|id| next.home(id) != home).collect();
                for view in next.boxes.values_mut() {
                    view.remove_members(|id| changes.contains(&id));
                }
                if let Home::Box(box_id) = home {
                    next.boxes
                        .get_mut(&box_id)
                        .unwrap()
                        .move_members_here(changes.into_iter().cloned(), None);
                }
                (*next != self.layout).then_some(Change::ExternalAttached { items, home })
            }
            Command::ForgetExternal { item } => {
                if !next.external.contains_key(&item) {
                    return Err(ModelError::MissingItem(item));
                }
                for view in next.boxes.values_mut() {
                    view.remove_members(|id| *id == item);
                }
                next.positions.remove(&item);
                next.desktop_pixels.remove(&item);
                next.desktop_stack.retain(|id| id != &item);
                next.desktop_grid_stack.remove(&item);
                if next.boxes.values().any(|view| view.uses_tile(&item))
                    || next.dock.contains(&item)
                {
                    next.reference_only.insert(item.clone());
                } else {
                    next.external.remove(&item);
                    next.reference_only.remove(&item);
                }
                (*next != self.layout).then_some(Change::ExternalForgotten { item })
            }
            Command::Undo => unreachable!(),
        })
    }

    fn move_box_reference(
        &self,
        next: &mut LayoutState,
        from: BoxId,
        to: BoxId,
        item: &ItemId,
        before: Option<TileKey>,
    ) -> Result<(), ModelError> {
        self.require(item)?;
        Self::require_box(next, Home::Box(from))?;
        Self::require_box(next, Home::Box(to))?;
        if next.home(item) == Home::Box(from) || !next.boxes[&from].has_pin(item) {
            return Err(ModelError::InvalidPlacement);
        }
        let key = TileKey::Item { item: item.clone() };
        if from == to {
            Self::container(next, to)?.move_tile(key, before)?;
        } else {
            let destination = Self::container(next, to)?;
            destination.pin(vec![item.clone()], before.clone())?;
            if before.is_none() {
                destination.move_tile(key, None)?;
            }
            Self::container(next, from)?.unpin(item);
        }
        Ok(())
    }

    fn place_items(
        &self,
        next: &mut LayoutState,
        items: Vec<ItemPlacement>,
        home: Home,
        before: Option<TileKey>,
    ) -> Result<Option<Change>, ModelError> {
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
        if let Some(key) = &before
            && (!matches!(home, Home::Box(id) if next.boxes[&id].index(key).is_ok())
                || matches!(key, TileKey::Item { item } if moving.contains(item)))
        {
            return Err(ModelError::InvalidPlacement);
        }
        for view in next.boxes.values_mut() {
            if home != Home::Box(view.id) {
                view.remove_members(|id| moving.contains(id));
            }
        }
        next.reference_only.retain(|item| !moving.contains(item));
        if let Home::Box(id) = home {
            next.boxes
                .get_mut(&id)
                .unwrap()
                .move_members_here(items.iter().map(|row| row.item.clone()), before.as_ref());
        } else {
            for row in &items {
                if let Some(point) = row.position {
                    next.positions.insert(row.item.clone(), point);
                    next.desktop_pixels.remove(&row.item);
                    next.desktop_stack.retain(|id| id != &row.item);
                    next.desktop_grid_stack.remove(&row.item);
                }
            }
        }
        Ok((*next != self.layout).then(|| Change::ItemsPlaced {
            items: items.into_iter().map(|row| row.item).collect(),
            home,
        }))
    }

    fn require(&self, item: &ItemId) -> Result<(), ModelError> {
        self.catalogue
            .contains_key(item)
            .then_some(())
            .ok_or_else(|| ModelError::MissingItem(item.clone()))
    }

    fn require_box(layout: &LayoutState, home: Home) -> Result<(), ModelError> {
        if let Home::Box(id) = home {
            if layout
                .boxes
                .get(&id)
                .ok_or(ModelError::MissingBox(id))?
                .form
                != ContainerForm::Box
            {
                return Err(ModelError::InvalidPlacement);
            }
        }
        Ok(())
    }

    fn container(layout: &mut LayoutState, id: BoxId) -> Result<&mut BoxView, ModelError> {
        layout.boxes.get_mut(&id).ok_or(ModelError::MissingBox(id))
    }

    fn validate_incoming<'a>(
        &self,
        items: &'a [ItemId],
        sources: &[ExternalSource],
    ) -> Result<BTreeSet<&'a ItemId>, ModelError> {
        let moving: BTreeSet<_> = items.iter().collect();
        let mut seen = BTreeSet::new();
        if moving.len() != items.len() {
            return Err(ModelError::InvalidPlacement);
        }
        for id in items {
            self.require(id)?;
        }
        for source in sources {
            if !moving.contains(&source.id)
                || !seen.insert(&source.id)
                || self
                    .catalogue
                    .get(&source.id)
                    .is_none_or(|item| item.source != source.source)
            {
                return Err(ModelError::InvalidPlacement);
            }
        }
        Ok(moving)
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
                background: BoxBackground::default(),
                members: Vec::new(),
                form: ContainerForm::Box,
                dock_settings: DockSettings::default(),
                tiles: Vec::new(),
                hidden_in_dock: BTreeSet::new(),
                has_box_home: true,
            },
        );
        layout.next_box = layout.next_box.max(id.0);
        Ok(Change::BoxCreated { id, title })
    }
}

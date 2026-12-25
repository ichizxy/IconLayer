//! Ordered, logical containers. No operation here moves a file or alters Explorer.
//! Edit a clone for previews/undo, then publish it only after a successful save.
//! Rebuild Bindings on membership changes and refresh on a new Shell listing.
use crate::{
    AppResult,
    model::{ObjectKey, Sort},
};
use std::collections::BTreeSet;

mod binding;
pub mod codec;
pub mod collect;
mod commands;
pub mod edit;
pub mod form;
mod journal;
mod order;
pub mod placement;
pub use journal::{Command, History, Journal};
#[cfg(test)]
mod tests;
pub use binding::{Bindings, Checkpoint};

const MAX_PANELS: usize = 128;
const MAX_TABS: usize = 1024;
/// Character limit after trimming. Native edit buffers count UTF-16 units instead.
pub const MAX_TAB_NAME_CHARS: usize = 64;

pub type PanelId = u64;
pub type TabId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Grid,
    List,
    Dock,
    Columns,
    Details,
}

impl Layout {
    pub fn list(self) -> bool {
        matches!(self, Self::List | Self::Columns | Self::Details)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Free,
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Glass,
    Mist,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    Classic,
    Pill,
    Minimal,
    None,
}

/// The order also defines the stable on-disk bit positions.
pub const DETAIL_FIELDS: [(Sort, &str); 5] = [
    (Sort::Name, "名称"),
    (Sort::Modified, "修改日期"),
    (Sort::Type, "类型"),
    (Sort::Extension, "扩展名"),
    (Sort::Size, "大小"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailColumns(u8);

impl DetailColumns {
    pub const ALL: Self = Self((1 << DETAIL_FIELDS.len()) - 1);

    fn bit(field: Sort) -> u8 {
        1 << DETAIL_FIELDS
            .iter()
            .position(|&(s, _)| s == field.default_order())
            .unwrap()
    }

    pub fn shows(self, field: Sort) -> bool {
        self.0 & Self::bit(field) != 0
    }

    pub fn toggled(self, field: Sort) -> Option<Self> {
        let mask = self.0 ^ Self::bit(field);
        (mask != 0).then_some(Self(mask))
    }
}

/// All sizes are DIPs. RGB colors use 0xRRGGBB, independent of transparency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub layout: Layout,
    pub edge: Edge,
    pub material: Material,
    pub header: Header,
    pub dark: bool,
    pub tint: u32,
    pub accent: u32,
    /// 0 is opaque, 100 hides all chrome (not icons or text).
    pub transparency: i32,
    pub header_height: i32,
    pub icon_size: i32,
    /// Inline labels and hover-only labels are mutually exclusive.
    pub labels: bool,
    pub hover_labels: bool,
    pub hide_heading: bool,
    pub columns: DetailColumns,
    /// Placement dimensions are upper bounds rather than fixed dimensions.
    pub fit_content: bool,
    pub font_size: i32,
    pub gap: i32,
    pub radius: i32,
    pub border: i32,
    /// Additional hover scale in percent.
    pub zoom: i32,
    /// Structural transitions. Zero disables these and their inherited timings.
    pub duration_ms: i32,
    pub auto_collapse: bool,
    pub delay_ms: i32,
    /// Zero radius and negative lift/times follow the current theme or host.
    pub lens_radius: i32,
    pub lens_lift: i32,
    pub wheel_distance: i32,
    pub scroll_ms: i32,
    /// Auto-scroll while dragging, in rows per second. Zero disables it.
    pub edge_speed: i32,
    pub hover_ms: i32,
}

impl Style {
    pub fn new(layout: Layout) -> Self {
        let dock = layout == Layout::Dock;
        Self {
            layout,
            edge: if dock { Edge::Bottom } else { Edge::Free },
            material: Material::Glass,
            header: if dock { Header::None } else { Header::Pill },
            dark: false,
            tint: 0xe9f2ff,
            accent: 0x326be8,
            transparency: if dock { 22 } else { 16 },
            header_height: 36,
            icon_size: if dock { 48 } else { 40 },
            labels: !dock,
            hover_labels: dock,
            hide_heading: false,
            columns: DetailColumns::ALL,
            fit_content: dock,
            font_size: 12,
            gap: 10,
            radius: if dock { 28 } else { 20 },
            border: 1,
            zoom: if dock { 40 } else { 8 },
            duration_ms: 200,
            auto_collapse: false,
            delay_ms: 650,
            lens_radius: 0,
            lens_lift: -1,
            wheel_distance: 44,
            scroll_ms: -1,
            edge_speed: 4,
            hover_ms: -1,
        }
    }

    fn valid(self) -> bool {
        use edit::NumberField::*;
        !(self.labels && self.hover_labels)
            && edit::ColorField::valid(self.tint)
            && edit::ColorField::valid(self.accent)
            && Transparency.accepts(self.transparency)
            && HeaderHeight.accepts(self.header_height)
            && IconSize.accepts(self.icon_size)
            && FontSize.accepts(self.font_size)
            && Gap.accepts(self.gap)
            && Radius.accepts(self.radius)
            && Border.accepts(self.border)
            && Zoom.accepts(self.zoom)
            && DurationMs.accepts(self.duration_ms)
            && DelayMs.accepts(self.delay_ms)
            && LensRadius.accepts(self.lens_radius)
            && LensLift.accepts(self.lens_lift)
            && WheelDistance.accepts(self.wheel_distance)
            && ScrollMs.accepts(self.scroll_ms)
            && EdgeSpeed.accepts(self.edge_speed)
            && HoverMs.accepts(self.hover_ms)
    }
}

impl Default for Style {
    fn default() -> Self {
        Self::new(Layout::Grid)
    }
}

/// Relative to the preferred monitor's work area, in 96-DPI units. A fallback
/// projection (e.g. unplugging that monitor) must not overwrite this position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub screen: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Placement {
    fn valid(&self) -> bool {
        use edit::NumberField::*;
        !self.screen.is_empty()
            && self.screen.len() <= 4096
            && !self.screen.contains('\0')
            && X.accepts(self.x)
            && Y.accepts(self.y)
            && Width.accepts(self.width)
            && Height.accepts(self.height)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub path: String,
    pub identity: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Browse {
    pub root: Option<Folder>,
    pub external: bool,
    pub confined: bool,
    pub read_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub browse: Browse,
    /// DIPs in DETAIL_FIELDS order. Zero keeps the automatic width.
    pub widths: [u16; 5],
    pub id: TabId,
    pub name: String,
    pub sort: Option<crate::model::Sort>,
    /// Allocated when a rule first targets this page. A reused numeric ID is not proof.
    pub binding: u128,
    members: Vec<ObjectKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub id: PanelId,
    pub tabs: Vec<Tab>,
    pub active: TabId,
    pub placement: Placement,
    pub style: Style,
    pub locked: bool,
    pub collapsed: bool,
    // A manual placement can have a different reference to its neighbours.
    pub(crate) anchor: placement::Anchor,
    // Grid and list share one box; Dock remembers a separate presentation.
    alternate: Option<(Placement, Style, placement::Anchor)>,
}

impl Panel {
    pub fn active_tab(&self) -> &Tab {
        self.tabs
            .iter()
            .find(|t| t.id == self.active)
            .expect("validated active tab")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Workspace {
    /// Paint in this order; the last panel is on top.
    pub panels: Vec<Panel>,
    last_id: u64,
    peers: BTreeSet<ObjectKey>,
    exempt: BTreeSet<Vec<u8>>,
    display: placement::Displays,
}

// Undo, previews and revision tracking compare user choices. Learning the
// missing work area of an old record is not a command or a reason to save.
impl PartialEq for Workspace {
    fn eq(&self, other: &Self) -> bool {
        self.panels == other.panels
            && self.last_id == other.last_id
            && self.peers == other.peers
            && self.exempt == other.exempt
    }
}

impl Eq for Workspace {}

impl Workspace {
    pub fn panel(&self, id: PanelId) -> Option<&Panel> {
        self.panels.iter().find(|p| p.id == id)
    }

    pub fn panel_mut(&mut self, id: PanelId) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|p| p.id == id)
    }
}

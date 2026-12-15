//! Ordered, logical containers. No operation here moves a file or alters Explorer.
//! Edit a clone for previews/undo, then publish it only after a successful save.
//! Rebuild Bindings on membership changes and refresh on a new Shell listing.
use crate::{AppResult, model::ObjectKey};
use std::collections::BTreeSet;

mod binding;
mod codec;
mod commands;
mod store;
#[cfg(test)]
mod tests;
pub(crate) use binding::{Bindings, Checkpoint};
pub(crate) use store::Store;

const MAX_PANELS: usize = 128;
const MAX_TABS: usize = 1024;

pub(crate) type PanelId = u64;
pub(crate) type TabId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Grid,
    List,
    Dock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Free,
    Top,
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub(crate) fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Material {
    Glass,
    Mist,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Header {
    Classic,
    Pill,
    Minimal,
    None,
}

/// All sizes are DIPs. RGB colors use 0xRRGGBB, independent of transparency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Style {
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
    pub labels: bool,
    pub font_size: i32,
    pub gap: i32,
    pub radius: i32,
    pub border: i32,
    /// Additional hover scale in percent.
    pub zoom: i32,
    /// Zero disables animation.
    pub duration_ms: i32,
    pub auto_collapse: bool,
    pub delay_ms: i32,
}

impl Style {
    pub(crate) fn new(layout: Layout) -> Self {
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
            font_size: 12,
            gap: 10,
            radius: if dock { 28 } else { 20 },
            border: 1,
            zoom: if dock { 28 } else { 8 },
            duration_ms: 200,
            auto_collapse: false,
            delay_ms: 650,
        }
    }

    fn valid(self) -> bool {
        self.tint <= 0xffffff
            && self.accent <= 0xffffff
            && (0..=100).contains(&self.transparency)
            && (24..=64).contains(&self.header_height)
            && (16..=96).contains(&self.icon_size)
            && (9..=24).contains(&self.font_size)
            && (0..=32).contains(&self.gap)
            && (0..=48).contains(&self.radius)
            && (0..=4).contains(&self.border)
            && (0..=80).contains(&self.zoom)
            && (0..=600).contains(&self.duration_ms)
            && (0..=5000).contains(&self.delay_ms)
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
pub(crate) struct Placement {
    pub screen: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Placement {
    fn valid(&self) -> bool {
        !self.screen.is_empty()
            && self.screen.len() <= 4096
            && !self.screen.contains('\0')
            && self.x.unsigned_abs() <= 1_000_000
            && self.y.unsigned_abs() <= 1_000_000
            && (1..=65_535).contains(&self.width)
            && (1..=65_535).contains(&self.height)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tab {
    pub id: TabId,
    pub name: String,
    members: Vec<ObjectKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Panel {
    pub id: PanelId,
    pub tabs: Vec<Tab>,
    pub active: TabId,
    pub placement: Placement,
    pub style: Style,
    pub locked: bool,
    pub collapsed: bool,
    // Grid and list share one box; Dock remembers a separate presentation.
    alternate: Option<(Placement, Style)>,
}

impl Panel {
    pub(crate) fn active_tab(&self) -> &Tab {
        self.tabs
            .iter()
            .find(|t| t.id == self.active)
            .expect("validated active tab")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Workspace {
    /// Paint in this order; the last panel is on top.
    pub panels: Vec<Panel>,
    last_id: u64,
    peers: BTreeSet<ObjectKey>,
}

impl Workspace {
    pub(crate) fn panel(&self, id: PanelId) -> Option<&Panel> {
        self.panels.iter().find(|p| p.id == id)
    }

    pub(crate) fn panel_mut(&mut self, id: PanelId) -> Option<&mut Panel> {
        self.panels.iter_mut().find(|p| p.id == id)
    }
}

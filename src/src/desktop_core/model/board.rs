//! Physical projections shared by hit testing, painting and accessibility.
//! A slot references the current LayoutItem index, never a visual position.
use super::{LayoutItem, Point, Rect, Sort};
use crate::{
    AppResult,
    screens::Monitor,
    shelf::{Bindings, Edge, Header, Layout, Panel, PanelId, Placement, Style, TabId, Workspace},
};
use std::{collections::HashMap, time::Duration};
use ui_core::Design;

mod details;
pub use details::Details;
mod geometry;
mod gesture;
mod liquid;
mod motion;
mod projection;
mod scroll;
pub use scroll::WheelSteps;
use scroll::{Offset, Track};

use gesture::Press;
use liquid::Release;
pub use liquid::{Contact, Transfer};
use motion::Motion;

/// Paint back to front, then the drop hint and any desktop drag ghosts.
/// All rectangles are global physical pixels, exclusive right/bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelFrame {
    pub id: PanelId,
    pub design: Design,
    pub active: TabId,
    pub sort: Option<Sort>,
    pub widths: [u16; 5],
    pub resizing_column: Option<Sort>,
    pan: i32,
    nav_height: i32,
    pub name: String,
    pub dpi: u32,
    pub style: Style,
    pub locked: bool,
    pub collapsed: bool,
    pub bounds: Rect,
    pub radius: i32,
    /// Drag / merge strip, present even with the title hidden.
    pub grip: Rect,
    pub title: Option<Rect>,
    pub fold: Option<Rect>,
    pub more: Option<Rect>,
    pub tabs: Vec<TabFrame>,
    /// Animated active-tab background or underline.
    pub indicator: Option<Rect>,
    pub content: Rect,
    pub slots: Vec<Slot>,
    /// Thumb; vertical except in a horizontal Dock.
    pub scroll: Option<Rect>,
    track: Track,
    pub total: usize,
    pub hot: Option<Part>,
    /// 0..=255, for hover affordances, not panel transparency.
    pub heat: u8,
    pub paint: TransitionPaint,
}

/// Outgoing pixels never join hit testing, drag targets or accessibility.
/// At most one previous viewport, even when cycling rapidly across pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransitionPaint {
    /// Wheel or edge-scroll owns the viewport; no lens or name bubble.
    pub scrolling: bool,
    /// A captured surface joining its new tab. Never a live second panel.
    pub transfer: Option<Transfer>,
    /// Magnification footprint and strength, never an extra hit target.
    pub lens: Option<(Rect, u8)>,
    /// Detached pill is still giving way to a full header.
    pub bud: bool,
    /// Physical left face of a page turn. Survives a swap of live/retired slots.
    pub turn_left: Option<TabId>,
    pub slots: Vec<Slot>,
    /// The island's live miniature strip is artwork, not a file viewport.
    pub peek: Vec<Slot>,
    pub tabs: Vec<TabFrame>,
    pub indicator: Option<Rect>,
    pub title: Option<Rect>,
    pub empty: u8,
    /// 0 = expanded, 255 = capsule. Independent of the semantic fold state.
    pub closed: u8,
}

impl TransitionPaint {
    const STRIP_END: u32 = 96;

    /// Clear neighbouring titles before the active name crosses the strip.
    pub fn strip_alpha(&self) -> u32 {
        Self::STRIP_END.saturating_sub(self.closed.into()) * 255 / Self::STRIP_END
    }

    pub fn strip_interactive(&self) -> bool {
        self.strip_alpha() >= u32::from(INTERACTIVE_ALPHA)
    }

    pub fn bud_alpha(&self) -> u32 {
        u32::from(self.closed.saturating_sub(INTERACTIVE_ALPHA)) * 255
            / u32::from(u8::MAX - INTERACTIVE_ALPHA)
    }

    pub fn title_progress(&self) -> u32 {
        u32::from(self.closed).saturating_sub(Self::STRIP_END) * 255 / (255 - Self::STRIP_END)
    }
}

impl PanelFrame {
    pub fn artwork(&self) -> impl Iterator<Item = &Slot> {
        self.paint
            .slots
            .iter()
            .chain(&self.paint.peek)
            .chain(&self.slots)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabFrame {
    pub id: TabId,
    pub index: usize,
    pub bounds: Rect,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub id: usize,
    pub panel: PanelId,
    pub tab: TabId,
    /// Zero-based index in the full bound tab, before viewport cropping.
    pub index: usize,
    pub dpi: u32,
    /// Stable Shell cache key. Never use the animated width as the key.
    pub image_size: i32,
    pub bounds: Rect,
    pub icon: Rect,
    pub label: Option<Rect>,
    pub alpha: u8,
    /// Distance from the Dock focus in half-cell steps. Equally sized
    /// neighbouring icons can tie after rounding a broad lens to pixels.
    lens_rank: u32,
}

pub struct Target {
    pub bounds: Rect,
    pub anchor: Point,
}

const INTERACTIVE_ALPHA: u8 = u8::MAX.div_ceil(2);

impl Slot {
    /// An entering image stays in the paint stream, but isn't a file
    /// target (including keyboard/UIA) until it is at least half visible.
    pub fn interactive(&self) -> bool {
        self.alpha >= INTERACTIVE_ALPHA
    }

    fn artwork(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.icon).chain(self.label.and_then(|r| self.bounds.intersection(r)))
    }

    pub fn priority(&self) -> (u8, i32, std::cmp::Reverse<u32>, usize) {
        (
            self.alpha,
            geometry::w(self.icon),
            std::cmp::Reverse(self.lens_rank),
            self.index,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub panel: PanelId,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Item(usize),
    Tab(TabId),
    Column(Sort),
    Divider(Sort),
    Pan,
    Fold,
    More,
    Grip,
    Body,
    /// Each component is -1, 0 or 1.
    Resize {
        x: i32,
        y: i32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    More(PanelId),
    Sort(TabId, Sort),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Insertion {
    pub panel: PanelId,
    pub tab: TabId,
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    Merge,
    Reorder,
    Detach,
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    pub kind: HintKind,
    /// Outline or tint of the target (future panel for detach).
    pub bounds: Rect,
    /// Insertion stroke, or target tab to highlight.
    pub marker: Option<Rect>,
    /// A page being pulled from its strip. The source still owns the title.
    pub ghost: Option<(TabId, Rect)>,
}

#[derive(Clone, Default)]
pub struct Board {
    enabled: bool,
    design: Design,
    workspace: Workspace,
    bindings: Bindings,
    folder_sizes: std::sync::Arc<HashMap<usize, u64>>,
    size_hints: std::sync::Arc<HashMap<usize, u64>>,
    monitors: Vec<Monitor>,
    projected: HashMap<PanelId, projection::Projection>,
    revision: u64,
    animate: bool,
    frames: Vec<PanelFrame>,
    motion: HashMap<PanelId, Motion>,
    away: HashMap<PanelId, motion::FoldTimer>,
    offsets: HashMap<TabId, Offset>,
    pans: HashMap<TabId, i32>,
    visits: std::collections::BTreeSet<TabId>,
    glide: Option<scroll::Glide>,
    pointer: Option<Point>,
    press: Option<Press>,
    dropping: bool,
    edge_origin: Option<Insertion>,
    hint: Option<Hint>,
}

impl Board {
    pub(crate) fn initial_bounds(panel: &Panel, m: &Monitor, total: usize) -> Rect {
        geometry::bounds(panel, &panel.placement, m, false, total)
    }

    pub fn new(
        mut workspace: Workspace,
        items: &[LayoutItem],
        monitors: &[Monitor],
        animate: bool,
    ) -> Self {
        workspace.observe(monitors);
        let mut board = Self {
            enabled: true,
            // The Store owns the original record. Anchor confirmed renames
            // on our copy before the next listing can rename a second link.
            bindings: workspace.refresh(items),
            workspace,
            monitors: monitors.to_vec(),
            animate,
            ..Self::default()
        };
        board.project_placements();
        board.refresh(true);
        board
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn design(&self) -> Design {
        self.design
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn frames(&self) -> &[PanelFrame] {
        &self.frames
    }

    pub fn hint(&self) -> Option<&Hint> {
        self.hint.as_ref()
    }

    pub fn folder_size(&self, id: usize) -> Option<u64> {
        self.folder_sizes.get(&id).copied()
    }

    /// An older archive has no live notification coverage. Display its
    /// estimate separately, never as a size sort key or a verified fact.
    pub fn size_hint(&self, id: usize) -> Option<u64> {
        self.size_hints.get(&id).copied()
    }

    pub fn restore_size_hints(&mut self, hints: HashMap<usize, u64>) {
        self.size_hints = std::sync::Arc::new(hints);
    }

    pub fn page_items(&self, tab: TabId) -> &[usize] {
        self.bindings.indices(tab)
    }

    pub(super) fn clear_sizes(&mut self) {
        self.folder_sizes = Default::default();
        self.size_hints = Default::default();
    }

    pub(super) fn update_sizes(
        &mut self,
        items: &[LayoutItem],
        updates: &[(usize, Option<u64>)],
    ) -> bool {
        let sizes = std::sync::Arc::make_mut(&mut self.folder_sizes);
        for &(id, value) in updates {
            if !items.get(id).is_some_and(|i| i.kind == "1") {
                continue;
            }
            std::sync::Arc::make_mut(&mut self.size_hints).remove(&id);
            if let Some(n) = value {
                sizes.insert(id, n);
            } else {
                sizes.remove(&id);
            }
        }
        if self.bindings.sort_sizes(&self.workspace, items, sizes) {
            self.refresh(false);
            return true;
        }
        false
    }

    pub fn owner(&self, id: usize) -> Option<TabId> {
        self.bindings.owner(id)
    }

    fn live_slot(&self, id: usize) -> Option<(&PanelFrame, &Slot, &[PanelFrame])> {
        let owner = self.owner(id)?;
        let i = self
            .frames
            .iter()
            .position(|f| f.active == owner && !f.collapsed)?;
        let frame = &self.frames[i];
        let slot = frame.slots.iter().find(|s| s.id == id)?;
        Some((frame, slot, &self.frames[i + 1..]))
    }

    pub fn slot(&self, id: usize) -> Option<&Slot> {
        self.live_slot(id).map(|(_, slot, _)| slot)
    }

    /// Keyboard, accessibility and context menus use the same live viewport.
    /// Keep the unclipped slot for image sampling, drag offsets and F2.
    pub fn target(&self, id: usize) -> Option<Target> {
        let (panel, slot, above) = self.live_slot(id)?;
        if !slot.interactive() {
            return None;
        }
        panel.item_target(slot, above, self.motion.contains_key(&panel.id))
    }

    pub fn visible(&self, id: usize) -> bool {
        self.owner(id).is_none() || self.target(id).is_some()
    }

    /// A directory view owns a separate listing. Never expose the covered
    /// desktop members to hit tests, selection, or drag targets.
    pub fn visits(&mut self, tabs: std::collections::BTreeSet<TabId>) {
        if self.visits != tabs {
            self.visits = tabs;
            self.refresh(true);
        }
    }

    pub fn hit(&self, p: Point) -> Option<Hit> {
        self.frames.iter().rev().find_map(|frame| frame.hit(p))
    }

    pub fn exposed(&self, r: Rect) -> bool {
        geometry::exposed(r, &self.frames)
    }

    /// Settings previews and committed commands start at the pixels on screen.
    /// Only a *different listing* needs to throw away old slot identities.
    pub fn replace(&mut self, mut workspace: Workspace, items: &[LayoutItem]) {
        self.bindings = workspace.refresh(items);
        if !self.folder_sizes.is_empty() {
            self.bindings
                .sort_sizes(&workspace, items, &self.folder_sizes);
        }
        self.publish(workspace, None);
    }

    pub(super) fn restore_display(&mut self, saved: Workspace, items: &[LayoutItem]) {
        if self.enabled {
            self.restore_adjustments(&saved);
            self.workspace.restore_display(saved, items);
            self.revision = self.revision.wrapping_add(1);
            self.rebind(items);
        }
    }

    pub fn reserve_display_ids(&mut self, last: u64) {
        self.workspace.reserve_ids(last);
    }

    pub(super) fn rebind(&mut self, items: &[LayoutItem]) {
        if !self.enabled {
            return;
        }
        let old = self.workspace.clone();
        self.bindings = self.workspace.refresh(items);
        if !self.folder_sizes.is_empty() {
            self.bindings
                .sort_sizes(&self.workspace, items, &self.folder_sizes);
        }
        if old != self.workspace {
            self.revision = self.revision.wrapping_add(1);
        }
        self.reset_input();
        self.project_placements();
        self.refresh(true);
    }

    pub fn reflow(&mut self, monitors: &[Monitor]) {
        if self.change_displays(monitors).is_some() {
            self.project_placements();
            self.reset_input();
            self.refresh(true);
        }
    }

    pub fn set_motion(&mut self, animate: bool) {
        if self.animate != animate {
            self.animate = animate;
            if !animate {
                self.finish_scroll();
                self.refresh(true);
            }
        }
    }

    fn publish(&mut self, mut workspace: Workspace, release: Option<Release>) {
        self.glide = None;
        self.press = None;
        self.dropping = false;
        if self.workspace != workspace {
            self.revision = self.revision.wrapping_add(1);
            workspace.observe(&self.monitors);
            self.workspace = workspace;
            let present = |id: &TabId| {
                self.workspace
                    .panels
                    .iter()
                    .any(|f| f.tabs.iter().any(|t| t.id == *id))
            };
            self.offsets.retain(|id, _| present(id));
            self.pans.retain(|id, _| present(id));
        }
        self.project_placements();
        self.refresh_after(false, release);
    }

    fn reset_input(&mut self) {
        self.glide = None;
        self.pointer = None;
        self.press = None;
        self.dropping = false;
        self.hint = None;
    }
}

#[cfg(test)]
mod tests;

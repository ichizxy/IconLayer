//! Physical projections shared by hit testing, painting and accessibility.
//! A slot references the current LayoutItem index, never a visual position.
use super::{LayoutItem, Point, Rect};
use crate::{
    AppResult,
    screens::Monitor,
    shelf::{Bindings, Edge, Header, Layout, Panel, PanelId, Placement, Style, TabId, Workspace},
};
use std::{collections::HashMap, time::Duration};
use ui_core::Design;

mod geometry;
mod gesture;
mod liquid;
mod motion;

use gesture::Press;
use liquid::Release;
pub(crate) use liquid::{Contact, Transfer};
use motion::Motion;

/// Paint back to front, then the drop hint and any desktop drag ghosts.
/// All rectangles are global physical pixels, exclusive right/bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PanelFrame {
    pub id: PanelId,
    pub design: Design,
    pub active: TabId,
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
    pub total: usize,
    pub hot: Option<Part>,
    /// 0..=255, for hover affordances, not panel transparency.
    pub heat: u8,
    pub paint: TransitionPaint,
}

/// Outgoing pixels never join hit testing, drag targets or accessibility.
/// At most one previous viewport, even when cycling rapidly across pages.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TransitionPaint {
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
    pub(crate) fn strip_alpha(&self) -> u32 {
        Self::STRIP_END.saturating_sub(self.closed.into()) * 255 / Self::STRIP_END
    }

    pub(crate) fn title_progress(&self) -> u32 {
        u32::from(self.closed).saturating_sub(Self::STRIP_END) * 255 / (255 - Self::STRIP_END)
    }
}

impl PanelFrame {
    pub(crate) fn artwork(&self) -> impl Iterator<Item = &Slot> {
        self.paint
            .slots
            .iter()
            .chain(&self.paint.peek)
            .chain(&self.slots)
    }

    pub(crate) fn exposed(rect: Rect, above: &[Self]) -> bool {
        geometry::exposed(rect, above)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TabFrame {
    pub id: TabId,
    pub index: usize,
    pub bounds: Rect,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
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
}

impl Slot {
    /// An entering image stays in the paint stream, but isn't a file
    /// target (including keyboard/UIA) until it is at least half visible.
    fn interactive(&self) -> bool {
        self.alpha >= 128
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub panel: PanelId,
    pub part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Item(usize),
    Tab(TabId),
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
pub(crate) enum Intent {
    More(PanelId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Insertion {
    pub panel: PanelId,
    pub tab: TabId,
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintKind {
    Merge,
    Reorder,
    Detach,
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hint {
    pub kind: HintKind,
    /// Outline or tint of the target (future panel for detach).
    pub bounds: Rect,
    /// Insertion stroke, or target tab to highlight.
    pub marker: Option<Rect>,
    /// A page being pulled from its strip. The source still owns the title.
    pub ghost: Option<(TabId, Rect)>,
}

#[derive(Clone, Default)]
pub(crate) struct Board {
    enabled: bool,
    design: Design,
    workspace: Workspace,
    bindings: Bindings,
    monitors: Vec<Monitor>,
    revision: u64,
    animate: bool,
    frames: Vec<PanelFrame>,
    motion: HashMap<PanelId, Motion>,
    away: HashMap<PanelId, motion::FoldTimer>,
    offsets: HashMap<TabId, usize>,
    pointer: Option<Point>,
    press: Option<Press>,
    dropping: bool,
    hint: Option<Hint>,
}

impl Board {
    pub(crate) fn new(
        mut workspace: Workspace,
        items: &[LayoutItem],
        monitors: &[Monitor],
        animate: bool,
    ) -> Self {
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
        board.refresh(true);
        board
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(crate) fn design(&self) -> Design {
        self.design
    }

    pub(crate) fn workspace(&self) -> &Workspace {
        &self.workspace
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn frames(&self) -> &[PanelFrame] {
        &self.frames
    }

    pub(crate) fn hint(&self) -> Option<&Hint> {
        self.hint.as_ref()
    }

    pub(crate) fn owner(&self, id: usize) -> Option<TabId> {
        self.bindings.owner(id)
    }

    pub(crate) fn slot(&self, id: usize) -> Option<&Slot> {
        let owner = self.owner(id)?;
        self.frames
            .iter()
            .find(|f| f.active == owner && !f.collapsed)?
            .slots
            .iter()
            .find(|s| s.id == id)
    }

    /// A covered or scrolled-away object must not join a keyboard selection.
    /// Uncollected desktop items are left to the normal desktop selection rules.
    pub(crate) fn visible(&self, id: usize) -> bool {
        let Some(owner) = self.owner(id) else {
            return true;
        };
        let Some(i) = self
            .frames
            .iter()
            .position(|f| f.active == owner && !f.collapsed)
        else {
            return false;
        };
        let Some(s) = self.frames[i]
            .slots
            .iter()
            .find(|s| s.id == id && s.interactive())
        else {
            return false;
        };
        let above = &self.frames[i + 1..];
        geometry::exposed(s.icon, above)
            || s.label.is_some_and(|label| geometry::exposed(label, above))
    }

    pub(crate) fn hit(&self, p: Point) -> Option<Hit> {
        self.frames.iter().rev().find_map(|frame| frame.hit(p))
    }

    pub(crate) fn exposed(&self, r: Rect) -> bool {
        geometry::exposed(r, &self.frames)
    }

    /// Settings previews and committed commands start at the pixels on screen.
    /// Only a *different listing* needs to throw away old slot identities.
    pub(crate) fn replace(&mut self, mut workspace: Workspace, items: &[LayoutItem]) {
        self.bindings = workspace.refresh(items);
        self.publish(workspace, None);
    }

    pub(crate) fn rebind(&mut self, items: &[LayoutItem]) {
        if !self.enabled {
            return;
        }
        let old = self.workspace.clone();
        self.bindings = self.workspace.refresh(items);
        if old != self.workspace {
            self.revision = self.revision.wrapping_add(1);
        }
        self.reset_input();
        self.refresh(true);
    }

    pub(crate) fn reflow(&mut self, monitors: &[Monitor]) {
        if self.enabled && self.monitors != monitors {
            self.monitors = monitors.to_vec();
            self.reset_input();
            self.refresh(true);
        }
    }

    pub(crate) fn set_motion(&mut self, animate: bool) {
        if self.animate != animate {
            self.animate = animate;
            if !animate {
                self.refresh(true);
            }
        }
    }

    fn publish(&mut self, workspace: Workspace, release: Option<Release>) {
        self.press = None;
        self.dropping = false;
        if self.workspace != workspace {
            self.revision = self.revision.wrapping_add(1);
            self.workspace = workspace;
            self.offsets.retain(|id, _| {
                self.workspace
                    .panels
                    .iter()
                    .any(|f| f.tabs.iter().any(|t| t.id == *id))
            });
        }
        self.refresh_after(false, release);
    }

    fn reset_input(&mut self) {
        self.pointer = None;
        self.press = None;
        self.dropping = false;
        self.hint = None;
    }
}

#[cfg(test)]
mod tests;

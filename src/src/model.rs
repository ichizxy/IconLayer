//! Screen-space layout and input. All coordinates are physical pixels; item IDs
//! are indices into the same snapshot on every screen, not grid positions.
use crate::text::LabelFont;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

mod attachment;
#[cfg(test)]
mod attachment_tests;
pub(crate) mod board;
#[path = "model/layout.rs"]
mod layout;
#[path = "model/memory.rs"]
mod memory;
#[path = "model/scenarios.rs"]
mod scenarios;
#[path = "model/store.rs"]
mod store;
pub(crate) use layout::ReflowError;
use layout::{Cell, Grid, NativeGrid};
use memory::{History, Home, Pending};
pub use memory::{
    IconSize, LayoutAction, LayoutItem, LayoutRecord, ObjectKey, Sort, UnresolvedLeaf, View,
};
pub use scenarios::check_scenarios;
pub use store::LayoutStore;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// One Explorer snapshot in physical desktop pixels. Each entry is the
/// top-left of the icon image, not of its label or selection rectangle.
#[derive(Clone, Debug)]
pub(crate) struct NativeLayout {
    pub(crate) points: Vec<Option<Point>>,
    pub(crate) icon: i32,
    pub(crate) step: Point,
    pub(crate) grid: bool,
    pub(crate) auto: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn contains(self, p: Point) -> bool {
        (self.left..self.right).contains(&p.x) && (self.top..self.bottom).contains(&p.y)
    }

    fn overlaps(self, other: Self) -> bool {
        self.left.max(other.left) < self.right.min(other.right)
            && self.top.max(other.top) < self.bottom.min(other.bottom)
    }

    fn between(a: Point, b: Point) -> Self {
        Self {
            left: a.x.min(b.x),
            top: a.y.min(b.y),
            right: a.x.max(b.x),
            bottom: a.y.max(b.y),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub step_x: i32,
    pub step_y: i32,
    pub icon: i32,
    pub text_width: i32,
    pub font_px: i32,
}

fn px(dpi: u32, value: i32) -> i32 {
    ((i64::from(dpi) * i64::from(value) + 72) / 144) as i32
}

pub fn metrics(dpi: u32) -> Metrics {
    Metrics {
        step_x: px(dpi, 115),
        step_y: px(dpi, 150),
        icon: px(dpi, 72),
        text_width: px(dpi, 110),
        font_px: px(dpi, 18),
    }
}

#[derive(Clone, Debug)]
pub struct Screen {
    pub id: String,
    pub work: Rect,
    pub physical_dpi: u32,
    pub dpi: u32,
    pub line_px: i32,
    pub labels: Vec<Vec<String>>,
    pub checkboxes: bool,
}

impl Screen {
    pub(crate) fn compact_height(&self) -> i32 {
        let rows = self.labels.iter().map(Vec::len).max().unwrap_or(1).min(2);
        rows as i32 * self.line_px
    }
}

pub(crate) struct MeasuredLabels {
    pub line_px: i32,
    pub labels: Vec<Vec<String>>,
    pub titles: Vec<NativeTitle>,
}

/// ListView measures the expanded title width and the normal row count
/// independently. Neither is a property of the icon or its grid position.
#[derive(Clone, Copy)]
pub(crate) struct NativeTitle {
    pub width: i32,
    pub compact_lines: usize,
}

/// A lone selection is drawn last within its layer. Only a title that
/// actually unfolded owns the image pixels beneath its panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Layer {
    Cell,
    Front,
    Unfolded,
}

impl Layer {
    pub(crate) fn rank(
        self,
        id: usize,
        bounds: Rect,
        native_image: Option<Rect>,
        p: Point,
    ) -> Option<(bool, bool, Self, usize)> {
        let image = native_image.is_some_and(|r| r.contains(p));
        (image || bounds.contains(p)).then_some((self == Self::Unfolded, image, self, id))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub id: usize,
    pub dpi: u32,
    /// Shell image cache key. A moving ghost can temporarily draw this
    /// bitmap at an intermediate size while crossing a DPI boundary.
    pub(crate) image_size: i32,
    pub(crate) layer: Layer,
    pub bounds: Rect,
    pub icon: Rect,
    pub label: Rect,
    pub checkbox: Option<Rect>,
    pub line_px: i32,
    /// Always complete measured lines, including the last visible grapheme.
    pub lines: Vec<String>,
    /// Only the font-aware renderer can fit an ellipsis without splitting a cluster.
    pub clipped: bool,
    pub selected: bool,
    pub hot: bool,
    pub focused: bool,
    pub ghost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
    All,
    Escape,
}

type Selection = BTreeSet<usize>;

#[derive(Clone)]
enum Gesture {
    Item {
        id: usize,
        origin: Point,
        // Clicking a selected item collapses the group only on button-up.
        pending: Option<Selection>,
        // Pointer in physical desktop pixels, not the prospective grid cells.
        preview: Option<Point>,
        // Freeze actual positions on press, before a Dock can shrink or fold.
        slots: BTreeMap<usize, board::Slot>,
    },
    Band {
        origin: Point,
        base: Selection,
        focus: Option<usize>,
        mods: Mods,
        rect: Option<Rect>,
    },
}

#[derive(Clone, Default)]
pub struct Desktop {
    pub(crate) board: board::Board,
    grids: Vec<Grid>,
    label_font: LabelFont,
    hide_labels: bool,
    cells: Vec<Cell>,
    // Static placement only. Hover, selection and the unfolded panel are
    // resolved on top of this table, never cached with the measurements.
    compact_titles: OnceCell<Vec<layout::CompactTitle>>,
    view: View,
    native: Option<NativeGrid>,
    items: Vec<LayoutItem>,
    // LayoutItem.name is the case-folded search/sort key.
    display_names: OnceCell<Vec<String>>,
    homes: Vec<Option<Home>>,
    // Auto-sort re-packs after every rename. Only retry newly created
    // entries that needed a fallback, remapped like the selection.
    created_spills: BTreeSet<usize>,
    pending: Pending,
    // Preferred positions can conflict after a temporary capacity change.
    // Most recent explicit moves reserve their position first.
    priority: Vec<usize>,
    history: History,
    revision: u64,
    selected: Selection,
    arriving: Option<attachment::Arrival>,
    focus: Option<usize>,
    anchor: Option<usize>,
    hot: Option<usize>,
    // A bottom-row click may otherwise move the title above the icon,
    // leaving the second click (or even the first release) over empty space.
    pinned_title: Option<Rect>,
    // The focus can survive Escape, a relayout or a cancelled gesture.
    // A transient caption belongs to the interaction, not to saved focus.
    reading_focus: bool,
    // The caption actually painted on this model generation. A queued
    // pointer event can arrive before the next invalidation is painted.
    pub(crate) painted_caption: Option<(usize, Rect)>,
    gesture: Option<Gesture>,
    hide_preview: bool,
}

impl Desktop {
    pub(crate) fn listed_native(
        items: Vec<LayoutItem>,
        native: NativeLayout,
    ) -> Result<Self, String> {
        if native.points.len() != items.len() {
            return Err("原生图标坐标与项目清单不匹配".into());
        }
        if !(1..=4096).contains(&native.icon)
            || !(native.icon..=16384).contains(&native.step.x)
            || !(native.icon..=16384).contains(&native.step.y)
        {
            return Err("无效的原生图标尺寸或间距".into());
        }
        let view = View {
            grid: native.grid,
            auto: native.auto,
            ..View::default()
        };
        Ok(Self {
            native: Some(NativeGrid::new(native)),
            ..Self::listed(items, view)
        })
    }

    /// Carry the session's grid and preferred positions into the measurement
    /// pass. A rescan changes item IDs, not the user's current arrangement.
    pub(crate) fn relisted(
        &self,
        items: Vec<LayoutItem>,
        previous: &[Option<usize>],
    ) -> Result<Self, String> {
        if previous.len() != items.len() {
            return Err("snapshot identity count mismatch".into());
        }
        let mut next = Self::listed(items, self.view);
        next.label_font.clone_from(&self.label_font);
        next.hide_labels = self.hide_labels;
        if self.native.is_some() {
            next.native.clone_from(&self.native);
            next.homes = previous
                .iter()
                .map(|&old| self.homes.get(old?)?.clone())
                .collect();
        }
        Ok(next)
    }

    pub(crate) fn native_pixels(&self) -> bool {
        self.native.is_some()
    }

    pub(crate) fn label_font(&self) -> &LabelFont {
        &self.label_font
    }

    pub(crate) fn labels_visible(&self) -> bool {
        !self.hide_labels
    }

    pub(crate) fn native_title_width(&self) -> Option<i32> {
        self.native.as_ref().map(NativeGrid::title_width)
    }

    pub fn new(screens: Vec<Screen>) -> Result<Self, String> {
        let mut desktop = Self::default();
        desktop.reflow(screens)?;
        Ok(desktop)
    }

    fn expanded(&self) -> Option<usize> {
        if self.pinned_title.is_some() || self.native.is_some() && self.marquee().is_some() {
            return None;
        }
        if self.selected.len() == 1 {
            // A Ctrl+arrow move can put focus under the selected item's
            // expanded label. Give the focus rectangle its row back.
            self.selected
                .first()
                .copied()
                .filter(|&id| self.board.owner(id).is_none())
                .filter(|id| self.focus.is_none_or(|f| f == *id))
                // In a compressed grid a tall label would swallow entire
                // neighbouring icons. Keep its hit/UIA cell at normal depth.
                .filter(|&id| !self.compressed(id))
        } else {
            None
        }
    }

    pub(crate) fn screen(&self, id: usize) -> &Screen {
        if let Some(slot) = self.board.slot(id)
            && let Some(g) = self
                .grids
                .iter()
                .find(|g| g.screen.work.contains(slot.icon.middle()))
        {
            return &g.screen;
        }
        &self.grids[self.cells[id].screen].screen
    }

    fn compressed(&self, id: usize) -> bool {
        if self.board.owner(id).is_some() {
            return false;
        }
        let screen = self.screen(id);
        screen.dpi < screen.physical_dpi
    }

    pub(crate) fn caption(&self, focused: bool) -> Option<usize> {
        if self.hide_labels || !self.view.visible || self.hide_preview || self.dragging() {
            return None;
        }
        if self.gesture.is_some() {
            // A message pump can paint between button down and up. Keep
            // the pressed name in place until the drag threshold is crossed.
            let id = self.pressed()?;
            return self
                .painted_caption
                .filter(|(item, _)| *item == id)
                .map(|_| id);
        }
        self.hot
            .or(self.focus.filter(|_| focused && self.reading_focus))
            .filter(|&id| self.compressed(id))
    }

    pub(crate) fn dismiss_caption(&mut self) {
        self.reading_focus = false;
        self.leave();
    }

    pub(crate) fn caption_hit_area(&self) -> Option<(usize, Rect)> {
        self.painted_caption.filter(|&(id, _)| {
            !self.hide_labels
                && self.view.visible
                && !self.dragging()
                && !self.hide_preview
                && self.board.owner(id).is_none()
                && self.can_target(id)
        })
    }

    fn order(&self) -> impl DoubleEndedIterator<Item = usize> {
        let expanded = self.expanded();
        (0..self.cells.len())
            .filter(move |&i| Some(i) != expanded)
            .chain(expanded)
    }

    pub(crate) fn visible_indices(&self) -> Vec<usize> {
        if !self.view.visible {
            return Vec::new();
        }
        let mut ids: Vec<_> = self.targets().collect();
        ids.sort_unstable_by_key(|&i| self.reading_order(i));
        ids
    }

    pub(crate) fn icon_frame(&self, id: usize) -> Frame {
        if let Some(slot) = self.board.slot(id) {
            return self.slot_frame(slot);
        }
        let mut frame = self.frame(id, self.unfolded_panel());
        if self.board.owner(id).is_some() {
            // A dormant page has no physical target. Never hand an EDIT,
            // automation or drag caller the reserved desktop position.
            frame.bounds = Rect::default();
            frame.icon = Rect::default();
            frame.label = Rect::default();
            frame.checkbox = None;
            frame.lines.clear();
            frame.selected = false;
            frame.hot = false;
            frame.focused = false;
        }
        frame
    }

    pub fn frames(&self) -> Vec<Frame> {
        if !self.view.visible {
            return Vec::new();
        }
        let panel = self.unfolded_panel();
        let mut frames: Vec<_> = self
            .order()
            .filter(|&id| self.board.owner(id).is_none())
            .map(|i| self.frame(i, panel))
            .collect();
        for container in self.board.frames().iter().filter(|p| !p.collapsed) {
            frames.extend(container.slots.iter().map(|slot| self.slot_frame(slot)));
        }
        if !self.hide_preview
            && let Some(Gesture::Item {
                id,
                origin,
                preview: Some(p),
                ..
            }) = self.gesture
            && (!self.view.auto || self.held_slots().is_some() || self.board.hit(p).is_some())
        {
            self.drag_frames(&mut frames, id, origin, p);
        }
        frames
    }

    pub fn hit(&self, p: Point) -> Option<usize> {
        if !self.view.visible {
            return None;
        }
        if let Some(hit) = self.board.hit(p) {
            return match hit.part {
                board::Part::Item(id) if self.can_target(id) => Some(id),
                _ => None,
            };
        }
        if let Some((id, rect)) = self.caption_hit_area()
            && rect.contains(p)
        {
            return Some(id);
        }
        // Imported images can share a compact label area. Use the same
        // stack as the renderer and the provider, not UIA reading order.
        let panel = self.unfolded_panel();
        self.cells
            .iter()
            .enumerate()
            .filter(|&(id, _)| self.board.owner(id).is_none())
            .filter_map(|(id, &cell)| {
                let g = self.geometry(id, cell, panel);
                let rank = g
                    .layer
                    .rank(id, g.bounds, self.native_pixels().then_some(g.icon), p)?;
                self.exposed(g.icon, g.label).then_some(rank)
            })
            .max()
            .map(|(_, _, _, id)| id)
    }

    pub fn in_work_area(&self, p: Point) -> bool {
        self.grids.iter().any(|g| g.screen.work.contains(p))
    }

    pub fn selection(&self) -> impl Iterator<Item = usize> + '_ {
        self.selected
            .iter()
            .copied()
            .filter(|&id| self.view.visible && (self.dragging() || self.can_target(id)))
    }

    pub(crate) fn selection_anchor(&self) -> Option<usize> {
        self.anchor
            .filter(|&id| self.dragging() || self.can_target(id))
    }

    pub fn pressed(&self) -> Option<usize> {
        match self.gesture {
            Some(Gesture::Item { id, .. }) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn drag_origin(&self) -> Option<(usize, Point)> {
        match self.gesture {
            Some(Gesture::Item {
                id,
                origin,
                preview: Some(_),
                ..
            }) => Some((id, origin)),
            _ => None,
        }
    }

    pub fn context_point(&self) -> Option<Point> {
        if !self.view.visible {
            return None;
        }
        let focus = self.focus().filter(|id| self.selected.contains(id));
        focus
            .or_else(|| self.selection().next())
            .map(|id| self.projected_center(id))
    }

    /// Right-button drag must not collapse an existing multi-selection, or
    /// turn a checkbox into a left click. Blank clicks target the background.
    pub fn right_down(&mut self, p: Point) {
        self.arriving = None;
        let hit = self.hit(p).map(|id| (id, self.icon_frame(id).label));
        if self.gesture.is_some() {
            self.cancel();
        }
        self.hide_preview = false;
        self.hot = None;
        self.pinned_title = None;
        self.reading_focus = false;
        if !self.view.visible {
            return;
        }
        if let Some((id, label)) = hit {
            if !self.selected.contains(&id) {
                self.select(id, Mods::default());
            }
            self.focus = Some(id);
            self.pin_if_flipped(id, p, label);
            self.gesture = Some(Gesture::Item {
                id,
                origin: p,
                pending: None,
                preview: None,
                slots: self.pressed_slots(),
            });
        } else {
            self.selected.clear();
            self.focus = None;
            self.anchor = None;
        }
    }

    /// A single pointer gesture spans the entire drag loop. Leaving the
    /// surface hides the preview without losing its anchor or committing it.
    pub fn drop_feedback(&mut self, point: Option<Point>, internal: bool) {
        self.hide_preview = point.is_some() || internal;
        self.hot = None;
        if let Some(p) = point {
            let hit = self.hit(p);
            if internal
                && self.dragging()
                && (self.shelf_drag(p) || hit.is_none_or(|id| self.selected.contains(&id)))
            {
                self.move_to(p);
                self.hide_preview = false;
                return;
            } else if self.board.hit(p).is_none() {
                self.hot = hit;
            }
        }
        self.board.drop_feedback(None);
        self.sync_board();
    }

    pub fn leave(&mut self) {
        self.board.leave();
        self.hot = None;
        self.pinned_title = None;
        self.sync_board();
    }

    fn pin_if_flipped(&mut self, id: usize, point: Point, label: Rect) {
        if label.contains(point)
            && self.expanded() == Some(id)
            && !self
                .geometry(id, self.cells[id], None)
                .label
                .contains(point)
        {
            // Keep the real compact text under the pointer, not a second,
            // invisible rename target. Moving off it unfolds the full name.
            self.pinned_title = Some(label);
        }
    }

    pub fn cancel(&mut self) {
        self.hide_preview = false;
        if self.board.enabled() {
            self.board.cancel();
        }
        if let Some(Gesture::Band { base, focus, .. }) = self.gesture.take() {
            self.selected = base;
            self.focus = focus;
        }
        self.dismiss_caption();
    }

    pub fn dragging(&self) -> bool {
        self.drag_origin().is_some()
    }

    pub fn marquee(&self) -> Option<Rect> {
        match self.gesture {
            Some(Gesture::Band { rect, .. }) => rect,
            _ => None,
        }
    }

    fn range(&self, id: usize) -> Selection {
        // The desktop-style control spans the rectangle's opposite corners
        // in *column-major* order, including intervening columns in full.
        let a = self.projected_center(self.selection_anchor().or(self.focus()).unwrap_or(id));
        let b = self.projected_center(id);
        let span = (a.x.min(b.x), a.y.min(b.y))..=(a.x.max(b.x), a.y.max(b.y));
        self.targets()
            .filter(|&i| {
                let p = self.projected_center(i);
                span.contains(&(p.x, p.y))
            })
            .collect()
    }

    fn select(&mut self, id: usize, mods: Mods) {
        if mods.shift {
            let range = self.range(id);
            if mods.ctrl {
                self.selected.extend(range);
            } else {
                self.selected = range;
            }
            self.anchor.get_or_insert(self.focus.unwrap_or(id));
        } else {
            self.anchor = Some(id);
            if !mods.ctrl {
                self.selected.clear();
            }
            if !self.selected.insert(id) {
                self.selected.remove(&id);
            }
        }
        self.focus_item(id);
    }

    pub(crate) fn select_item(&mut self, id: usize) {
        if self.can_target(id) {
            self.select(id, Mods::default());
        }
    }

    pub(crate) fn focus_item(&mut self, id: usize) {
        if !self.can_target(id) {
            return;
        }
        self.arriving = None;
        self.pinned_title = None;
        self.focus = Some(id);
        self.reading_focus = true;
        if self.hot != Some(id)
            && (self.compressed(id) || self.hot.is_some_and(|hot| self.share_title(id, hot)))
        {
            self.leave();
        }
    }

    pub(crate) fn set_selected(&mut self, id: usize, selected: bool) {
        if !self.can_target(id) {
            return;
        }
        self.arriving = None;
        self.pinned_title = None;
        if selected {
            self.selected.insert(id);
            self.anchor.get_or_insert(id);
        } else {
            self.selected.remove(&id);
        }
    }

    pub fn down(&mut self, p: Point, mods: Mods) {
        if !self.view.visible {
            return;
        }
        self.arriving = None;
        self.hide_preview = false;
        if self.gesture.is_some() {
            self.cancel();
        }
        let Some(id) = self.hit(p) else {
            if self.board.hit(p).is_some() {
                return;
            }
            self.leave();
            let base = self.selected.clone();
            if !mods.ctrl && !mods.shift {
                self.selected.clear();
            }
            self.gesture = Some(Gesture::Band {
                origin: p,
                base,
                focus: self.focus,
                mods,
                rect: None,
            });
            return;
        };
        let frame = self.icon_frame(id);
        self.pinned_title = None;
        self.hot = Some(id);
        if frame.checkbox.is_some_and(|r| r.contains(p))
            && !self.caption_hit_area().is_some_and(|(_, r)| r.contains(p))
        {
            self.select(
                id,
                Mods {
                    ctrl: true,
                    shift: false,
                },
            );
            return;
        }
        let pending = if self.selected.contains(&id) && !mods.shift {
            self.focus_item(id);
            self.anchor = Some(id);
            if mods.ctrl {
                let mut next = self.selected.clone();
                next.remove(&id);
                Some(next)
            } else {
                Some(Selection::from([id]))
            }
        } else {
            self.select(id, mods);
            None
        };
        self.pin_if_flipped(id, p, frame.label);
        self.gesture = Some(Gesture::Item {
            id,
            origin: p,
            pending,
            preview: None,
            slots: self.pressed_slots(),
        });
    }

    pub fn move_to(&mut self, p: Point) {
        if !self.view.visible {
            return;
        }
        if self.pinned_title.is_some_and(|r| !r.contains(p)) {
            self.pinned_title = None;
        }
        let Some(mut gesture) = self.gesture.take() else {
            if self.board.enabled() {
                let over = self
                    .board
                    .frames()
                    .iter()
                    .any(|f| f.hot.is_some() || f.bounds.contains(p));
                self.board.move_to(p);
                if over {
                    self.sync_board();
                }
            }
            self.hot = self.hit(p);
            return;
        };
        self.hot = None;
        match &mut gesture {
            Gesture::Item {
                id,
                origin,
                preview,
                slots,
                ..
            } => {
                let dpi = slots
                    .get(id)
                    .map_or_else(|| self.screen(*id).dpi, |slot| slot.dpi);
                let threshold = px(dpi, 6).max(2) as u32;
                if preview.is_some()
                    || origin.x.abs_diff(p.x).max(origin.y.abs_diff(p.y)) >= threshold
                {
                    *preview = Some(p);
                    self.pinned_title = None;
                    // Moving across plain desktop must not relayout every
                    // container on every OLE DragOver.
                    self.board.drop_feedback(self.board.hit(p).map(|_| p));
                } else {
                    self.hot = Some(*id);
                }
            }
            Gesture::Band {
                origin,
                base,
                focus,
                mods,
                rect,
            } => {
                let band = Rect::between(*origin, p);
                if rect.is_some() || origin.x.abs_diff(p.x).max(origin.y.abs_diff(p.y)) >= 3 {
                    *rect = Some(band);
                    self.selected = self
                        .targets()
                        .filter(|&i| {
                            let center = self.projected_center(i);
                            let inside = band.contains(center)
                                && (self.board.frames().is_empty()
                                    || self
                                        .board
                                        .hit(center)
                                        .is_none_or(|hit| hit.part == board::Part::Item(i)));
                            if mods.ctrl {
                                inside ^ base.contains(&i)
                            } else {
                                inside || (mods.shift && base.contains(&i))
                            }
                        })
                        .collect();
                    if self.native.is_some() && !mods.ctrl && !mods.shift {
                        // Keep the pre-band focus if it is still selected.
                        // Otherwise mark the last selected desktop item in
                        // column order, without changing the Shift anchor yet.
                        self.focus = focus.filter(|id| self.selected.contains(id)).or_else(|| {
                            self.selected
                                .iter()
                                .copied()
                                .max_by_key(|&i| self.reading_order(i))
                        });
                    }
                }
            }
        }
        self.gesture = Some(gesture);
    }

    pub fn up(&mut self, p: Point) {
        self.hide_preview = false;
        self.move_to(p);
        if let Some((id, origin)) = self.drag_origin() {
            // Logical drops go through the host's transaction. Never move
            // hidden desktop reservations via the plain layout path.
            if self.held_slots().is_none() && self.board.hit(p).is_none() {
                self.commit_drag(self.drag_cells(id, origin, p));
            }
            self.board.drop_feedback(None);
        }
        match self.gesture.take() {
            Some(Gesture::Item {
                preview: Some(_), ..
            }) if self.focus.is_some_and(|id| self.compressed(id)) => {
                self.dismiss_caption();
                return;
            }
            Some(Gesture::Item {
                preview: None,
                pending: Some(next),
                ..
            }) => self.selected = next,
            Some(Gesture::Band { mods, rect, .. }) => {
                if self.native.is_none() || rect.is_none() || mods.ctrl || mods.shift {
                    self.focus = self
                        .selected
                        .iter()
                        .copied()
                        .min_by_key(|&i| self.reading_order(i));
                }
                self.anchor = self.focus;
                self.reading_focus = self.selected.len() == 1;
            }
            _ => {}
        }
        self.sync_board();
        self.hot = self.hit(p);
    }

    fn reading_order(&self, id: usize) -> (i32, i32, usize) {
        let p = self.projected_center(id);
        (p.x, p.y, id)
    }

    fn first(&self) -> Option<usize> {
        self.targets().min_by_key(|&i| self.reading_order(i))
    }

    /// Display labels may be identical. Start a new search just after
    /// focus, and keep the current match when the prefix gets longer.
    pub(crate) fn find_prefix(&mut self, text: &str, cycle: bool) -> bool {
        if self.gesture.is_some() || !self.view.visible || text.is_empty() {
            return false;
        }
        let current = self.focus.map(|id| self.reading_order(id));
        let found = self
            .items
            .iter()
            .enumerate()
            .filter(|(id, item)| item.name.starts_with(text) && self.can_target(*id))
            .map(|(id, _)| id)
            .min_by_key(|&id| {
                let key = self.reading_order(id);
                let wrap = current.is_some_and(|p| key < p || cycle && key == p);
                (wrap, key)
            });
        if let Some(id) = found {
            self.select_item(id);
        }
        found.is_some()
    }

    fn next(&self, key: Key) -> Option<usize> {
        if key == Key::End {
            return self.targets().max_by_key(|&i| self.reading_order(i));
        }
        if key == Key::Home || self.focus.is_none() {
            return self.first();
        }
        let current = self.focus?;
        let p = self.projected_center(current);
        self.targets()
            .filter_map(|i| {
                let q = self.projected_center(i);
                let (x, y) = (
                    i64::from(q.x) - i64::from(p.x),
                    i64::from(q.y) - i64::from(p.y),
                );
                let (forward, side) = match key {
                    Key::Up => (-y, x),
                    Key::Down => (y, x),
                    Key::Left => (-x, y),
                    Key::Right => (x, y),
                    _ => unreachable!(),
                };
                // With unsnapped icons a one-pixel wobble of the next row
                // must not steal a horizontal move toward a distant screen.
                (forward > 0).then_some((
                    forward < side.abs(),
                    forward + 2 * side.abs(),
                    side.abs(),
                    self.reading_order(i),
                    i,
                ))
            })
            .min()
            .map(|(_, _, _, _, i)| i)
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        if self.gesture.is_some() {
            if key == Key::Escape {
                self.cancel();
            }
            return;
        }
        if self.cells.is_empty() || !self.view.visible {
            return;
        }
        self.arriving = None;
        self.sync_board();
        self.pinned_title = None;
        match key {
            Key::All => {
                self.selected = self.targets().collect();
                self.focus = self.focus.or_else(|| self.first());
            }
            Key::Escape => {
                self.selected.clear();
                self.dismiss_caption();
            }
            Key::Space => {
                if let Some(id) = self.focus.or_else(|| self.first()) {
                    self.select(id, mods);
                }
            }
            _ => {
                if let Some(id) = self.next(key) {
                    if mods.ctrl && !mods.shift {
                        self.focus_item(id);
                    } else {
                        self.select(id, mods);
                    }
                }
            }
        }
    }
}

//! Desktop selection and pointer gestures in the host's physical coordinates.
//! The host owns input capture and commits actions. Previews never edit layout.
use std::collections::{BTreeMap, BTreeSet};

#[path = "input/drag.rs"]
mod drag;
use drag::Moving;

#[cfg(test)]
#[path = "input/tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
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

    pub(crate) fn intersection(self, other: Self) -> Option<Self> {
        let result = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (result.left < result.right && result.top < result.bottom).then_some(result)
    }

    pub(crate) fn translated(self, delta: Point) -> Self {
        Self {
            left: self.left + delta.x,
            top: self.top + delta.y,
            right: self.right + delta.x,
            bottom: self.bottom + delta.y,
        }
    }

    fn covering(a: Point, b: Point) -> Self {
        Self {
            left: a.x.min(b.x),
            top: a.y.min(b.y),
            right: a.x.max(b.x).saturating_add(1),
            bottom: a.y.max(b.y).saturating_add(1),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub id: usize,
    /// The painted image, without the extra hit padding of the list view.
    pub image: Rect,
    pub icon: Rect,
    pub label: Rect,
    pub expanded_label: Rect,
    pub label_ink: Rect,
    pub expanded_label_ink: Rect,
    pub cell: Point,
    pub folder: bool,
}

impl Item {
    pub fn label_at(&self, expanded: Option<usize>) -> Rect {
        if expanded == Some(self.id) {
            self.expanded_label
        } else {
            self.label
        }
    }

    pub(crate) fn painted_regions(&self, expanded: Option<usize>) -> [Rect; 2] {
        [self.image, self.label_at(expanded)]
    }

    pub(crate) fn label_ink_at(&self, expanded: Option<usize>) -> Rect {
        if expanded == Some(self.id) {
            self.expanded_label_ink
        } else {
            self.label_ink
        }
    }

    fn painted_at(&self, point: Point, expanded: Option<usize>) -> bool {
        self.painted_regions(expanded)
            .into_iter()
            .any(|rect| rect.contains(point))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// Entire interactive surface, including margins and incomplete cells.
    pub bounds: Rect,
    /// Top-left of the first complete slot, in the same coordinates as bounds.
    pub origin: Point,
    pub step: Point,
}

pub struct Layout<'a> {
    /// Stable IDs in paint order. Shift ranges follow the visible rows.
    pub items: &'a [Item],
    pub grid: Grid,
    /// A fixture Shell drop can use the list's padded hit area.
    pub padded_drop_targets: bool,
    pub layers: Option<&'a LayerMask>,
}

/// The fixed strata shared with the compositor. Box chrome and opaque
/// bodies cover desktop items; transparent bodies only cover where an
/// actual member or decoration is drawn. Chrome itself is not an item.
#[derive(Default)]
pub struct LayerMask {
    pub upper: BTreeSet<usize>,
    pub references: BTreeSet<usize>,
    pub desktop_stack: BTreeMap<usize, usize>,
    pub chrome: Vec<Rect>,
    pub lower_covers: Vec<Rect>,
    pub decoration_labels: Vec<Rect>,
}

impl Layout<'_> {
    fn is_reference(&self, id: usize) -> bool {
        self.layers
            .is_some_and(|layers| layers.references.contains(&id))
    }
    fn hit(
        &self,
        p: Point,
        raised: Option<usize>,
        include_padding: bool,
        accept: impl Fn(&Item) -> bool,
    ) -> Option<&Item> {
        if !self.grid.bounds.contains(p) {
            return None;
        }
        if self
            .layers
            .is_some_and(|layers| layers.chrome.iter().any(|r| r.contains(p)))
        {
            return None;
        }
        if let Some(item) = raised.and_then(|id| self.item(id))
            && item.expanded_label_ink.contains(p)
            && accept(item)
            && (item.expanded_label_ink != item.label_ink || self.suppresses_label(item, raised))
        {
            return Some(item);
        }
        let covered = self.covers(raised).any(|area| area.contains(p));
        let raised_in_order = raised.filter(|&id| {
            self.layers
                .is_none_or(|layers| layers.desktop_stack.is_empty() || layers.upper.contains(&id))
        });
        let top = raised_in_order.and_then(|id| self.item(id));
        let mut padding = None;
        for item in top.into_iter().chain(
            self.items
                .iter()
                .rev()
                .filter(|item| raised_in_order != Some(item.id)),
        ) {
            if !accept(item) || (covered && !self.is_upper(item.id)) {
                continue;
            }
            if item.image.contains(p)
                || (item.painted_at(p, raised) && !self.suppresses_label(item, raised))
            {
                return Some(item);
            }
            // Native free positions can put one item's padded hit rect over
            // another's visible pixels. Padding must not steal those clicks.
            if include_padding && padding.is_none() && item.icon.contains(p) {
                padding = Some(item);
            }
        }
        padding
    }

    fn is_upper(&self, id: usize) -> bool {
        self.layers.is_some_and(|layers| layers.upper.contains(&id))
    }

    fn above_on_desktop(&self, id: usize, below: usize) -> bool {
        !self.is_upper(id)
            && self.layers.is_some_and(|layers| {
                layers.desktop_stack.get(&id).copied().unwrap_or(0)
                    > layers.desktop_stack.get(&below).copied().unwrap_or(0)
            })
    }

    pub(crate) fn suppresses_label(&self, item: &Item, raised: Option<usize>) -> bool {
        let Some(layers) = self.layers else {
            return false;
        };
        if self.is_upper(item.id) {
            return false;
        }
        let label = item.label_ink_at(raised);
        layers
            .decoration_labels
            .iter()
            .copied()
            .chain(
                self.items
                    .iter()
                    .filter(|upper| self.is_upper(upper.id))
                    .map(|upper| upper.label_ink_at(raised)),
            )
            .chain(
                self.items
                    .iter()
                    .filter(|above| self.above_on_desktop(above.id, item.id))
                    .map(|above| above.label_ink_at(raised)),
            )
            .any(|upper| upper.intersection(label).is_some())
    }

    fn covers(&self, raised: Option<usize>) -> impl Iterator<Item = Rect> + '_ {
        let fixed = self
            .layers
            .into_iter()
            .flat_map(|layers| layers.chrome.iter().chain(&layers.lower_covers).copied());
        let items = self
            .items
            .iter()
            .filter(move |item| self.is_upper(item.id))
            .flat_map(move |item| item.painted_regions(raised));
        fixed.chain(items)
    }

    fn exposed_in(
        &self,
        item: &Item,
        selection: Rect,
        raised: Option<usize>,
        marquee: bool,
    ) -> bool {
        let image = if marquee && (self.layers.is_none() || self.is_upper(item.id)) {
            item.icon
        } else {
            item.image
        };
        [
            Some(image),
            (!self.suppresses_label(item, raised)).then_some(item.label_at(raised)),
        ]
        .into_iter()
        .flatten()
        .filter_map(|r| r.intersection(selection))
        .any(|r| {
            let Some(layers) = self.layers else {
                return true;
            };
            // Subtract only actual coverage. A partially exposed image
            // never selects from the side that is concealed by the box.
            let mut exposed = vec![r];
            let upper = self.is_upper(item.id);
            for cover in layers
                .chrome
                .iter()
                .copied()
                .filter(|_| upper)
                .chain(self.covers(raised).filter(|_| !upper))
                .chain(
                    self.items
                        .iter()
                        .filter(|above| !upper && self.above_on_desktop(above.id, item.id))
                        .flat_map(|above| above.painted_regions(raised)),
                )
            {
                if !exposed.iter().any(|r| r.intersection(cover).is_some()) {
                    continue;
                }
                exposed = exposed
                    .into_iter()
                    .flat_map(|r| subtract(r, cover))
                    .collect();
                if exposed.is_empty() {
                    return false;
                }
            }
            true
        })
    }

    pub(crate) fn exposed(&self, item: &Item, raised: Option<usize>) -> bool {
        self.exposed_in(item, self.grid.bounds, raised, false)
    }

    fn drop_hit(&self, p: Point, accept: impl Fn(&Item) -> bool) -> Option<&Item> {
        self.hit(p, None, self.padded_drop_targets, accept)
    }

    fn item(&self, id: usize) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    fn ids(&self, selected: &BTreeSet<usize>) -> Vec<usize> {
        self.items
            .iter()
            .filter(|item| {
                selected.contains(&item.id) && self.exposed_in(item, self.grid.bounds, None, false)
            })
            .map(|item| item.id)
            .collect()
    }
}

fn subtract(r: Rect, cover: Rect) -> impl Iterator<Item = Rect> {
    let Some(i) = r.intersection(cover) else {
        return [Some(r), None, None, None].into_iter().flatten();
    };
    [
        (i.top > r.top).then_some(Rect { bottom: i.top, ..r }),
        (i.bottom < r.bottom).then_some(Rect { top: i.bottom, ..r }),
        (i.left > r.left).then_some(Rect {
            left: r.left,
            right: i.left,
            top: i.top,
            bottom: i.bottom,
        }),
        (i.right < r.right).then_some(Rect {
            left: i.right,
            right: r.right,
            top: i.top,
            bottom: i.bottom,
        }),
    ]
    .into_iter()
    .flatten()
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub double_ms: u32,
    /// Width and height of the system double-click rectangle.
    pub double_width: i32,
    pub double_height: i32,
    /// System drag tolerances on each side of the press point.
    pub drag_width: i32,
    pub drag_height: i32,
    pub single_click: bool,
}

impl Limits {
    pub(crate) fn dragged(self, a: Point, b: Point) -> bool {
        axis_distance(a.x, b.x) >= i64::from(self.drag_width.max(1))
            || axis_distance(a.y, b.y) >= i64::from(self.drag_height.max(1))
    }

    pub(crate) fn clicks_pair(self, a: Point, time_a: u32, b: Point, time_b: u32) -> bool {
        time_b.wrapping_sub(time_a) <= self.double_ms
            && axis_distance(a.x, b.x) <= i64::from(self.double_width.max(0)) / 2
            && axis_distance(a.y, b.y) <= i64::from(self.double_height.max(0)) / 2
    }

    fn paired(self, a: Click, b: Click) -> bool {
        a.id == b.id && self.clicks_pair(a.origin, a.time, b.origin, b.time)
    }
}

fn axis_distance(a: i32, b: i32) -> i64 {
    (i64::from(a) - i64::from(b)).abs()
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Modifiers {
    pub(crate) fn plain(self) -> bool {
        !self.ctrl && !self.shift && !self.alt
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    A,
    Enter,
    Escape,
    Menu,
    F10,
    F2,
}

#[derive(Clone, Copy, Debug)]
pub enum Event {
    LeftDown(Point, Modifiers, u32),
    LeftUp(Point, Modifiers, u32),
    RightDown(Point),
    RightUp(Point),
    Move(Point, Modifiers),
    Key(Key, Modifiers),
    Modifiers(Modifiers),
    Focus(bool),
    /// The host replaced the item roster or physical projection.
    LayoutChanged,
    Cancel,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Open(Vec<usize>),
    Rename(usize),
    RenameAfterClick(usize),
    Context { target: ContextTarget, point: Point },
    Reorder(Vec<Placement>),
    Drop { items: Vec<usize>, target: usize },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ContextTarget {
    Items(Vec<usize>),
    Background,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub id: usize,
    pub cell: Point,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DragPreview {
    /// Continuous pointer offset (not the snapped placement).
    pub delta: Point,
    pub target: Option<usize>,
    /// Changed cells only, including any displaced occupant.
    pub placements: Vec<Placement>,
}

#[derive(Clone, Default)]
pub(crate) struct Selection {
    ids: BTreeSet<usize>,
    anchor: Option<usize>,
    focus: Option<usize>,
}

impl Selection {
    fn single(&mut self, id: usize) {
        self.ids = BTreeSet::from([id]);
        self.anchor = Some(id);
        self.focus = Some(id);
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy)]
struct Click {
    id: usize,
    origin: Point,
    time: u32,
}

struct ItemPress {
    selected_label: bool,
    click: Click,
    plain: bool,
    drag: Option<Moving>,
}

struct Marquee {
    origin: Point,
    baseline: Selection,
    // Selecting an item may grow its label. Do not let the resulting paint
    // change the selection footprint midway through this rubber band.
    expanded: Option<usize>,
    rect: Option<Rect>,
    scope: Option<MarqueeScope>,
}

struct MarqueeScope {
    bounds: Rect,
    members: BTreeSet<usize>,
    covers: Vec<Rect>,
}

struct RightPress {
    origin: Point,
    item: Option<usize>,
    dragged: bool,
}

enum Gesture {
    Item(ItemPress),
    Marquee(Marquee),
    Right(RightPress),
}

#[derive(Default)]
pub struct Input {
    selection: Selection,
    range_base: Option<BTreeSet<usize>>,
    active: bool,
    gesture: Option<Gesture>,
    last_click: Option<Click>,
}

impl Input {
    #[cfg(windows)]
    pub(crate) fn select_loose(&mut self, ids: BTreeSet<usize>, first: Option<usize>) {
        self.selection.focus = self.selection.focus.filter(|id| ids.contains(id)).or(first);
        self.selection.anchor = self.selection.focus;
        self.selection.ids = ids;
        self.last_click = None;
        self.range_base = None;
    }
    #[cfg(windows)]
    pub(crate) fn select_loose_target(&mut self, rows: &[usize], target: usize, mods: Modifiers, toggle: bool) {
        self.last_click = None;
        let Some(to) = rows.iter().position(|&id| id == target) else { return; };
        if mods.shift {
            let from = self.selection.anchor.or(self.selection.focus)
                .and_then(|id| rows.iter().position(|&row| row == id)).unwrap_or(to);
            let range = &rows[from.min(to)..=from.max(to)];
            let ids = if mods.ctrl {
                self.range_base.get_or_insert_with(|| self.selection.ids.clone()).clone()
            } else { self.range_base = None; BTreeSet::new() };
            self.selection.ids = ids.into_iter().chain(range.iter().copied()).collect();
            self.selection.anchor = Some(rows[from]);
        } else {
            self.range_base = None;
            if toggle {
                if !self.selection.ids.remove(&target) { self.selection.ids.insert(target); }
                self.selection.anchor = Some(target);
            } else if !mods.ctrl {
                self.selection.single(target);
            }
        }
        self.selection.focus = Some(target);
    }
    pub fn selected(&self) -> &BTreeSet<usize> {
        &self.selection.ids
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn focus(&self) -> Option<usize> {
        self.active.then_some(self.selection.focus).flatten()
    }

    pub fn anchor(&self) -> Option<usize> {
        self.selection.anchor
    }

    pub fn hit(&self, layout: &Layout<'_>, p: Point) -> Option<usize> {
        layout.hit(p, self.raised(), true, |_| true).map(|i| i.id)
    }

    pub(crate) fn painted_hit(&self, layout: &Layout<'_>, p: Point) -> Option<usize> {
        layout
            .hit(p, self.raised(), false, |_| true)
            .map(|item| item.id)
    }

    pub fn raised(&self) -> Option<usize> {
        // A layered desktop can select by mouse without becoming the foreground
        // keyboard window. Its single selection still owns its displayed name.
        self.selection.focus.filter(|id| {
            (self.active || self.selection.ids.len() == 1) && self.selection.ids.contains(id)
        })
    }

    pub fn marquee(&self) -> Option<Rect> {
        match self.gesture.as_ref() {
            Some(Gesture::Marquee(m)) => m.rect,
            _ => None,
        }
    }

    #[cfg(windows)]
    pub(crate) fn box_marquee(&self) -> bool {
        matches!(&self.gesture, Some(Gesture::Marquee(m)) if m.scope.is_some())
    }

    #[cfg(windows)]
    pub(crate) fn set_marquee_covers(&mut self, covers: Vec<Rect>) {
        if let Some(Gesture::Marquee(m)) = &mut self.gesture
            && let Some(scope) = &mut m.scope
        {
            scope.covers = covers;
        }
    }

    pub fn drag(&self) -> Option<&DragPreview> {
        match self.gesture.as_ref() {
            Some(Gesture::Item(press)) => press.drag.as_ref().map(|drag| &drag.preview),
            _ => None,
        }
    }

    #[cfg(windows)]
    pub(crate) fn selection_checkpoint(&self) -> Selection {
        self.selection.clone()
    }

    #[cfg(windows)]
    pub(crate) fn restore_selection(&mut self, selection: Selection) {
        self.cancel();
        self.selection = selection;
    }

    #[cfg(windows)]
    pub(crate) fn rebind_selection(&mut self, moved: &BTreeMap<usize, usize>) {
        let id = |old| moved.get(&old).copied().unwrap_or(old);
        self.selection.ids = self.selection.ids.iter().copied().map(id).collect();
        self.selection.focus = self.selection.focus.map(id);
        self.selection.anchor = self.selection.anchor.map(id);
    }
    #[cfg(windows)]
    pub fn reset_click_pair(&mut self) {
        self.last_click = None;
    }

    #[cfg(windows)]
    pub fn organized_drag(&self, point: Point, limits: Limits) -> Option<Point> {
        let Some(Gesture::Item(press)) = self.gesture.as_ref() else {
            return None;
        };
        (self.selection.ids.contains(&press.click.id)
            && (press.drag.is_some() || limits.dragged(press.click.origin, point)))
        .then_some(Point {
            x: point.x - press.click.origin.x,
            y: point.y - press.click.origin.y,
        })
    }

    #[cfg(windows)]
    pub(crate) fn pressed_drag_items(&self) -> Option<&BTreeSet<usize>> {
        match self.gesture.as_ref()? {
            Gesture::Right(press) if press.item.is_some() => Some(&self.selection.ids),
            _ => self.pressed_drag_item().map(|_| &self.selection.ids),
        }
    }

    #[cfg(windows)]
    pub(crate) fn right_drag(&self) -> Option<(usize, Point)> {
        match self.gesture.as_ref()? {
            Gesture::Right(press) if press.dragged => Some((press.item?, press.origin)),
            _ => None,
        }
    }

    #[cfg(windows)]
    pub(crate) fn pressed_drag_item(&self) -> Option<usize> {
        let Some(Gesture::Item(press)) = self.gesture.as_ref() else {
            return None;
        };
        self.selection
            .ids
            .contains(&press.click.id)
            .then_some(press.click.id)
    }

    pub fn tracking(&self) -> bool {
        self.gesture.is_some()
    }

    pub fn handle(&mut self, layout: &Layout<'_>, limits: Limits, event: Event) -> Option<Action> {
        match event {
            Event::LeftDown(p, mods, time) => self.left_down(layout, p, mods, time),
            Event::LeftUp(p, mods, _time) => return self.left_up(layout, limits, p, mods),
            Event::RightDown(p) => self.right_down(layout, p),
            Event::RightUp(p) => return self.right_up(layout, limits, p),
            Event::Move(p, mods) => self.motion(layout, limits, p, mods),
            Event::Key(key, mods) => return self.key(layout, key, mods),
            Event::Modifiers(mods) => {
                if !mods.shift {
                    self.range_base = None;
                }
                if let Some(Gesture::Marquee(m)) = self.gesture.as_mut() {
                    update_marquee(m, layout, &mut self.selection, mods);
                }
            }
            Event::Focus(active) => {
                self.active = active;
                if !active {
                    self.cancel();
                }
            }
            Event::LayoutChanged => {
                self.cancel();
                let visible: BTreeSet<_> = layout
                    .items
                    .iter()
                    .filter(|item| layout.exposed_in(item, layout.grid.bounds, None, false))
                    .map(|item| item.id)
                    .collect();
                self.selection.ids.retain(|id| visible.contains(id));
                self.selection.focus = self
                    .selection
                    .focus
                    .filter(|id| visible.contains(id))
                    .or_else(|| {
                        layout
                            .items
                            .iter()
                            .find(|i| self.selection.ids.contains(&i.id))
                            .map(|i| i.id)
                    });
                self.selection.anchor = self
                    .selection
                    .anchor
                    .filter(|id| visible.contains(id))
                    .or(self.selection.focus);
            }
            // Releasing capture after a successful up may notify synchronously.
            // An idle notification must not break the pending double-click pair.
            Event::Cancel if self.tracking() => self.cancel(),
            Event::Cancel => {}
        }
        None
    }

    fn left_down(&mut self, layout: &Layout<'_>, p: Point, mods: Modifiers, time: u32) {
        if self.tracking() || !layout.grid.bounds.contains(p) {
            return;
        }
        if !mods.ctrl || !mods.shift {
            self.range_base = None;
        }
        if let Some(id) = self.hit(layout, p) {
            let selected_label = self.selected().len() == 1
                && self.raised() == Some(id)
                && layout
                    .item(id)
                    .is_some_and(|item| item.label_at(Some(id)).contains(p));
            if mods.shift {
                self.select_range(layout, id, mods.ctrl);
            } else if mods.ctrl {
                self.selection.anchor = Some(id);
                self.selection.focus = Some(id);
                if !self.selection.ids.remove(&id) {
                    self.selection.ids.insert(id);
                }
            } else if !self.selection.ids.contains(&id) {
                self.selection.single(id);
            } else {
                self.selection.focus = Some(id);
                self.selection.anchor = Some(id);
            }
            if !mods.plain() {
                self.last_click = None;
            }
            self.gesture = Some(Gesture::Item(ItemPress {
                selected_label,
                click: Click {
                    id,
                    origin: p,
                    time,
                },
                plain: mods.plain(),
                drag: None,
            }));
        } else {
            self.start_marquee(p, mods, None);
        }
    }

    #[cfg(windows)]
    pub(crate) fn begin_box_marquee(
        &mut self,
        p: Point,
        mods: Modifiers,
        bounds: Rect,
        members: BTreeSet<usize>,
    ) {
        self.start_marquee(
            p,
            mods,
            Some(MarqueeScope {
                bounds,
                members,
                covers: Vec::new(),
            }),
        );
    }

    fn start_marquee(&mut self, p: Point, mods: Modifiers, scope: Option<MarqueeScope>) {
        self.range_base = None;
        self.last_click = None;
        let baseline = self.selection.clone();
        let expanded = self.raised();
        // A click in box empty space was not a selection change. Wait until
        // the drag threshold before changing its selection as well.
        if scope.is_none() && !mods.ctrl && !mods.shift {
            self.selection.clear();
        }
        self.gesture = Some(Gesture::Marquee(Marquee {
            origin: p,
            baseline,
            expanded,
            rect: None,
            scope,
        }));
    }

    fn left_up(
        &mut self,
        layout: &Layout<'_>,
        limits: Limits,
        p: Point,
        mods: Modifiers,
    ) -> Option<Action> {
        if matches!(self.gesture, Some(Gesture::Right(_))) {
            return None;
        }
        // Capture may deliver the release before the last move.
        self.motion(layout, limits, p, mods);
        let Gesture::Item(press) = self.gesture.take()? else {
            return None;
        };
        if let Some(drag) = press.drag {
            let drag = drag.preview;
            if let Some(target) = drag.target {
                return Some(Action::Drop {
                    items: layout.ids(self.selected()),
                    target,
                });
            }
            return (!drag.placements.is_empty()).then_some(Action::Reorder(drag.placements));
        }
        let click = press.click;
        if !press.plain
            || !mods.plain()
            || limits.dragged(click.origin, p)
            || self.hit(layout, p) != Some(click.id)
        {
            self.last_click = None;
            return None;
        }
        self.selection.single(click.id);
        let slow_label_click = press.selected_label
            && layout
                .item(click.id)
                .is_some_and(|item| item.label_at(Some(click.id)).contains(p));
        let paired = self
            .last_click
            .take()
            .is_some_and(|a| limits.paired(a, click));
        if limits.single_click {
            self.last_click = Some(click);
            (!paired).then(|| Action::Open(vec![click.id]))
        } else if paired {
            Some(Action::Open(vec![click.id]))
        } else if slow_label_click {
            self.last_click = Some(click);
            Some(Action::RenameAfterClick(click.id))
        } else {
            self.last_click = Some(click);
            None
        }
    }

    fn right_down(&mut self, layout: &Layout<'_>, p: Point) {
        if self.tracking() || !layout.grid.bounds.contains(p) {
            return;
        }
        self.last_click = None;
        self.range_base = None;
        let item = self.hit(layout, p);
        if let Some(id) = item {
            if self.selection.ids.contains(&id) {
                self.selection.focus = Some(id);
            } else {
                self.selection.single(id);
            }
        } else {
            self.selection.clear();
        }
        self.gesture = Some(Gesture::Right(RightPress {
            origin: p,
            item,
            dragged: false,
        }));
    }

    fn right_up(&mut self, layout: &Layout<'_>, limits: Limits, p: Point) -> Option<Action> {
        if !matches!(self.gesture, Some(Gesture::Right(_))) {
            return None;
        }
        let Some(Gesture::Right(press)) = self.gesture.take() else {
            unreachable!();
        };
        if press.dragged
            || limits.dragged(press.origin, p)
            || !layout.grid.bounds.contains(p)
            || self.hit(layout, p) != press.item
        {
            return None;
        }
        let target = press.item.map_or(ContextTarget::Background, |_| {
            ContextTarget::Items(layout.ids(self.selected()))
        });
        Some(Action::Context { target, point: p })
    }

    fn motion(&mut self, layout: &Layout<'_>, limits: Limits, p: Point, mods: Modifiers) {
        match self.gesture.as_mut() {
            Some(Gesture::Item(press))
                if press.drag.is_some() || limits.dragged(press.click.origin, p) =>
            {
                self.last_click = None;
                if self.selection.ids.contains(&press.click.id) {
                    press
                        .drag
                        .get_or_insert_with(|| Moving::new(layout, &self.selection.ids))
                        .update(layout, &self.selection.ids, press.click.origin, p);
                }
            }
            Some(Gesture::Marquee(m)) => {
                if m.rect.is_some() || limits.dragged(m.origin, p) {
                    let bounds = m
                        .scope
                        .as_ref()
                        .map_or(layout.grid.bounds, |scope| scope.bounds);
                    m.rect = Rect::covering(m.origin, p).intersection(bounds);
                }
                update_marquee(m, layout, &mut self.selection, mods);
            }
            Some(Gesture::Right(press)) => {
                press.dragged |= limits.dragged(press.origin, p);
            }
            Some(Gesture::Item(_)) | None => {}
        }
    }

    fn cancel(&mut self) {
        if let Some(Gesture::Marquee(m)) = self.gesture.take() {
            self.selection = m.baseline;
        }
        self.range_base = None;
        self.last_click = None;
    }

    fn select_range(&mut self, layout: &Layout<'_>, to: usize, add: bool) {
        let anchor = self
            .selection
            .anchor
            .filter(|id| layout.item(*id).is_some())
            .or_else(|| self.selection.focus.filter(|id| layout.item(*id).is_some()))
            .unwrap_or(to);
        let rank = |item: &Item| (item.cell.y, item.cell.x, item.id);
        let (Some(a), Some(b)) = (layout.item(anchor).map(rank), layout.item(to).map(rank)) else {
            return;
        };
        let bounds = a.min(b)..=a.max(b);
        let raised = self.raised();
        let range = layout.items.iter().filter_map(|item| {
            (bounds.contains(&rank(item))
                && (!layout.is_reference(item.id) || layout.is_reference(to))
                && layout.exposed_in(item, layout.grid.bounds, raised, false))
            .then_some(item.id)
        });
        self.selection.ids = if add {
            let base = self
                .range_base
                .get_or_insert_with(|| self.selection.ids.clone());
            base.iter().copied().chain(range).collect()
        } else {
            self.range_base = None;
            range.collect()
        };
        self.selection.anchor = Some(anchor);
        self.selection.focus = Some(to);
    }

    fn key(&mut self, layout: &Layout<'_>, key: Key, mods: Modifiers) -> Option<Action> {
        if key == Key::Escape {
            if self.tracking() {
                self.cancel();
            } else if self.active {
                self.cancel();
                self.selection.clear();
            }
            return None;
        }
        if !self.active || self.tracking() || mods.alt {
            return None;
        }
        self.last_click = None;
        if !mods.ctrl || !mods.shift {
            self.range_base = None;
        }
        match key {
            Key::Left | Key::Right | Key::Up | Key::Down => {
                if let Some(id) = next_focus(layout, self.selection.focus, key) {
                    if mods.shift {
                        self.select_range(layout, id, mods.ctrl);
                    } else if mods.ctrl {
                        self.selection.focus = Some(id);
                    } else {
                        self.selection.single(id);
                    }
                }
            }
            Key::A if mods.ctrl => {
                self.selection.ids = layout
                    .items
                    .iter()
                    .filter(|item| {
                        !layout.is_reference(item.id)
                            && layout.exposed_in(item, layout.grid.bounds, self.raised(), false)
                    })
                    .map(|item| item.id)
                    .collect();
                if self.selection.focus.is_none() {
                    self.selection.focus = layout
                        .items
                        .iter()
                        .find(|item| self.selection.ids.contains(&item.id))
                        .map(|item| item.id);
                }
                if self.selection.anchor.is_none() {
                    self.selection.anchor = self.selection.focus;
                }
            }
            Key::F2 if mods.plain() && self.selected().len() == 1 => {
                return self
                    .raised()
                    .filter(|&id| layout.item(id).is_some())
                    .map(Action::Rename);
            }
            Key::Enter if mods.plain() => {
                let selection = layout.ids(self.selected());
                return (!selection.is_empty()).then_some(Action::Open(selection));
            }
            Key::Menu | Key::F10 if !mods.ctrl && (key == Key::Menu || mods.shift) => {
                return Some(self.keyboard_context(layout));
            }
            _ => {}
        }
        None
    }

    fn keyboard_context(&mut self, layout: &Layout<'_>) -> Action {
        let point = if let Some(item) = self.selection.focus.and_then(|id| layout.item(id)) {
            let label = if layout.suppresses_label(item, self.raised()) {
                item.image
            } else {
                item.label_at(self.raised())
            };
            if !self.selection.ids.contains(&item.id) {
                self.selection.single(item.id);
            }
            Point {
                x: label.left,
                y: label.bottom,
            }
        } else {
            Point {
                x: layout.grid.bounds.left,
                y: layout.grid.bounds.top,
            }
        };
        let ids = layout.ids(self.selected());
        Action::Context {
            target: if ids.is_empty() {
                ContextTarget::Background
            } else {
                ContextTarget::Items(ids)
            },
            point,
        }
    }
}

fn update_marquee(
    marquee: &Marquee,
    layout: &Layout<'_>,
    selected: &mut Selection,
    mods: Modifiers,
) {
    let baseline = &marquee.baseline;
    let Some(rect) = marquee.rect else {
        if marquee.scope.is_some() || mods.ctrl || mods.shift {
            *selected = baseline.clone();
        } else {
            selected.clear();
        }
        return;
    };
    let exposed = marquee
        .scope
        .as_ref()
        .filter(|scope| !scope.covers.is_empty())
        .map(|scope| {
            let mut exposed = vec![rect];
            for &cover in &scope.covers {
                exposed = exposed
                    .into_iter()
                    .flat_map(|r| subtract(r, cover))
                    .collect();
            }
            exposed
        });
    let exposed = exposed.as_deref().unwrap_or(std::slice::from_ref(&rect));
    let inside = layout.items.iter().filter(|item| {
        marquee.scope.as_ref().map_or_else(
            || !layout.is_reference(item.id),
            |scope| scope.members.contains(&item.id),
        ) && exposed
            .iter()
            .any(|&area| layout.exposed_in(item, area, marquee.expanded, true))
    });
    selected.ids = if mods.ctrl || mods.shift {
        baseline.ids.clone()
    } else {
        BTreeSet::new()
    };
    for id in inside.map(|item| item.id) {
        if !mods.ctrl || mods.shift || !selected.ids.remove(&id) {
            selected.ids.insert(id);
        }
    }
    let selected_focus = baseline
        .focus
        .filter(|id| selected.ids.contains(id))
        .or_else(|| {
            layout
                .items
                .iter()
                .find(|item| selected.ids.contains(&item.id))
                .map(|item| item.id)
        });
    // A plain rubber band changes the selection and range anchor without
    // moving an existing keyboard focus, even when that item leaves the band.
    selected.focus = if mods.plain() && marquee.scope.is_none() {
        baseline.focus.or(selected_focus)
    } else {
        selected_focus
    };
    selected.anchor = baseline
        .anchor
        .filter(|id| selected.ids.contains(id))
        .or(selected_focus);
}

fn next_focus(layout: &Layout<'_>, current: Option<usize>, key: Key) -> Option<usize> {
    let visible = |item: &&Item| layout.exposed_in(item, layout.grid.bounds, current, false);
    let Some(item) = current.and_then(|id| layout.item(id)) else {
        return layout.items.iter().find(visible).map(|item| item.id);
    };
    let horizontal = matches!(key, Key::Left | Key::Right);
    let direction = if matches!(key, Key::Left | Key::Up) {
        -1
    } else {
        1
    };
    layout
        .items
        .iter()
        .filter(visible)
        .filter_map(|other| {
            let x = i64::from(other.cell.x) - i64::from(item.cell.x);
            let y = i64::from(other.cell.y) - i64::from(item.cell.y);
            let (forward, side) = if horizontal { (x, y) } else { (y, x) };
            let forward = forward * direction;
            let distance = i128::from(forward).pow(2) + i128::from(side).pow(2);
            (forward > 0).then_some(((side != 0, distance, side.abs()), other.id))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, id)| id)
}

//! The primary canvas uses these same physical slots to paint, hit-test and
//! report the Dock. Only presentation changes at animation time.
use crate::{
    desktop::Profile,
    host::Entry,
    input::{Point, Rect},
};
use organizer::{BoxId, ContainerForm, DockEdge, DockSettings, Snapshot, TileKey};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[path = "dock/browse.rs"]
mod browse;
#[path = "dock/controller.rs"]
mod controller;
#[path = "dock/menu.rs"]
mod menu;
pub(super) use controller::{Controller, Intent, TIMER};
pub(super) const PIN_ACTION: u32 = 11;

const EDGES: [DockEdge; 4] = [
    DockEdge::Left,
    DockEdge::Top,
    DockEdge::Right,
    DockEdge::Bottom,
];
const CLOSE_DELAY: Duration = Duration::from_millis(240);
const REVEAL_TIME: Duration = Duration::from_millis(145);
const ZOOM_TIME: Duration = Duration::from_millis(110);

#[derive(Default)]
pub(crate) struct Layout {
    pub(crate) docks: Vec<Dock>,
    /// A cramped edge never makes a persistent container unreachable.
    pub(crate) unplaced: Vec<BoxId>,
}

#[derive(Eq, PartialEq)]
pub(crate) struct Dock {
    pub(crate) id: BoxId,
    pub(crate) settings: DockSettings,
    pub(crate) bounds: Rect,
    pub(crate) trigger: Rect,
    pub(crate) tiles: Vec<Tile>,
    slots: Vec<Rect>,
    menu: Rect,
    pages: Option<(Rect, Rect)>,
    base_icon: i32,
    max_icon: i32,
    step: i32,
    hide_offset: Point,
}

#[derive(Eq, PartialEq)]
pub(crate) struct Tile {
    pub(crate) key: TileKey,
    pub(crate) entry: Option<usize>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Part {
    Plate,
    Reveal,
    Menu,
    Previous,
    Next,
    Tile(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Hit {
    pub(super) id: BoxId,
    pub(super) part: Part,
}

#[derive(Clone, Copy)]
pub(crate) struct TileFrame {
    pub(crate) index: usize,
    pub(crate) cell: Rect,
    pub(crate) image: Rect,
    pub(crate) hot: bool,
}

#[derive(Clone)]
pub(crate) struct Frame<'a> {
    pub(crate) dock: &'a Dock,
    pub(crate) plate: Rect,
    pub(crate) handle: Rect,
    pub(crate) opacity: f32,
    pub(crate) menu: Rect,
    pub(crate) pages: Option<(Rect, Rect)>,
    pub(crate) page: usize,
    pub(crate) last_page: usize,
    pub(crate) hot: Option<Part>,
    pub(crate) tiles: Vec<TileFrame>,
}

impl Layout {
    pub(super) fn arrange(profile: &Profile, snapshot: &Snapshot, entries: &[Entry]) -> Self {
        let mut layout = Self::default();
        let ids: BTreeMap<_, _> = entries.iter().map(|row| (&row.identity, row.id)).collect();
        for edge in EDGES {
            let views: Vec<_> = snapshot
                .boxes
                .iter()
                .filter(|view| view.form == ContainerForm::Dock && view.dock_settings.edge == edge)
                .collect();
            if views.is_empty() {
                continue;
            }
            let axis = Axis(edge, profile.grid.bounds);
            let px = |dip| profile.px(dip).max(1);
            let step = px(52);
            let normal = px(60);
            let corner = px(78).min((axis.length() - px(68)).max(0) / 2);
            let gap = px(8);
            let bar_room = (axis.length() - 2 * corner).max(0);
            let fit = ((bar_room + gap) / (px(68) + gap)) as usize;
            let active = fit.min(views.len());
            if active == 0 || axis.depth() < normal + px(6) {
                layout.unplaced.extend(views.iter().map(|view| view.id));
                continue;
            }
            let partition = (bar_room - gap * (active as i32 - 1)) / active as i32;
            layout
                .unplaced
                .extend(views[active..].iter().map(|view| view.id));
            // Compute content widths before placing the group. Neighboring short
            // Docks stay together without overlapping long ones on the same edge.
            let plans: Vec<_> = views[..active]
                .iter()
                .map(|view| {
                    let tiles: Vec<_> = view
                        .visible_tiles()
                        .map(|tile| Tile {
                            key: tile.key(),
                            entry: tile.item().and_then(|item| ids.get(item).copied()),
                        })
                        .collect();
                    let control = px(26);
                    let pad = px(8);
                    let simple = ((partition - control - 2 * pad).max(0) / step) as usize;
                    let capacity = if tiles.len() <= simple {
                        simple
                    } else {
                        ((partition - 3 * control - 2 * pad).max(0) / step) as usize
                    };
                    let paged = capacity > 0 && tiles.len() > capacity;
                    let slots = capacity.min(tiles.len());
                    let width =
                        (2 * pad + step * slots as i32 + control * if paged { 3 } else { 1 })
                            .max(px(68));
                    (view, tiles, slots, width, paged)
                })
                .collect();
            let span = plans.iter().map(|plan| plan.3).sum::<i32>() + gap * (active as i32 - 1);
            let mut start = (axis.length() - span) / 2;
            for (view, tiles, count, width, paged) in plans {
                let end = start + width;
                let inward = px(6);
                let into_screen = axis.direction(inward + normal);
                let bounds = axis.rect(start, end, inward, inward + normal);
                let trigger = axis.rect(start, end, 0, px(5));
                let control = px(26);
                let menu = if count == 0 {
                    axis.rect(start, end, inward, inward + normal)
                } else {
                    axis.rect(
                        end - px(6) - control,
                        end - px(6),
                        inward + px(9),
                        inward + normal - px(9),
                    )
                };
                let pages = paged.then(|| {
                    (
                        axis.rect(
                            start + px(4),
                            start + px(4) + control,
                            inward + px(9),
                            inward + normal - px(9),
                        ),
                        axis.rect(
                            end - px(6) - 2 * control,
                            end - px(6) - control,
                            inward + px(9),
                            inward + normal - px(9),
                        ),
                    )
                });
                let first = start + px(8) + if paged { control } else { 0 };
                let slots = (0..count)
                    .map(|index| {
                        let left = first + index as i32 * step;
                        axis.rect(left, left + step, inward, inward + normal)
                    })
                    .collect();
                layout.docks.push(Dock {
                    id: view.id,
                    settings: view.dock_settings,
                    bounds,
                    trigger,
                    tiles,
                    slots,
                    pages,
                    menu,
                    base_icon: px(32),
                    max_icon: px(49),
                    step,
                    hide_offset: Point {
                        x: -into_screen.x,
                        y: -into_screen.y,
                    },
                });
                start = end + gap;
            }
        }
        layout
    }
}

struct Axis(DockEdge, Rect);

impl Axis {
    fn horizontal(&self) -> bool {
        matches!(self.0, DockEdge::Top | DockEdge::Bottom)
    }

    fn length(&self) -> i32 {
        if self.horizontal() {
            self.1.right - self.1.left
        } else {
            self.1.bottom - self.1.top
        }
    }

    fn depth(&self) -> i32 {
        if self.horizontal() {
            self.1.bottom - self.1.top
        } else {
            self.1.right - self.1.left
        }
    }

    fn direction(&self, distance: i32) -> Point {
        match self.0 {
            DockEdge::Top => Point { x: 0, y: distance },
            DockEdge::Bottom => Point { x: 0, y: -distance },
            DockEdge::Left => Point { x: distance, y: 0 },
            DockEdge::Right => Point { x: -distance, y: 0 },
        }
    }

    fn rect(&self, from: i32, to: i32, near: i32, far: i32) -> Rect {
        let r = self.1;
        match self.0 {
            DockEdge::Top => Rect {
                left: r.left + from,
                right: r.left + to,
                top: r.top + near,
                bottom: r.top + far,
            },
            DockEdge::Bottom => Rect {
                left: r.left + from,
                right: r.left + to,
                top: r.bottom - far,
                bottom: r.bottom - near,
            },
            DockEdge::Left => Rect {
                left: r.left + near,
                right: r.left + far,
                top: r.top + from,
                bottom: r.top + to,
            },
            DockEdge::Right => Rect {
                left: r.right - far,
                right: r.right - near,
                top: r.top + from,
                bottom: r.top + to,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct Ease {
    value: f32,
    start: f32,
    target: f32,
    began: Instant,
}

impl Ease {
    fn new(value: f32, now: Instant) -> Self {
        Self {
            value,
            start: value,
            target: value,
            began: now,
        }
    }

    fn advance(&mut self, now: Instant, duration: Duration) -> bool {
        let t = (now.saturating_duration_since(self.began).as_secs_f32() / duration.as_secs_f32())
            .min(1.0);
        let value = if t >= 1.0 {
            self.target
        } else {
            self.start + (self.target - self.start) * t * t * (3.0 - 2.0 * t)
        };
        let old = std::mem::replace(&mut self.value, value);
        old != value
    }

    fn aim(&mut self, value: f32, now: Instant) {
        if value != self.target {
            self.start = self.value;
            self.target = value;
            self.began = now;
        }
    }
}

struct DockMotion {
    page: usize,
    settings: DockSettings,
    reveal: Ease,
    close_at: Option<Instant>,
    zoom: Vec<Ease>,
    hot: Option<Part>,
}

#[derive(Default)]
pub(super) struct Motion {
    states: BTreeMap<BoxId, DockMotion>,
    invalidated_hover_at: Option<Point>,
}

impl Dock {
    fn last_page(&self) -> usize {
        if self.slots.is_empty() {
            0
        } else {
            self.tiles.len().saturating_sub(1) / self.slots.len()
        }
    }

    fn frame(&self, state: Option<&DockMotion>) -> Frame<'_> {
        let opacity = state.map_or(if self.settings.auto_hide { 0.0 } else { 1.0 }, |v| {
            v.reveal.value
        });
        let page = state.map_or(0, |s| s.page).min(self.last_page());
        let offset = Point {
            x: (self.hide_offset.x as f32 * (1.0 - opacity)).round() as i32,
            y: (self.hide_offset.y as f32 * (1.0 - opacity)).round() as i32,
        };
        let hot = state.and_then(|s| s.hot).filter(|part| match part {
            Part::Tile(index) => {
                self.tiles.get(*index).is_some()
                    && (page * self.slots.len()..(page + 1) * self.slots.len()).contains(index)
            }
            _ => true,
        });
        let tiles = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, cell)| {
                let index = page * self.slots.len() + slot;
                let tile = self.tiles.get(index)?;
                let cell = cell.translated(offset);
                let zoom = state
                    .and_then(|s| s.zoom.get(slot))
                    .map_or(0.0, |s| s.value);
                let edge = self.base_icon
                    + ((self.max_icon - self.base_icon) as f32 * zoom).round() as i32;
                let (x, y) = ((cell.left + cell.right) / 2, (cell.top + cell.bottom) / 2);
                let image = if matches!(tile.key, TileKey::Separator { .. }) {
                    if matches!(self.settings.edge, DockEdge::Top | DockEdge::Bottom) {
                        Rect {
                            left: x,
                            right: x + 1,
                            top: y - edge / 4,
                            bottom: y + edge / 4,
                        }
                    } else {
                        Rect {
                            left: x - edge / 4,
                            right: x + edge / 4,
                            top: y,
                            bottom: y + 1,
                        }
                    }
                } else {
                    Rect {
                        left: x - edge / 2,
                        right: x - edge / 2 + edge,
                        top: y - edge / 2,
                        bottom: y - edge / 2 + edge,
                    }
                };
                Some(TileFrame {
                    index,
                    cell,
                    image,
                    hot: hot == Some(Part::Tile(index)),
                })
            })
            .collect();
        Frame {
            dock: self,
            plate: self.bounds.translated(offset),
            handle: self.trigger,
            opacity,
            menu: self.menu.translated(offset),
            pages: self
                .pages
                .map(|(before, after)| (before.translated(offset), after.translated(offset))),
            page,
            last_page: self.last_page(),
            hot,
            tiles,
        }
    }
}

impl Frame<'_> {
    fn part_at(&self, at: Point) -> Option<Part> {
        if self.opacity < 0.8 {
            return self
                .handle
                .contains(at)
                .then_some(Part::Reveal)
                .or_else(|| {
                    (self.opacity > 0.0 && self.plate.contains(at)).then_some(Part::Plate)
                });
        }
        if self.menu.contains(at) {
            return Some(Part::Menu);
        }
        if let Some((before, after)) = self.pages {
            if before.contains(at) {
                return Some(Part::Previous);
            }
            if after.contains(at) {
                return Some(Part::Next);
            }
        }
        self.tiles
            .iter()
            .find(|tile| tile.cell.contains(at))
            .map(|tile| Part::Tile(tile.index))
            .or_else(|| self.plate.contains(at).then_some(Part::Plate))
            .or_else(|| {
                (self.dock.settings.auto_hide && self.handle.contains(at)).then_some(Part::Reveal)
            })
    }

    pub(super) fn before_at(&self, at: Point) -> Option<TileKey> {
        let horizontal = matches!(self.dock.settings.edge, DockEdge::Top | DockEdge::Bottom);
        self.tiles
            .iter()
            .find(|tile| {
                if horizontal {
                    at.x < (tile.cell.left + tile.cell.right) / 2
                } else {
                    at.y < (tile.cell.top + tile.cell.bottom) / 2
                }
            })
            .map(|tile| self.dock.tiles[tile.index].key.clone())
            .or_else(|| {
                self.tiles
                    .last()
                    .and_then(|last| self.dock.tiles.get(last.index + 1))
                    .map(|tile| tile.key.clone())
            })
    }
}

impl Motion {
    pub(super) fn reproject(&mut self, previous: &Layout, next: &Layout, at: Option<Point>) {
        // A Part::Tile and its zoom tween belong to one ordered projection,
        // not to the next file that happens to occupy the same slot.
        let mut lost_hover = false;
        self.states.retain(|id, state| {
            let dock = next.docks.iter().find(|dock| dock.id == *id);
            if !dock.is_some_and(|dock| previous.docks.iter().any(|before| before == dock)) {
                lost_hover |= matches!(state.hot.take(), Some(Part::Tile(_)));
                state.zoom.clear();
                if let Some(dock) = dock {
                    state.page = state.page.min(dock.last_page());
                }
            }
            dock.is_some()
        });
        if lost_hover {
            self.invalidated_hover_at = at;
        }
    }

    pub(super) fn take_invalidated_hover(&mut self, at: Point) -> bool {
        if self.invalidated_hover_at == Some(at) {
            self.invalidated_hover_at = None;
            return true;
        }
        false
    }

    pub(super) fn frames<'a>(&self, layout: &'a Layout) -> impl Iterator<Item = Frame<'a>> {
        layout
            .docks
            .iter()
            .map(|dock| dock.frame(self.states.get(&dock.id)))
    }

    pub(super) fn hit(&self, layout: &Layout, at: Point) -> Option<Hit> {
        // The overwhelmingly common case is blank desktop. Avoid building
        // even the small visible page unless the point is on this edge.
        layout.docks.iter().find_map(|dock| {
            between(dock.bounds, dock.trigger)
                .contains(at)
                .then(|| dock.frame(self.states.get(&dock.id)).part_at(at))
                .flatten()
                .map(|part| Hit { id: dock.id, part })
        })
    }

    pub(super) fn painted_at(&self, layout: &Layout, at: Point) -> bool {
        layout.docks.iter().any(|dock| {
            between(dock.bounds, dock.trigger).contains(at) && {
                let frame = dock.frame(self.states.get(&dock.id));
                frame.opacity > 0.0 && frame.plate.contains(at)
            }
        })
    }
    pub(super) fn page(&mut self, id: BoxId, advance: bool, layout: &Layout) -> bool {
        let Some((state, dock)) = self
            .states
            .get_mut(&id)
            .zip(layout.docks.iter().find(|dock| dock.id == id))
        else {
            return false;
        };
        let page = if advance {
            state.page.saturating_add(1).min(dock.last_page())
        } else {
            state.page.saturating_sub(1)
        };
        if page == state.page {
            return false;
        }
        state.page = page;
        state.hot = None;
        state.zoom.clear();
        true
    }

    /// Returns (paint changed, delay to next wake). There is no repeating work
    /// when the pointer and all animations have settled.
    pub(super) fn update(
        &mut self,
        layout: &Layout,
        at: Option<Point>,
        held: Option<BoxId>,
        now: Instant,
    ) -> (bool, Option<u32>) {
        if at != self.invalidated_hover_at {
            self.invalidated_hover_at = None;
        }
        let hover_at = at.filter(|&point| Some(point) != self.invalidated_hover_at);
        self.states
            .retain(|id, _| layout.docks.iter().any(|dock| dock.id == *id));
        let mut changed = false;
        let mut wake: Option<u32> = None;
        let mut sooner = |ms: u32| {
            wake = Some(wake.map_or(ms, |old| old.min(ms)));
        };
        for dock in &layout.docks {
            let state = self.states.entry(dock.id).or_insert_with(|| DockMotion {
                page: 0,
                settings: dock.settings,
                reveal: Ease::new(if dock.settings.auto_hide { 0.0 } else { 1.0 }, now),
                close_at: None,
                zoom: Vec::new(),
                hot: None,
            });
            if state.settings != dock.settings {
                state.settings = dock.settings;
                state.close_at = None;
            }
            state.page = state.page.min(dock.last_page());
            let over = at.is_some_and(|point| {
                dock.trigger.contains(point)
                    || (state.reveal.target > 0.0 && dock.bounds.contains(point))
                    || (state.reveal.target > 0.0
                        && between(dock.bounds, dock.trigger).contains(point))
            });
            if !dock.settings.auto_hide || over || held == Some(dock.id) {
                state.close_at = None;
                state.reveal.aim(1.0, now);
            } else if state.reveal.target > 0.0 {
                let deadline = *state.close_at.get_or_insert(now + CLOSE_DELAY);
                if now >= deadline {
                    state.close_at = None;
                    state.reveal.aim(0.0, now);
                } else {
                    sooner(
                        deadline
                            .duration_since(now)
                            .as_millis()
                            .clamp(1, u32::MAX as u128) as u32,
                    );
                }
            }
            changed |= state.reveal.advance(now, REVEAL_TIME);
            if state.reveal.value != state.reveal.target {
                sooner(15);
            }
            let hot = hover_at
                .filter(|point| between(dock.bounds, dock.trigger).contains(*point))
                .and_then(|point| dock.frame(Some(state)).part_at(point));
            changed |= std::mem::replace(&mut state.hot, hot) != hot;
            state.zoom.resize(dock.slots.len(), Ease::new(0.0, now));
            let page = state.page * dock.slots.len();
            let horizontal = matches!(dock.settings.edge, DockEdge::Top | DockEdge::Bottom);
            let anchor = match (hot, at) {
                (Some(Part::Tile(index)), Some(point))
                    if dock
                        .tiles
                        .get(index)
                        .is_some_and(|tile| matches!(tile.key, TileKey::Item { .. })) =>
                {
                    Some(if horizontal { point.x } else { point.y })
                }
                _ => None,
            };
            for (slot, tween) in state.zoom.iter_mut().enumerate() {
                let center = dock.slots[slot];
                let center = if horizontal {
                    (center.left + center.right) / 2
                } else {
                    (center.top + center.bottom) / 2
                };
                let desired = anchor
                    .filter(|_| {
                        dock.tiles
                            .get(page + slot)
                            .is_some_and(|tile| matches!(tile.key, TileKey::Item { .. }))
                    })
                    .map_or(0.0, |anchor| {
                        if hot == Some(Part::Tile(page + slot)) {
                            1.0
                        } else {
                            ((1.45 - (center - anchor).abs() as f32 / dock.step as f32) * 0.55)
                                .clamp(0.0, 0.62)
                        }
                    });
                tween.aim(desired, now);
                changed |= tween.advance(now, ZOOM_TIME);
                if tween.value != tween.target {
                    sooner(15);
                }
            }
        }
        (changed, wake)
    }
}

fn between(a: Rect, b: Rect) -> Rect {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

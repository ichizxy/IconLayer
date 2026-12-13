use super::*;
use crate::{
    input::Event,
    window::{Model, Window},
};
use organizer::{Command, ItemId};
use serde_json::{Value, json};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

pub(crate) const TIMER: usize = 0x444F_434B;

#[derive(Default)]
pub(in crate::window) struct Controller {
    pub(in crate::window) motion: Motion,
    pub(in crate::window) box_pages: BTreeMap<BoxId, usize>,
    press: Option<Press>,
    pub(in crate::window) held: Option<BoxId>,
    timer: Option<u32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Plate(BoxId),
    Menu(BoxId),
    Reveal(BoxId),
    DockPage(BoxId, bool),
    BoxPage(BoxId, bool),
    Tile(BoxId, TileKey),
}

#[derive(Clone)]
struct Press {
    target: Target,
    at: Point,
    right: bool,
    dragged: bool,
}

pub(in crate::window) enum Intent {
    Manage(Point),
    Pin(Vec<ItemId>, Point),
    Menu(BoxId, Point),
    TileMenu(BoxId, TileKey, Point),
    Activate(BoxId, TileKey, Point),
    DockPage(BoxId, bool),
    BoxPage {
        id: BoxId,
        forward: bool,
        drag_at: Option<Point>,
    },
    Commit(Command),
}

impl Controller {
    pub(in crate::window) fn tracking(&self) -> bool {
        self.press.is_some()
    }
}

fn rect(rect: Rect) -> [i32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

impl Model {
    pub(in crate::window) fn organizer_ui(&self) -> Value {
        if !self.content_visible() {
            return json!({"desktop_placement_mode":self.geometry.desktop_mode,"create":null,"overflow_control":null,"boxes":[],"docks":[],"pending_boxes":[],"overflow":[],"grid_stack_hidden":[],"unplaced_docks":[],"animation_timer_active":false});
        }
        let mut ordinary = self.geometry.inspect();
        let grid = self.profile.grid;
        ordinary["desktop_grid"] = json!({
            "origin": [grid.origin.x, grid.origin.y],
            "spacing": [grid.step.x, grid.step.y],
        });
        let docks = self.inspect_docks();
        for (key, value) in docks.as_object().unwrap() {
            ordinary[key] = value.clone();
        }
        ordinary
    }

    pub(in crate::window) fn dock_furniture_at(&self, point: Point) -> bool {
        self.dock_target(point).is_some()
            || self.dock.motion.painted_at(&self.geometry.docks, point)
    }
    pub(in crate::window) fn sync_dock(&mut self, window: HWND) -> bool {
        if !self.content_visible() {
            if self.dock.timer.take().is_some() {
                unsafe {
                    let _ = KillTimer(Some(window), TIMER);
                }
            }
            return false;
        }
        let at = self.ole_feedback.map(|hover| hover.point).or(self.pointer);
        let holding = self
            .dock
            .held
            .or_else(|| self.dock.press.as_ref().map(|press| press.target.id()));
        let now = self.animation_time();
        let (changed, timer) = self
            .dock
            .motion
            .update(&self.geometry.docks, at, holding, now);
        if self.dock.timer != timer {
            unsafe {
                if let Some(period) = timer {
                    SetTimer(Some(window), TIMER, period, None);
                } else {
                    let _ = KillTimer(Some(window), TIMER);
                }
            }
            self.dock.timer = timer;
        }
        changed
    }

    pub(in crate::window) fn inspect_docks(&self) -> Value {
        let docks = self.dock.motion.frames(&self.geometry.docks).map(|frame| {
            let hot = match frame.hot {
                Some(Part::Tile(index)) => frame.dock.tiles.get(index).map(|tile| &tile.key),
                _ => None,
            };
            let interactable = frame.opacity >= 0.8;
            json!({
                "id": frame.dock.id,
                "edge": frame.dock.settings.edge,
                "auto_hide": frame.dock.settings.auto_hide,
                "reveal_progress": frame.opacity,
                "expanded": interactable,
                "trigger": rect(frame.handle),
                "rest_rect": rect(frame.dock.bounds),
                "rect": (frame.opacity > 0.0).then(|| frame.plate.intersection(self.profile.grid.bounds)).flatten().map(rect),
                "menu": interactable.then_some(rect(frame.menu)),
                "pages": frame.pages.filter(|_| interactable).map(|(back, next)| json!({"back": rect(back), "next": rect(next)})),
                "page": frame.page,
                "last_page": frame.last_page,
                "hovered": hot,
                "tiles": frame.tiles.iter().filter(|_| frame.opacity > 0.0).map(|tile| {
                    let projected = &frame.dock.tiles[tile.index];
                    let row = projected.entry.and_then(|id| self.entries.iter().find(|row| row.id == id));
                    json!({"key": projected.key, "render_id": projected.entry,
                        "icon": tile.image.intersection(self.profile.grid.bounds).map(rect),
                        "hit": interactable.then_some(rect(tile.cell)), "hot": tile.hot,
                        "folder": row.is_some_and(|row| row.folder), "name": row.map(|row| &row.name),
                        "artwork_rendered": projected.entry.is_some_and(|id| self.artwork.raster(id).is_some())})
                }).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>();
        json!({ "docks": docks, "unplaced_docks": self.geometry.docks.unplaced, "animation_timer_active": self.dock.timer.is_some() })
    }

    pub(in crate::window) fn dock_destination(
        &self,
        point: Point,
    ) -> Option<(BoxId, Option<TileKey>)> {
        if !self.content_visible() {
            return None;
        }
        let hit = self.dock.motion.hit(&self.geometry.docks, point)?;
        let source = self
            .dock
            .motion
            .frames(&self.geometry.docks)
            .find(|frame| frame.dock.id == hit.id)?;
        Some((
            hit.id,
            if hit.part == Part::Reveal {
                None
            } else {
                source.before_at(point)
            },
        ))
    }

    fn dock_target(&self, point: Point) -> Option<Target> {
        if let Some(hit) = self.dock.motion.hit(&self.geometry.docks, point) {
            return Some(match hit.part {
                Part::Plate => Target::Plate(hit.id),
                Part::Menu => Target::Menu(hit.id),
                Part::Reveal => Target::Reveal(hit.id),
                Part::Previous => Target::DockPage(hit.id, false),
                Part::Next => Target::DockPage(hit.id, true),
                Part::Tile(index) => {
                    let dock = self
                        .geometry
                        .docks
                        .docks
                        .iter()
                        .find(|dock| dock.id == hit.id)?;
                    Target::Tile(hit.id, dock.tiles.get(index)?.key.clone())
                }
            });
        }
        let panel = self.geometry.panel_at(point)?;
        if panel.resize.contains(point)
            || self
                .geometry
                .overflow_control
                .is_some_and(|rect| rect.contains(point))
        {
            return None;
        }
        if let Some((back, next)) = panel.pages {
            if back.contains(point) {
                return Some(Target::BoxPage(panel.id, false));
            }
            if next.contains(point) {
                return Some(Target::BoxPage(panel.id, true));
            }
        }
        if self
            .geometry
            .layers
            .chrome
            .iter()
            .any(|rect| rect.contains(point))
        {
            return None;
        }
        let painted = self.input.painted_hit(&self.hit_layout(), point);
        // Normal box members are painted after references. Padding is not a
        // layer: it is only a fallback when no real item is drawn here.
        if painted.is_some_and(|id| {
            self.geometry.boxed(id) && !self.geometry.references.contains_key(&id)
        }) {
            return None;
        }
        let tile = panel
            .decorations
            .iter()
            .rev()
            .find(|tile| tile.painted_at(point, &self.profile))
            .or_else(|| {
                painted
                    .is_none()
                    .then(|| {
                        panel
                            .decorations
                            .iter()
                            .rev()
                            .find(|tile| tile.padded_at(point))
                    })
                    .flatten()
            });
        tile.map(|tile| Target::Tile(panel.id, tile.key.clone()))
    }

    pub(in crate::window) fn hovered_box_decoration(&self) -> Option<(BoxId, TileKey)> {
        if !self.content_visible() || self.input.drag().is_some() {
            return None;
        }
        let Target::Tile(id, key) = self.dock_target(self.pointer?)? else {
            return None;
        };
        self.geometry
            .panels
            .iter()
            .any(|panel| panel.id == id)
            .then_some((id, key))
    }

    pub(in crate::window) fn dock_input(&mut self, event: Event) -> Option<Option<Intent>> {
        self.organizer.as_ref()?;
        match event {
            Event::Cancel | Event::Focus(false) => {
                self.dock.press = None;
                None
            }
            Event::LeftDown(at, _, _) | Event::RightDown(at)
                if !self.input.tracking() && self.organizer_press.is_none() =>
            {
                // An Agent edit can put a different file under a stationary
                // pointer before Windows has published the new frame.
                if self.dock.motion.take_invalidated_hover(at) {
                    self.input.reset_click_pair();
                    return Some(None);
                }
                let target = self.dock_target(at)?;
                if let Target::Tile(id, key) = &target
                    && self.geometry.panels.iter().find(|panel| panel.id == *id)
                        .and_then(|panel| panel.decorations.iter().find(|tile| tile.key == *key))
                        .and_then(|tile| tile.instance)
                        .is_some_and(|instance| {
                            self.input.selected().contains(&instance) && self.input.selected().len() > 1
                                || matches!(event, Event::LeftDown(_, mods, _) if mods.ctrl || mods.shift)
                        })
                {
                    // A grouped reference uses the same press/select route
                    // as a grouped member. Ordinary single-pin gestures keep
                    // their existing quick-open, menu and outbound contract.
                    return None;
                }
                self.input.reset_click_pair();
                self.dock.press = Some(Press {
                    target,
                    at,
                    right: matches!(event, Event::RightDown(_)),
                    dragged: false,
                });
                Some(None)
            }
            Event::Move(at, _) if self.dock.press.is_some() => {
                let press = self.dock.press.as_mut()?;
                press.dragged |= !press.right
                    && matches!(press.target, Target::Tile(_, _))
                    && self.profile.limits.dragged(press.at, at);
                Some(None)
            }
            Event::LeftUp(at, _, _) | Event::RightUp(at) if self.dock.press.is_some() => {
                let press = self.dock.press.take()?;
                if press.right != matches!(event, Event::RightUp(_)) {
                    return Some(None);
                }
                let target = self.dock_target(at);
                if press.dragged
                    || (!press.right
                        && matches!(press.target, Target::Tile(_, _))
                        && self.profile.limits.dragged(press.at, at))
                {
                    let Target::Tile(id, key) = press.target else {
                        return Some(None);
                    };
                    return Some(self.place_reference(id, key, at).map(Intent::Commit));
                }
                if target.as_ref() != Some(&press.target) {
                    return Some(None);
                }
                Some(match press.target {
                    Target::Tile(id, key) if press.right => Some(Intent::TileMenu(id, key, at)),
                    Target::Tile(id, key) => Some(Intent::Activate(id, key, at)),
                    Target::Menu(id) | Target::Plate(id) => Some(Intent::Menu(id, at)),
                    Target::Reveal(id) if press.right => Some(Intent::Menu(id, at)),
                    Target::DockPage(id, next) if !press.right => Some(Intent::DockPage(id, next)),
                    Target::BoxPage(id, forward) if !press.right => Some(Intent::BoxPage {
                        id,
                        forward,
                        drag_at: None,
                    }),
                    _ => None,
                })
            }
            Event::Move(at, _)
                if self.dock_target(at).is_some()
                    && !self.input.tracking()
                    && self.organizer_press.is_none() =>
            {
                self.hover = None;
                Some(None)
            }
            _ => None,
        }
    }

    pub(in crate::window) fn place_reference(
        &self,
        id: BoxId,
        key: TileKey,
        at: Point,
    ) -> Option<Command> {
        let Some((destination, mut before)) = self.dock_destination(at) else {
            let TileKey::Item { item } = &key else {
                return None;
            };
            if !self.geometry.panels.iter().any(|panel| panel.id == id) {
                return None;
            }
            return self
                .geometry
                .plan_box_reference(&self.profile, id, item, at)?
                .command;
        };
        if before.as_ref() == Some(&key) {
            before = None;
            if id == destination {
                return None;
            }
        }
        if id == destination {
            Some(Command::MoveContainerTile { id, key, before })
        } else if let TileKey::Item { item } = key {
            Some(Command::PinItems {
                id: destination,
                items: vec![item],
                sources: Vec::new(),
                before,
            })
        } else {
            None
        }
    }

    pub(in crate::window) fn box_reference_drag(&self) -> Option<(BoxId, &ItemId)> {
        let press = self
            .dock
            .press
            .as_ref()
            .filter(|press| press.dragged && !press.right)?;
        let Target::Tile(id, TileKey::Item { item }) = &press.target else {
            return None;
        };
        self.geometry
            .panels
            .iter()
            .any(|panel| panel.id == *id)
            .then_some((*id, item))
    }

    pub(in crate::window) fn dock_transfer_source(&self) -> Option<(BoxId, &Entry)> {
        self.dock.press.as_ref().filter(|press| press.dragged)?;
        self.dock_pressed_source()
    }

    pub(in crate::window) fn dock_pressed_source(&self) -> Option<(BoxId, &Entry)> {
        let press = self.dock.press.as_ref().filter(|press| !press.right)?;
        let Target::Tile(id, TileKey::Item { item }) = &press.target else {
            return None;
        };
        self.entries
            .iter()
            .find(|entry| entry.identity == *item)
            .map(|entry| (*id, entry))
    }
}

impl Target {
    fn id(&self) -> BoxId {
        match *self {
            Self::Plate(id)
            | Self::Menu(id)
            | Self::Reveal(id)
            | Self::DockPage(id, _)
            | Self::BoxPage(id, _)
            | Self::Tile(id, _) => id,
        }
    }
}

impl Window {
    pub(in crate::window) fn tick_dock(&self, window: HWND) {
        let Ok(mut model) = self.model.try_borrow_mut() else {
            return;
        };
        let changed = model.sync_dock(window);
        let settled = model.dock.timer.is_none();
        drop(model);
        if changed {
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
        if settled {
            self.report();
        }
    }
}

//! Read-only desktop semantics. The host supplies window state, names,
//! capabilities and fresh IDs; no live model or host handle enters the tree.
mod panels;
#[cfg(test)]
mod tests;

use super::{
    Desktop, Layer, Point, Rect,
    board::{PanelFrame, Part},
};
pub use panels::{Control, Controls, Key, PanelAction, Role, Tabs};
use std::{collections::HashMap, sync::Arc};

pub type Id = i32;
pub const ROOT: Id = 0;

/// The output viewport and its corresponding physical desktop origin.
/// DPI is already reflected in the frames. Only a translation is needed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Viewport {
    pub bounds: Rect,
    pub origin: Point,
}

impl Viewport {
    fn project(self, rect: Rect) -> Rect {
        let x = self.bounds.left - self.origin.x;
        let y = self.bounds.top - self.origin.y;
        Rect {
            left: rect.left + x,
            top: rect.top + y,
            right: rect.right + x,
            bottom: rect.bottom + y,
        }
    }

    fn desktop(self, point: Point) -> Point {
        Point {
            x: point.x - self.bounds.left + self.origin.x,
            y: point.y - self.bounds.top + self.origin.y,
        }
    }
}

pub struct Host {
    pub generation: u64,
    pub revision: u64,
    pub enabled: bool,
    pub visible: bool,
    pub panel_enabled: bool,
}

pub struct Item {
    pub name: String,
    pub enabled: bool,
    pub invokable: bool,
}

#[derive(PartialEq, Eq)]
pub struct View {
    pub generation: u64,
    pub revision: u64,
    pub enabled: bool,
    pub visible: bool,
    pub caption: Option<(usize, Rect)>,
    pub viewport: Viewport,
    pub panels: Arc<[PanelFrame]>,
    pub board: u64,
    pub panel_enabled: bool,
    pub icons: Vec<Icon>,
}

#[derive(PartialEq, Eq)]
pub struct Icon {
    pub index: usize,
    pub name: String,
    pub rect: Rect,
    pub native_image: Option<Rect>,
    pub layer: Layer,
    pub in_panel: bool,
    pub selected: bool,
    pub focused: bool,
    pub enabled: bool,
    pub invokable: bool,
}

impl View {
    /// Capture only addressable icons, in keyboard reading order. Panel frames
    /// stay in desktop coordinates so hit testing uses the exact painted shape.
    pub fn capture(
        desktop: &Desktop,
        viewport: Viewport,
        host: Host,
        previous: Option<&Self>,
        mut describe: impl FnMut(usize) -> Item,
    ) -> Self {
        let icons = desktop
            .visible_indices()
            .into_iter()
            .map(|index| {
                let f = desktop.icon_frame(index);
                let r = desktop
                    .board
                    .target(index)
                    .map_or(f.bounds, |target| target.bounds);
                let item = describe(index);
                Icon {
                    index,
                    name: item.name,
                    rect: viewport.project(r),
                    native_image: desktop.native_pixels().then(|| viewport.project(f.icon)),
                    layer: f.layer,
                    in_panel: desktop.board.owner(index).is_some(),
                    selected: f.selected,
                    focused: f.focused,
                    enabled: host.enabled && item.enabled,
                    invokable: item.invokable,
                }
            })
            .collect();
        let frames = desktop.board.frames();
        // A motion tick need not bump the board revision. Compare full frames
        // before sharing the existing names and slots on a paint-only update.
        let panels = if frames.is_empty() || !desktop.view().visible {
            Arc::default()
        } else if let Some(old) = previous.filter(|view| &*view.panels == frames) {
            Arc::clone(&old.panels)
        } else {
            frames.into()
        };
        Self {
            generation: host.generation,
            revision: host.revision,
            enabled: host.enabled,
            visible: host.visible,
            caption: desktop
                .caption_hit_area()
                .map(|(id, r)| (id, viewport.project(r))),
            viewport,
            board: desktop.board.revision(),
            panel_enabled: host.visible && !panels.is_empty() && host.panel_enabled,
            panels,
            icons,
        }
    }
}

/// Per-surface identity across snapshots. The correspondence is the same one
/// used by selection; a hidden or unmatched item permanently retires its ID.
#[derive(Default)]
pub struct Ids {
    icons: HashMap<usize, Id>,
}

impl Ids {
    pub fn remap(&mut self, mapping: &[Option<usize>]) {
        self.icons = mapping
            .iter()
            .enumerate()
            .filter_map(|(i, prev)| Some((i, *self.icons.get(&(*prev)?)?)))
            .collect();
    }
}

pub enum Direction {
    Parent,
    FirstChild,
    LastChild,
    NextSibling,
    PreviousSibling,
}

pub struct Tree {
    view: View,
    focus: Option<Id>,
    // Root order starts with all icons; tab children belong only to a strip.
    order: Vec<Id>,
    slots: HashMap<Id, usize>,
    controls: Controls,
}

impl Tree {
    pub fn unchanged(&self, view: &View, focused: bool) -> bool {
        self.view == *view && self.focus.is_some() == (focused && view.enabled)
    }

    /// Supply fresh, non-root IDs from one source for icons and panel controls.
    pub fn project(
        view: View,
        focused: bool,
        ids: &mut Ids,
        previous: Option<&Self>,
        mut next: impl FnMut() -> Id,
    ) -> Self {
        let mut order = Vec::with_capacity(view.icons.len());
        let mut slots = HashMap::with_capacity(view.icons.len());
        let focused = focused && view.enabled;
        let mut focus = focused.then_some(ROOT);
        for (i, item) in view.icons.iter().enumerate() {
            let id = *ids.icons.entry(item.index).or_insert_with(&mut next);
            if item.focused && focused {
                focus = Some(id);
            }
            slots.insert(id, i);
            order.push(id);
        }
        ids.icons.retain(|_, id| slots.contains_key(id));
        let controls = Controls::project(&view, previous, &mut order, next);
        for (i, &id) in order.iter().enumerate().skip(view.icons.len()) {
            slots.insert(id, i);
        }
        Self {
            view,
            focus,
            order,
            slots,
            controls,
        }
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn focus(&self) -> Option<Id> {
        self.focus
    }

    pub fn controls(&self) -> &Controls {
        &self.controls
    }

    pub fn children(&self) -> &[Id] {
        &self.order
    }

    pub fn icon_ids(&self) -> &[Id] {
        &self.order[..self.view.icons.len()]
    }

    pub fn selected(&self) -> impl Iterator<Item = Id> + '_ {
        self.view
            .icons
            .iter()
            .zip(&self.order)
            .filter_map(|(icon, &id)| icon.selected.then_some(id))
    }

    pub fn is_root_child(&self, id: Id) -> bool {
        self.slots.contains_key(&id)
    }

    pub fn contains(&self, id: Id) -> bool {
        id == ROOT || self.is_root_child(id) || self.controls.get(id).is_some()
    }

    pub fn item(&self, id: Id) -> Option<&Icon> {
        self.view.icons.get(*self.slots.get(&id)?)
    }

    /// A clipped envelope is not necessarily actionable at its centre.
    pub fn bounds(&self, id: Id) -> Option<Rect> {
        if id == ROOT {
            return Some(self.view.viewport.bounds);
        }
        if let Some(control) = self.controls.get(id) {
            return Some(control.rect);
        }
        self.item(id).map(|icon| icon.rect)
    }

    pub fn enabled(&self, id: Id) -> bool {
        self.view.enabled
            && (id == ROOT
                || self.item(id).is_some_and(|item| item.enabled)
                || self.view.panel_enabled && self.controls.get(id).is_some())
    }

    pub fn navigate(&self, id: Id, direction: Direction) -> Option<Id> {
        use Direction::*;
        let child = |children: &[Id]| match direction {
            FirstChild => children.first().copied(),
            LastChild => children.last().copied(),
            _ => None,
        };
        if id == ROOT {
            return child(&self.order);
        }
        let (siblings, i) = match self.controls.get(id).map(|c| &c.role) {
            Some(Role::Tab { parent, .. }) if matches!(direction, Parent) => return Some(*parent),
            Some(Role::Tab { parent, .. }) => {
                let tabs = &self.controls.tabs(*parent)?.children;
                (tabs, tabs.iter().position(|&child| child == id)?)
            }
            Some(Role::Strip(tabs)) if matches!(direction, FirstChild | LastChild) => {
                return child(&tabs.children);
            }
            _ => (&self.order, *self.slots.get(&id)?),
        };
        match direction {
            Parent => Some(ROOT),
            NextSibling => siblings.get(i + 1).copied(),
            PreviousSibling => siblings.get(i.checked_sub(1)?).copied(),
            _ => None,
        }
    }

    /// Empty space inside the viewport belongs to the root. Outside it the
    /// host has no fragment, even if a panel extends past the window edge.
    pub fn hit(&self, point: Point) -> Option<Id> {
        self.view
            .viewport
            .bounds
            .contains(point)
            .then(|| self.at(point))
    }

    fn at(&self, point: Point) -> Id {
        let id_of = |index| {
            self.view
                .icons
                .iter()
                .position(|i| i.index == index)
                .map_or(ROOT, |i| self.order[i])
        };
        // Board geometry stays in physical desktop coordinates. Translate
        // the probe once; reuse its exact rounded clipping and stack order.
        let global = self.view.viewport.desktop(point);
        if let Some(hit) = self.view.panels.iter().rev().find_map(|f| f.hit(global)) {
            return match hit.part {
                Part::Item(index) => id_of(index),
                _ => Key::from_hit(hit)
                    .and_then(|key| self.controls.id(key))
                    .unwrap_or(ROOT),
            };
        }
        if let Some((index, rect)) = self.view.caption
            && rect.contains(point)
        {
            return id_of(index);
        }
        // Reading order is independent of paint order. A single selection
        // may still be compact during a marquee or Ctrl+arrow navigation.
        self.view
            .icons
            .iter()
            .zip(&self.order)
            .filter(|(icon, _)| !icon.in_panel)
            .filter_map(|(icon, &id)| {
                let rank = icon
                    .layer
                    .rank(icon.index, icon.rect, icon.native_image, point)?;
                Some((rank, id))
            })
            .max()
            .map_or(ROOT, |(_, id)| id)
    }
}

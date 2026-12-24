//! A container is another projection of the existing item, not a second
//! listing. Its reserved desktop cell is only used again after release.
use super::*;
use crate::{
    AppResult,
    screens::Monitor,
    shelf::{PanelId, Workspace},
};
use board::{Part, Slot};

// Keep a collection's intent separate from the live selection. An OLE
// finish cancels the gesture, not the already committed collection.
#[derive(Clone)]
pub(super) struct Arrival {
    revision: u64,
    ids: Vec<usize>,
    focus: Option<usize>,
    anchor: Option<usize>,
}

impl Desktop {
    pub fn layout_items(&self) -> &[LayoutItem] {
        &self.items
    }

    /// Supplemental facts never mutate the Shell listing or the desktop's
    /// own size order, automatic rules, or persistent membership.
    pub fn update_folder_sizes(&mut self, updates: &[(usize, Option<u64>)]) {
        if !updates.is_empty() && self.board.update_sizes(&self.items, updates) {
            self.compact_titles.take();
            self.sync_board();
        }
    }

    pub fn display_name(&self, id: usize) -> &str {
        // Both text measurers preserve the full grapheme stream. Rejoin
        // wrapped runs lazily, never the lowercased LayoutItem search key.
        let labels = &self.grids[0].screen.labels;
        if let [name] = labels[id].as_slice() {
            return name;
        }
        &self
            .display_names
            .get_or_init(|| labels.iter().map(|l| l.concat()).collect())[id]
    }

    pub fn install_board(&mut self, workspace: Workspace, monitors: &[Monitor], animate: bool) {
        self.arriving = None;
        self.cancel();
        // Design belongs to this desktop's settings, not the workspace.
        // Startup restores it before installing the first shelf.
        let design = self.board.design();
        self.board = board::Board::new(workspace, &self.items, monitors, animate);
        self.board.set_design(design);
        self.clear_new_covers(None, &BTreeMap::new());
        self.compact_titles.take();
        self.sync_board();
    }

    pub fn set_workspace(&mut self, workspace: Workspace) {
        self.board.replace(workspace, &self.items);
        self.compact_titles.take();
        self.sync_board();
    }

    /// Rebuild from resolved identities only after a successful replacement,
    /// including the path where the measurement pass supplied a bare Desktop.
    pub(super) fn rebind_board(&mut self, prior: Option<(&Self, &[Option<usize>])>) {
        self.arriving = None;
        if !self.board.enabled() {
            return;
        }
        let monitors: Vec<_> = self
            .grids
            .iter()
            .map(|g| Monitor {
                id: g.screen.id.clone(),
                dpi: g.screen.physical_dpi,
                work: g.screen.work,
            })
            .collect();
        let before = self.board.change_displays(&monitors);
        if prior.is_some() {
            self.board.clear_sizes();
        }
        self.board.rebind(&self.items);
        if let Some(before) = before {
            self.clear_new_covers(prior, &before);
        }
        self.compact_titles.take();
        // Reapply after auto-sort, before pruning hidden selections. A
        // natural visible slot or a missing identity retires the exception.
        for id in std::mem::take(&mut self.created_spills) {
            self.avoid_panels_for_new_item(id);
        }
        self.sync_board();
    }

    fn clear_new_covers(
        &mut self,
        prior: Option<(&Self, &[Option<usize>])>,
        before: &BTreeMap<PanelId, Rect>,
    ) {
        if self.cells.is_empty() || !self.board.has_projection() {
            return;
        }
        let icons: Vec<_> = (0..self.cells.len())
            .filter(|&id| self.board.owner(id).is_none())
            .map(|id| {
                let previous =
                    prior.and_then(|(d, mapping)| mapping[id].map(|old| d.center(d.cells[old])));
                (self.desktop_ink(id), previous)
            })
            .collect();
        self.board.clear_new_covers(before, &icons);
    }

    pub fn can_target(&self, id: usize) -> bool {
        if !self.view.visible || id >= self.cells.len() {
            return false;
        }
        if self.board.owner(id).is_some() {
            return self.board.visible(id);
        }
        if self.board.frames().is_empty() {
            return true;
        }
        let g = self.geometry(id, self.cells[id], self.unfolded_panel());
        self.exposed(g.icon, g.label)
    }

    pub(super) fn exposed(&self, icon: Rect, label: Rect) -> bool {
        self.board.exposed(icon) || (label.bottom > label.top && self.board.exposed(label))
    }

    pub(super) fn targets(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.cells.len()).filter(|&id| self.can_target(id))
    }

    pub fn reveal_shelf(&mut self, panel: PanelId, ids: &[usize]) {
        let first = ids.first().copied();
        self.board.reveal(panel, first);
        if first.is_some() {
            self.selected.clear();
            self.focus = None;
            self.anchor = None;
            self.arriving = Some(Arrival {
                revision: self.board.revision(),
                ids: ids.to_vec(),
                focus: first,
                anchor: first,
            });
        }
        self.sync_board();
    }

    fn sync_arrival(&mut self) {
        let Some(mut arrival) = self.arriving.take() else {
            return;
        };
        if !self.view.visible || self.board.capturing() || self.board.revision() != arrival.revision
        {
            return;
        }
        arrival.ids.retain(|&id| {
            // A missing slot has left this viewport. Never select it later
            // just because the user scrolls back or reopens the tab.
            let Some(slot) = self.board.slot(id) else {
                return false;
            };
            if !self.can_target(id) {
                return slot.alpha < u8::MAX;
            }
            self.selected.insert(id);
            if arrival.focus == Some(id) {
                self.focus = Some(id);
                self.reading_focus = true;
            }
            if arrival.anchor == Some(id) {
                self.anchor = Some(id);
            }
            false
        });
        if !arrival.ids.is_empty() {
            self.arriving = Some(arrival);
        }
    }

    /// Visibility is also a command boundary. An in-flight OLE operation is
    /// different: it owns its original source set until commit or cancellation.
    pub fn sync_board(&mut self) {
        if !self.board.enabled() {
            return;
        }
        if self.pressed().is_some() {
            return;
        }
        let hidden: Vec<_> = self
            .selected
            .iter()
            .copied()
            .filter(|&id| !self.can_target(id))
            .collect();
        for id in hidden {
            self.selected.remove(&id);
        }
        self.focus = self.focus.filter(|&id| self.can_target(id));
        self.anchor = self.anchor.filter(|&id| self.can_target(id));
        self.sync_arrival();
        if self.focus.is_none() {
            self.reading_focus = false;
        }
        if !self.view.visible || self.board.capturing() || self.marquee().is_some() {
            self.hot = None;
        } else if let Some(part) = self.board.frames().iter().find_map(|p| p.hot) {
            self.hot = match part {
                Part::Item(id) if self.can_target(id) => Some(id),
                _ => None,
            };
        } else {
            self.hot = self
                .hot
                .filter(|&id| self.board.owner(id).is_none() && self.can_target(id));
        }
        if !self
            .selected
            .iter()
            .any(|&id| self.board.owner(id).is_none())
        {
            self.pinned_title = None;
        }
        self.painted_caption = self
            .painted_caption
            .filter(|&(id, _)| self.board.owner(id).is_none() && self.can_target(id));
    }

    /// Occlusion can move a menu anchor, but not an item's column or row.
    pub(super) fn projected_center(&self, id: usize) -> Point {
        self.board
            .slot(id)
            .map_or_else(|| self.center(self.cells[id]), |s| s.icon.middle())
    }

    pub(super) fn slot_frame(&self, slot: &Slot) -> Frame {
        let id = slot.id;
        let line_px = slot.label.map_or(0, |r| r.bottom - r.top);
        let label = slot.label.unwrap_or_else(|| {
            // A hidden name still needs a real, zero-area F2 / IME anchor.
            let x = slot.icon.middle().x;
            let y = slot.icon.bottom;
            Rect {
                left: x,
                top: y,
                right: x,
                bottom: y,
            }
        });
        Frame {
            id,
            dpi: slot.dpi,
            image_size: slot.image_size,
            layer: Layer::Cell,
            bounds: slot.bounds,
            icon: slot.icon,
            label,
            checkbox: None,
            line_px,
            lines: slot
                .label
                .map(|_| self.display_name(id).to_owned())
                .into_iter()
                .collect(),
            clipped: false,
            selected: self.selected.contains(&id),
            hot: self.hot == Some(id),
            focused: self.focus == Some(id),
            ghost: false,
        }
    }

    pub fn on_label(&self, id: usize, at: Point) -> bool {
        if self.hit(at) != Some(id) {
            return false;
        }
        if let Some(slot) = self.board.slot(id) {
            return slot.label.is_some_and(|r| r.contains(at));
        }
        self.labels_visible()
            && (self
                .caption_hit_area()
                .is_some_and(|(owner, r)| owner == id && r.contains(at))
                || self.icon_frame(id).label.contains(at))
    }

    pub(super) fn pressed_slots(&self) -> BTreeMap<usize, Slot> {
        if self.board.frames().is_empty() {
            return BTreeMap::new();
        }
        self.selected
            .iter()
            .filter_map(|&id| Some((id, *self.board.slot(id)?)))
            .collect()
    }

    pub(super) fn held_slots(&self) -> Option<&BTreeMap<usize, Slot>> {
        match &self.gesture {
            Some(Gesture::Item { slots, .. }) if !slots.is_empty() => Some(slots),
            _ => None,
        }
    }

    pub fn drag_icon(&self) -> Option<Rect> {
        let (id, _) = self.drag_origin()?;
        Some(
            self.held_slots()
                .and_then(|slots| slots.get(&id))
                .map_or_else(|| self.icon_frame(id).icon, |slot| slot.icon),
        )
    }

    pub fn shelf_drag(&self, p: Point) -> bool {
        self.view.visible
            && self.board.enabled()
            && self.dragging()
            && (self.board.hit(p).is_some()
                || self.held_slots().is_some()
                    && self.in_work_area(p)
                    && self.hit(p).is_none_or(|id| self.selected.contains(&id)))
    }

    /// Keep the gesture, not a fresh hit-test of the source, authoritative.
    /// The host stages this on a candidate Desktop before saving the board.
    pub fn drop_shelf(&mut self, p: Point) -> AppResult<()> {
        if !self.shelf_drag(p) {
            self.cancel();
            return Err("收纳拖动已失效".into());
        }
        let (id, origin) = self.drag_origin().expect("checked drag");
        let cells = (!self.view.auto && self.board.drop_target(p).is_none())
            .then(|| self.drag_cells(id, origin, p));
        let ids: Vec<_> = self.selection().collect();
        if let Err(error) = self.board.drop_items(&self.items, &ids, p) {
            self.cancel();
            return Err(error);
        }
        if let Some(cells) = cells {
            self.commit_drag(cells);
        }
        self.compact_titles.take();
        self.gesture = None;
        self.hide_preview = false;
        self.hot = self.hit(p);
        self.arriving = self.board.owner(id).map(|_| Arrival {
            revision: self.board.revision(),
            ids,
            focus: self.focus,
            anchor: self.anchor,
        });
        self.sync_board();
        Ok(())
    }
}

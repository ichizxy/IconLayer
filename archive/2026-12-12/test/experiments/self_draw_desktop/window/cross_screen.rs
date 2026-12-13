//! Routes a captured loose-icon gesture between our own physical workspaces.
//! The Shell's positions remain untouched. Only an accepted release publishes
//! a new per-screen catalogue; hover and cancellation only affect paint.
use super::*;
use crate::{
    desktop::NativeEntry,
    live::{Inventory, LiveHost},
};
use serde::{Deserialize, Serialize};
use std::rc::Weak;

#[derive(Clone, Serialize, Deserialize)]
struct Seat {
    monitor: [i32; 4],
    anchor: [i32; 2],
    witness: Option<organizer::ItemId>,
}
type Seats = BTreeMap<PathBuf, Seat>;
fn monitor(a: Area) -> [i32; 4] {
    let r = a.monitor;
    [r.left, r.top, r.right, r.bottom]
}
#[derive(Clone)]
struct Peer {
    hwnd: HWND,
    state: Weak<Window>,
    host: Rc<LiveHost>,
    area: Area,
}
pub(crate) struct Ghost {
    pub key: usize,
    pub raster: Raster,
    pub rect: Rect,
}
pub(super) struct Screens {
    inventory: Inventory,
    arrivals: arrivals::Pending,
    file: PathBuf,
    seats: RefCell<Seats>,
    peers: RefCell<Vec<Peer>>,
    hover: Cell<Option<(HWND, HWND)>>,
    // Hover is cleared on re-entry; the captured gesture still spans both screens.
    crossed: Cell<Option<HWND>>,
}
// The placement code shares this router's witnessed, per-monitor seat store.
#[path = "arrivals.rs"]
mod arrivals;
impl Screens {
    pub(super) fn load(inventory: Inventory, file: PathBuf) -> Result<Rc<Self>> {
        let seats = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Seats::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(Rc::new(Self {
            inventory,
            arrivals: Default::default(),
            file,
            seats: RefCell::new(seats),
            peers: RefCell::new(vec![]),
            hover: Cell::new(None),
            crossed: Cell::new(None),
        }))
    }
    pub(super) fn register(
        self: &Rc<Self>,
        hwnd: HWND,
        state: &Rc<Window>,
        host: Rc<LiveHost>,
        area: Area,
    ) {
        self.peers.borrow_mut().push(Peer {
            hwnd,
            state: Rc::downgrade(state),
            host,
            area,
        });
        state.model.borrow_mut().screens = Some(self.clone());
    }
    pub(super) fn project(&self, rows: &mut [NativeEntry], areas: &[Area]) {
        let seats = self.seats.borrow();
        for row in rows {
            if let Some(s) = seats.get(&row.path) {
                let p = Point {
                    x: s.anchor[0],
                    y: s.anchor[1],
                };
                if areas
                    .iter()
                    .any(|&a| monitor(a) == s.monitor && a.contains(p))
                    && s.witness
                        .as_ref()
                        .is_none_or(|key| arrivals::file_key(&row.path).as_ref() == Some(key))
                {
                    row.position = p;
                }
            }
        }
    }
    pub(super) fn rename(&self, old: &Path, new: &Path) -> Result<()> {
        if !self.seats.borrow().contains_key(old) {
            return Ok(());
        }
        let mut next = self.seats.borrow().clone();
        if let Some(seat) = next.remove(old) {
            next.insert(new.into(), seat);
        }
        self.save(next)
    }
    fn save(&self, seats: Seats) -> Result<()> {
        Workspace::write_atomic(&self.file, &serde_json::to_vec(&seats)?)?;
        self.seats.replace(seats);
        Ok(())
    }
    fn placement_mode(&self) -> organizer::DesktopPlacementMode {
        self.peers
            .borrow()
            .iter()
            .filter_map(|p| p.state.upgrade())
            .find_map(|w| {
                let m = w.model.try_borrow().ok()?;
                m.organizer.as_ref().map(|_| m.geometry.desktop_mode)
            })
            .unwrap_or_default()
    }

    fn end_gesture(&self, from: HWND) {
        if self.crossed.get() == Some(from) {
            self.crossed.set(None);
        }
        self.clear(from);
    }
    pub(super) fn dragging_from(&self, hwnd: HWND) -> bool {
        self.hover.get().is_some_and(|(from, _)| from == hwnd)
    }
    pub(super) fn follow_local_move(&self, m: &Model, changes: &[Placement]) -> Result<()> {
        let current = self.seats.borrow();
        if current.is_empty() {
            return Ok(());
        }
        let mut next = current.clone();
        let mut changed = false;
        for p in changes {
            if let Some(e) = m.entries.iter().find(|e| e.id == p.id)
                && let Some(seat) = next.get_mut(&e.path)
                && seat.monitor == monitor(m.area)
            {
                seat.anchor = [
                    m.area.work.left + p.cell.x + m.profile.inset.x,
                    m.area.work.top + p.cell.y,
                ];
                changed = true;
            }
        }
        drop(current);
        if changed {
            self.save(next)?;
        }
        Ok(())
    }
    fn clear(&self, source: HWND) {
        if let Some((from, to)) = self.hover.get()
            && from == source
        {
            self.hover.set(None);
            if let Some(w) = self
                .peers
                .borrow()
                .iter()
                .find(|p| p.hwnd == to)
                .and_then(|p| p.state.upgrade())
            {
                if let Ok(mut m) = w.model.try_borrow_mut() {
                    for g in std::mem::take(&mut m.visiting) {
                        m.render.remove_icon(g.key);
                    }
                }
                unsafe {
                    let _ = InvalidateRect(Some(to), None, false);
                    let _ = InvalidateRect(Some(from), None, false);
                }
            }
        }
    }
    fn release_back_on_source(&self, source: &Window, at: Point) -> Result<bool> {
        let mode = self.placement_mode();
        let mut m = source.model.borrow_mut();
        if !m.content_visible()
            || !m.loose_selection()
            || m.geometry.panel_at(at).is_some()
            || m.dock_furniture_at(at)
            || m.input.painted_hit(&m.hit_layout(), at).is_some()
        {
            return Ok(false); // Preserve the normal icon, box and Dock target routes.
        }
        let Some(delta) = m.input.organized_drag(at, m.profile.limits) else {
            return Ok(false);
        };
        let selected = m.input.selected();
        let mut ids = Vec::new();
        let mut cells = Vec::new();
        for v in m.visuals.iter().filter(|v| selected.contains(&v.item.id)) {
            if !m
                .entries
                .iter()
                .any(|e| e.id == v.item.id && e.external.is_none())
            {
                return Ok(false);
            }
            ids.push(v.item.id);
            cells.push(Point {
                x: v.item.cell.x + delta.x,
                y: v.item.cell.y + delta.y,
            });
        }
        if ids.len() != selected.len() {
            return Ok(false);
        }
        let Some(anchor) = ids
            .iter()
            .position(|id| Some(*id) == m.input.pressed_drag_item())
        else {
            return Ok(false);
        };
        let Some(landing) = release_cells(&m, at, mode, cells[anchor], &cells, selected) else {
            return Ok(true);
        };
        let changes: Vec<_> = ids
            .into_iter()
            .zip(landing)
            .map(|(id, cell)| Placement { id, cell })
            .collect();
        if m.organizer.is_some() {
            let items = changes
                .iter()
                .map(|p| organizer::DesktopPlacement {
                    item: m
                        .entries
                        .iter()
                        .find(|e| e.id == p.id)
                        .unwrap()
                        .identity
                        .clone(),
                    pixels: organizer::DesktopPixels {
                        x: p.cell.x,
                        y: p.cell.y,
                        dpi: m.profile.dpi,
                    },
                })
                .collect();
            m.commit_organizer(organizer::Command::PlaceDesktopItems {
                items,
                grid_stack: BTreeSet::new(),
            })?;
            self.follow_local_move(&m, &changes)?;
        } else {
            m.reorder(&changes)?;
        }
        Ok(true)
    }
    fn handle(
        &self,
        from: HWND,
        source: &Window,
        point: Point,
        release: bool,
        receiver: HWND,
    ) -> Result<bool> {
        let mode = self.placement_mode();
        let peers = self.peers.borrow();
        let Some(to) = peers
            .iter()
            .find(|p| p.hwnd == receiver && p.hwnd != from)
            .cloned()
        else {
            drop(peers);
            self.clear(from);
            return Ok(false);
        };
        let Some(origin) = peers.iter().find(|p| p.hwnd == from).cloned() else {
            return Ok(false);
        };
        drop(peers);
        let Some(dest) = to.state.upgrade() else {
            return Ok(false);
        };
        let m = source.model.borrow();
        let Some(delta) = m.input.organized_drag(point, m.profile.limits) else {
            return Ok(false);
        };
        let at = screen(from, point);
        let at = Point {
            x: at.x - to.area.work.left,
            y: at.y - to.area.work.top,
        };
        let mut t = dest.model.borrow_mut();
        // A different application never reaches here. Foreign boxes, Dock and
        // physical folder targets are not loose-desktop destinations either.
        let valid = t.content_visible()
            && !dest.busy.get()
            && !t.tracking()
            && t.profile.grid.bounds.contains(at)
            && t.geometry.panel_at(at).is_none()
            && !t.dock_furniture_at(at)
            && t.input.painted_hit(&t.hit_layout(), at).is_none();
        let pressed = m.input.pressed_drag_item().unwrap();
        let mut members = Vec::new();
        for &id in m.input.selected() {
            let Some(entry) = m
                .entries
                .iter()
                .find(|e| e.id == id && e.external.is_none())
            else {
                break;
            };
            if m.geometry.boxed(id) {
                break;
            }
            let Some(v) = m.visuals.iter().find(|v| v.item.id == id) else {
                break;
            };
            let scale = |v: i32| {
                (i64::from(v) * i64::from(t.profile.dpi) / i64::from(m.profile.dpi)) as i32
            };
            let cell = Point {
                x: at.x + scale(v.icon.left - (point.x - delta.x)) - t.profile.inset.x,
                y: at.y + scale(v.icon.top - (point.y - delta.y)) - t.profile.inset.y,
            };
            members.push((entry, cell));
        }
        if members.len() != m.input.selected().len() || !t.content_visible() || (release && !valid)
        {
            drop(t);
            drop(m);
            self.clear(from);
            return Ok(true);
        }
        self.crossed.set(Some(from));
        if !release {
            if self.hover.get() != Some((from, to.hwnd)) {
                drop(t);
                self.clear(from);
                t = dest.model.borrow_mut();
                self.hover.set(Some((from, to.hwnd)));
                unsafe {
                    let _ = InvalidateRect(Some(from), None, false);
                }
                for (i, (entry, cell)) in members.iter().enumerate() {
                    let raster = m.artwork.raster(entry.id).unwrap_or(&entry.icon).clone();
                    let key = usize::MAX - i;
                    t.render.replace_icon(key, &raster)?;
                    let rect = Visual::icon_rect(*cell, &t.profile);
                    t.visiting.push(Ghost { key, raster, rect });
                }
            } else {
                for (i, (_, cell)) in members.iter().enumerate() {
                    let rect = Visual::icon_rect(*cell, &t.profile);
                    t.visiting[i].rect = rect;
                }
            }
            unsafe {
                let _ = InvalidateRect(Some(to.hwnd), None, false);
            }
            if !valid {
                unsafe {
                    let _ = SetCursor(LoadCursorW(None, IDC_NO).ok());
                }
            }
            return Ok(true);
        }
        let anchor = members.iter().find(|(e, _)| e.id == pressed).unwrap().1;
        let cells: Vec<_> = members.iter().map(|(_, c)| *c).collect();
        let landing = release_cells(&t, at, mode, anchor, &cells, &BTreeSet::new())
            .ok_or("目标屏没有容纳选区的空位")?;
        let mut next = self.seats.borrow().clone();
        let mut rows = self.inventory.borrow().clone();
        let mut placements = vec![];
        for ((entry, _), cell) in members.iter().zip(landing) {
            let row = rows
                .iter_mut()
                .find(|r| r.path == entry.path && origin.area.contains(r.position))
                .ok_or("拖动源已改变")?;
            let p = Point {
                x: to.area.work.left + cell.x + t.profile.inset.x,
                y: to.area.work.top + cell.y,
            };
            let witness = row
                .filesystem
                .then(|| crate::host::observe_file(&row.path))
                .flatten()
                .map(|o| o.key);
            next.insert(
                row.path.clone(),
                Seat {
                    monitor: monitor(to.area),
                    anchor: [p.x, p.y],
                    witness,
                },
            );
            row.position = p;
            placements.push((row.path.clone(), cell));
        }
        let selection = m.input.selection_checkpoint();
        let old_ids = members.iter().map(|(e, _)| e.id).collect::<Vec<_>>();
        drop(t);
        drop(m);
        let prepare = |state: &Window, host: &LiveHost| -> Result<PreparedReload> {
            let m = state.model.borrow();
            m.prepare_reload(|size, ids| {
                host.reconcile_entries(&rows, size, ids, &m.entries, &BTreeSet::new(), &mut vec![])
            })
        };
        let a = prepare(source, &origin.host)?;
        let mut b = prepare(&dest, &to.host)?;
        let mut rebind = BTreeMap::new();
        let mut items = vec![];
        for ((path, cell), old) in placements.iter().zip(old_ids) {
            let e = b
                .entries
                .iter()
                .find(|e| &e.path == path && e.external.is_none())
                .ok_or("目标屏未接收图标")?;
            rebind.insert(old, e.id);
            items.push(organizer::DesktopPlacement {
                item: e.identity.clone(),
                pixels: organizer::DesktopPixels {
                    x: cell.x,
                    y: cell.y,
                    dpi: dest.model.borrow().profile.dpi,
                },
            });
        }
        if let Some(ws) = &mut b.organizer {
            ws.apply(organizer::Command::PlaceDesktopItems {
                items,
                grid_stack: BTreeSet::new(),
            })?;
            b.projection = dest.model.borrow().project(&b.entries, Some(ws))?;
        }
        if !rebind
            .values()
            .all(|id| b.projection.visuals.iter().any(|v| v.item.id == *id))
        {
            return Err("目标屏无法显示整组选区".into());
        }
        source.model.borrow().persist_reload(&a)?;
        dest.model.borrow().persist_reload(&b)?;
        self.save(next)?;
        self.inventory.replace(rows);
        self.clear(from);
        for (state, host, prepared) in [(source, &origin.host, a), (&*dest, &to.host, b)] {
            let mut m = state.model.borrow_mut();
            m.commit_catalogue(prepared);
            host.install_external(&m.entries);
        }
        let mut target = dest.model.borrow_mut();
        target.input.restore_selection(selection);
        target.input.rebind_selection(&rebind);
        drop(target);
        unsafe {
            let _ = InvalidateRect(Some(to.hwnd), None, false);
            keys::SetFocus(to.hwnd.0);
        }
        Ok(true)
    }
}
// Work in the destination's physical client coordinates. Grid uses the tile
// containing the button-up, not the top-left of the dragged artwork. Free uses
// the scaled grip. Only an unavailable landing searches neighbouring slots.
fn release_cells(
    m: &Model,
    at: Point,
    mode: organizer::DesktopPlacementMode,
    anchor: Point,
    members: &[Point],
    moving_here: &BTreeSet<usize>,
) -> Option<Vec<Point>> {
    let p = &m.profile;
    let group_at = |seat: Point| {
        let cells: Vec<_> = members
            .iter()
            .map(|c| Point {
                x: seat.x + c.x - anchor.x,
                y: seat.y + c.y - anchor.y,
            })
            .collect();
        cells
            .iter()
            .all(|&c| {
                let r = Visual::icon_rect(c, p);
                r.intersection(p.grid.bounds) == Some(r)
                    && m.visuals.iter().all(|v| {
                        moving_here.contains(&v.item.id) || r.intersection(v.icon).is_none()
                    })
                    && m.geometry
                        .panels
                        .iter()
                        .all(|b| r.intersection(b.rect).is_none())
                    && m.geometry
                        .docks
                        .docks
                        .iter()
                        .all(|d| r.intersection(d.bounds).is_none())
            })
            .then_some(cells)
    };
    if mode == organizer::DesktopPlacementMode::Free {
        // At the monitor edge keep the group's painted icons visible; losing a
        // few pixels to the edge must not turn a free drag into a grid drop.
        let mut dx = (i32::MIN, i32::MAX);
        let mut dy = dx;
        let bounds = p.grid.bounds;
        for &c in members {
            let r = Visual::icon_rect(c, p);
            dx = (
                dx.0.max(bounds.left - r.left),
                dx.1.min(bounds.right - r.right),
            );
            dy = (
                dy.0.max(bounds.top - r.top),
                dy.1.min(bounds.bottom - r.bottom),
            );
        }
        if dx.0 <= dx.1
            && dy.0 <= dy.1
            && let Some(cells) = group_at(Point {
                x: anchor.x + 0.clamp(dx.0, dx.1),
                y: anchor.y + 0.clamp(dy.0, dy.1),
            })
        {
            return Some(cells);
        }
    }
    let mut slots: Vec<_> = organization::grid_slots(p).collect();
    slots.sort_by_key(|c| {
        let dx = 2 * (i64::from(at.x) - i64::from(c.x)) + 1 - i64::from(p.grid.step.x);
        let dy = 2 * (i64::from(at.y) - i64::from(c.y)) + 1 - i64::from(p.grid.step.y);
        (dx * dx + dy * dy, c.y, c.x)
    });
    slots.into_iter().find_map(group_at)
}
impl Window {
    pub(super) fn clear_screen_hover(&self, hwnd: HWND) {
        let screens = self.model.try_borrow().ok().and_then(|m| m.screens.clone());
        if let Some(s) = screens {
            s.end_gesture(hwnd)
        }
    }
    pub(super) fn cross_screen_input(&self, window: HWND, event: Event) -> bool {
        let Some(s) = self.model.try_borrow().ok().and_then(|m| m.screens.clone()) else {
            return false;
        };
        let (p, up) = match event {
            Event::Move(p, _) => (p, false),
            Event::LeftUp(p, _, _) => (p, true),
            Event::LeftDown(..)
            | Event::Focus(false)
            | Event::Cancel
            | Event::Key(Key::Escape, _) => {
                s.end_gesture(window);
                return false;
            }
            _ => return false,
        };
        if unsafe { keys::GetCapture() } != window.0 {
            s.end_gesture(window);
            return false;
        }
        let result = if in_client(window, p) {
            s.clear(window);
            if !up || s.crossed.get() != Some(window) {
                return false;
            }
            s.release_back_on_source(self, p)
        } else {
            let receiver = unsafe { WindowFromPoint(screen(window, p)) };
            s.handle(window, self, p, up, receiver)
        };
        if up {
            s.end_gesture(window);
        }
        let handled = match result {
            Ok(v) => v,
            Err(e) => {
                eprintln!("跨屏摆放：{e}");
                s.clear(window);
                true
            }
        };
        if handled && up {
            self.cancel_client_gestures(window, true);
            unsafe {
                if keys::GetCapture() == window.0 {
                    keys::ReleaseCapture();
                }
            }
        }
        handled
    }
}

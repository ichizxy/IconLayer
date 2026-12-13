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
pub(super) const SEATS_FILE: &str = "desktop-screen-positions.json";

fn read_seats(path: &Path) -> Result<Option<Seats>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}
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
/// The selection and physical grab point survive promotion to native OLE.
#[derive(Clone)]
pub(super) struct ScreenGrip {
    origin: Point,
    anchor: usize,
    ids: BTreeSet<usize>,
    selection: crate::input::Selection,
}

impl ScreenGrip {
    pub(super) fn capture(m: &Model, point: Point, delta: Point) -> Option<Self> {
        Some(Self {
            origin: Point {
                x: point.x - delta.x,
                y: point.y - delta.y,
            },
            anchor: m.input.pressed_drag_item()?,
            ids: m.input.selected().clone(),
            selection: m.input.selection_checkpoint(),
        })
    }
}

struct CrossCells {
    at: Point,
    items: Vec<(usize, Point)>,
}

impl CrossCells {
    fn translate(m: &Model, t: &Model, grip: &ScreenGrip, at: Point) -> Option<Self> {
        let scale =
            |v: i32| (i64::from(v) * i64::from(t.profile.dpi) / i64::from(m.profile.dpi)) as i32;
        let items = grip
            .ids
            .iter()
            .map(|&id| {
                let visual = m.visuals.iter().find(|v| v.item.id == id)?;
                Some((
                    id,
                    Point {
                        x: at.x + scale(visual.icon.left - grip.origin.x) - t.profile.inset.x,
                        y: at.y + scale(visual.icon.top - grip.origin.y) - t.profile.inset.y,
                    },
                ))
            })
            .collect::<Option<_>>()?;
        Some(Self { at, items })
    }

    fn landing(
        &self,
        t: &Model,
        mode: organizer::DesktopPlacementMode,
        grip: &ScreenGrip,
    ) -> Option<Vec<(usize, Point)>> {
        let anchor = self.items.iter().find(|(id, _)| *id == grip.anchor)?.1;
        let cells = self.items.iter().map(|(_, cell)| *cell).collect::<Vec<_>>();
        let landing = release_cells(t, self.at, mode, anchor, &cells, &BTreeSet::new())?;
        Some(self.items.iter().map(|&(id, _)| id).zip(landing).collect())
    }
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
    pub(super) fn load(
        inventory: Inventory,
        file: PathBuf,
        legacy: Option<&Path>,
    ) -> Result<Rc<Self>> {
        let seats = match read_seats(&file)? {
            Some(seats) => seats,
            None => legacy
                .map(read_seats)
                .transpose()?
                .flatten()
                .unwrap_or_default(),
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
                m.workspace.as_ref().map(|_| m.geometry.desktop_mode)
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
            || m.over_overflow(at)
            || m.input.painted_hit(&m.hit_layout(), at).is_some()
        {
            return Ok(false); // Leave native icon drops to Shell.
        }
        let Some(delta) = m.input.organized_drag(at, m.profile.limits) else {
            return Ok(false);
        };
        let selected = m.input.selected();
        let mut ids = Vec::new();
        let mut cells = Vec::new();
        for v in m.visuals.iter().filter(|v| selected.contains(&v.item.id)) {
            if !m.entries.iter().any(|e| e.id == v.item.id) {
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
        if m.workspace.is_some() {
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
            m.commit_layout(organizer::Command::PlaceDesktopItems {
                items,
                grid_stack: BTreeSet::new(),
            })?;
            self.follow_local_move(&m, &changes)?;
        } else {
            m.reorder(&changes)?;
        }
        Ok(true)
    }
    fn live_peer(&self, hwnd: HWND) -> Option<(Peer, Rc<Window>)> {
        let peer = self.peers.borrow().iter().find(|p| p.hwnd == hwnd)?.clone();
        let state = peer.state.upgrade()?;
        let owner = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        (owner == Rc::as_ptr(&state) as isize).then_some((peer, state))
    }

    pub(super) fn outbound_source(&self, from: HWND, receiver: HWND) -> Option<Rc<Window>> {
        if from == receiver {
            return None;
        }
        self.live_peer(receiver)?;
        let (_, source) = self.live_peer(from)?;
        Some(source)
    }

    fn target_point(to: &Peer, screen: POINT) -> Point {
        Point {
            x: screen.x - to.area.work.left,
            y: screen.y - to.area.work.top,
        }
    }

    fn accepts_crossing(dest: &Window, t: &Model, at: Point) -> bool {
        t.content_visible()
            && !dest.busy.get()
            && !t.tracking()
            && t.profile.grid.bounds.contains(at)
            && !t.over_overflow(at)
            && t.input.painted_hit(&t.hit_layout(), at).is_none()
    }

    fn paint_crossing(
        &self,
        from: HWND,
        source: &Window,
        to: HWND,
        dest: &Window,
        cells: &[(usize, Point)],
    ) -> Result<()> {
        let first = self.hover.get() != Some((from, to));
        if first {
            self.clear(from);
        }
        let m = source.model.borrow();
        let mut t = dest.model.borrow_mut();
        if first {
            let mut ghosts = Vec::with_capacity(cells.len());
            for (i, &(id, cell)) in cells.iter().enumerate() {
                let entry = m
                    .entries
                    .iter()
                    .find(|row| row.id == id)
                    .ok_or("拖动源已改变")?;
                let raster = m.artwork.raster(id).unwrap_or(&entry.icon).clone();
                let key = usize::MAX - i;
                let rect = Visual::icon_rect(cell, &t.profile);
                t.render.replace_icon(key, &raster)?;
                ghosts.push(Ghost { key, raster, rect });
            }
            self.hover.set(Some((from, to)));
            t.visiting = ghosts;
            unsafe {
                let _ = InvalidateRect(Some(from), None, false);
            }
        } else {
            let rects = cells
                .iter()
                .map(|&(_, cell)| Visual::icon_rect(cell, &t.profile))
                .collect::<Vec<_>>();
            for (rect, ghost) in rects.into_iter().zip(&mut t.visiting) {
                ghost.rect = rect;
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(to), None, false);
        }
        Ok(())
    }

    fn outbound_landing(
        &self,
        from: HWND,
        receiver: HWND,
        point: POINT,
        grip: &ScreenGrip,
    ) -> Option<Vec<(usize, Point)>> {
        let mode = self.placement_mode();
        let (_, source) = self.live_peer(from)?;
        let (to, dest) = self.live_peer(receiver)?;
        if !dest.transfer.try_borrow().ok()?.as_ref()?.lease().valid() {
            return None;
        }
        let m = source.model.try_borrow().ok()?;
        let t = dest.model.try_borrow().ok()?;
        let at = Self::target_point(&to, point);
        if !m.content_visible() || !Self::accepts_crossing(&dest, &t, at) {
            return None;
        }
        CrossCells::translate(&m, &t, grip, at)?.landing(&t, mode, grip)
    }

    pub(super) fn can_offer_outbound(
        &self,
        from: HWND,
        receiver: HWND,
        point: POINT,
        grip: &ScreenGrip,
    ) -> bool {
        from != receiver && self.outbound_landing(from, receiver, point, grip).is_some()
    }

    pub(super) fn show_outbound_hover(
        &self,
        from: HWND,
        receiver: HWND,
        point: POINT,
        grip: &ScreenGrip,
    ) -> Result<()> {
        let Some(cells) = self.outbound_landing(from, receiver, point, grip) else {
            self.leave_outbound_peer(from, receiver);
            return Ok(());
        };
        if let (Some((_, source)), Some((_, dest))) =
            (self.live_peer(from), self.live_peer(receiver))
        {
            self.paint_crossing(from, &source, receiver, &dest, &cells)?;
        }
        Ok(())
    }

    pub(super) fn clear_outbound(&self, from: HWND) {
        self.clear(from);
    }

    pub(super) fn leave_outbound_peer(&self, from: HWND, receiver: HWND) {
        if self.hover.get() == Some((from, receiver)) {
            self.clear(from);
        }
    }

    pub(super) fn commit_outbound(
        &self,
        from: HWND,
        receiver: HWND,
        point: POINT,
        grip: &ScreenGrip,
        witnesses: &BTreeMap<usize, organizer::ItemId>,
        sources_valid: impl FnOnce() -> bool,
    ) -> Result<bool> {
        if from == receiver {
            return Ok(false);
        }
        let Some(cells) = self.outbound_landing(from, receiver, point, grip) else {
            return Ok(false);
        };
        let Some((origin, source)) = self.live_peer(from) else {
            return Ok(false);
        };
        let Some((to, dest)) = self.live_peer(receiver) else {
            return Ok(false);
        };
        let Some(lease) = dest
            .transfer
            .try_borrow()
            .ok()
            .and_then(|reg| reg.as_ref().map(|r| r.lease()))
        else {
            return Ok(false);
        };
        self.commit_crossing(&origin, &source, &to, &dest, grip, cells, witnesses, || {
            lease.valid() && sources_valid()
        })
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
        if from == receiver {
            return Ok(false);
        }
        let Some((to, dest)) = self.live_peer(receiver) else {
            self.clear(from);
            return Ok(false);
        };
        let Some((origin, _)) = self.live_peer(from) else {
            return Ok(false);
        };
        let m = source.model.borrow();
        let Some(grip) = m
            .input
            .organized_drag(point, m.profile.limits)
            .and_then(|delta| ScreenGrip::capture(&m, point, delta))
        else {
            return Ok(false);
        };
        let t = dest.model.borrow();
        let at = Self::target_point(&to, screen(from, point));
        let valid = Self::accepts_crossing(&dest, &t, at);
        let frame = CrossCells::translate(&m, &t, &grip, at)
            .filter(|_| t.content_visible() && (!release || valid));
        let Some(frame) = frame else {
            drop(t);
            drop(m);
            self.clear(from);
            return Ok(true);
        };
        self.crossed.set(Some(from));
        if !release {
            drop(t);
            drop(m);
            self.paint_crossing(from, source, receiver, &dest, &frame.items)?;
            if !valid {
                unsafe {
                    let _ = SetCursor(LoadCursorW(None, IDC_NO).ok());
                }
            }
            return Ok(true);
        }
        let cells = frame
            .landing(&t, mode, &grip)
            .ok_or("目标屏没有容纳选区的空位")?;
        drop(t);
        drop(m);
        self.commit_crossing(
            &origin,
            source,
            &to,
            &dest,
            &grip,
            cells,
            &BTreeMap::new(),
            || true,
        )?;
        Ok(true)
    }

    fn commit_crossing(
        &self,
        origin: &Peer,
        source: &Window,
        to: &Peer,
        dest: &Window,
        grip: &ScreenGrip,
        cells: Vec<(usize, Point)>,
        witnesses: &BTreeMap<usize, organizer::ItemId>,
        valid: impl FnOnce() -> bool,
    ) -> Result<bool> {
        let m = source.model.borrow();
        let t = dest.model.borrow();
        let mut next = self.seats.borrow().clone();
        let mut rows = self.inventory.borrow().clone();
        let mut placements = vec![];
        for (id, cell) in cells {
            let entry = m
                .entries
                .iter()
                .find(|row| row.id == id)
                .ok_or("拖动源已改变")?;
            let row = rows
                .iter_mut()
                .find(|r| r.path == entry.path && origin.area.contains(r.position))
                .ok_or("拖动源已改变")?;
            let p = Point {
                x: to.area.work.left + cell.x + t.profile.inset.x,
                y: to.area.work.top + cell.y,
            };
            // Match the on-disk lookup's directory-entry identity, not
            // the narrower catalogue observation or the reparse target.
            let witness = witnesses.get(&id).cloned().or_else(|| {
                row.filesystem
                    .then(|| arrivals::file_key(&row.path))
                    .flatten()
            });
            next.insert(
                row.path.clone(),
                Seat {
                    monitor: monitor(to.area),
                    anchor: [p.x, p.y],
                    witness,
                },
            );
            row.position = p;
            placements.push((id, row.path.clone(), cell));
        }
        drop(t);
        drop(m);
        let prepare = |state: &Window, host: &LiveHost| -> Result<PreparedReload> {
            let m = state.model.borrow();
            m.prepare_reload(|size, ids| {
                host.reconcile_entries(&rows, size, ids, &m.entries, &BTreeSet::new(), &mut vec![])
            })
        };
        let a = prepare(source, &origin.host)?;
        let mut b = prepare(dest, &to.host)?;
        let mut rebind = BTreeMap::new();
        let mut items = vec![];
        for (old, path, cell) in &placements {
            let e = b
                .entries
                .iter()
                .find(|e| &e.path == path)
                .ok_or("目标屏未接收图标")?;
            rebind.insert(*old, e.id);
            items.push(organizer::DesktopPlacement {
                item: e.identity.clone(),
                pixels: organizer::DesktopPixels {
                    x: cell.x,
                    y: cell.y,
                    dpi: dest.model.borrow().profile.dpi,
                },
            });
        }
        if let Some(ws) = &mut b.workspace {
            ws.apply(organizer::Command::PlaceDesktopItems {
                items,
                grid_stack: BTreeSet::new(),
            })?;
            b.projection = dest.model.borrow().project(&b.entries, Some(ws))?;
        }
        if !placements.iter().all(|(old, _, cell)| {
            b.projection
                .visuals
                .iter()
                .any(|v| v.item.id == rebind[old] && v.item.cell == *cell)
        }) {
            return Err("目标屏无法显示整组选区".into());
        }
        // Icon/Shell providers can pump messages during preparation.
        if !valid() {
            return Ok(false);
        }
        let writes = [
            source.model.borrow().pending_reload_write(&a)?,
            dest.model.borrow().pending_reload_write(&b)?,
            Some(desktop_layout::StateWrite::new(
                &self.file,
                serde_json::to_vec(&next)?,
            )),
        ];
        desktop_layout::StateWrite::write_crossing(writes.into_iter().flatten().collect())?;
        self.seats.replace(next);
        self.inventory.replace(rows);
        self.clear(origin.hwnd);
        for (state, prepared) in [(source, a), (dest, b)] {
            let mut m = state.model.borrow_mut();
            m.commit_catalogue(prepared);
        }
        let mut target = dest.model.borrow_mut();
        target.input.restore_selection(grip.selection.clone());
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
                        .overflow_control
                        .is_none_or(|control| r.intersection(control).is_none())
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
    let mut slots: Vec<_> = desktop_layout::grid_slots(p).collect();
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

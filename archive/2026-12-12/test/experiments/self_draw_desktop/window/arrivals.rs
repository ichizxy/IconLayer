//! Presentation receipts for Shell operations on the loose desktop. Never make
//! a global "put the next icon here" promise: the desktop has other writers.
use super::*;
use shell::drag_drop::{DropReceipt, placement_trace};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, btree_map::Entry},
    ffi::OsString,
    io,
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy)]
struct Anchor {
    monitor: [i32; 4],
    point: Point, // physical work-area coordinates, captured before Shell UI
    mode: organizer::DesktopPlacementMode,
    first: bool, // additional items use nearby free seats
}
pub(in crate::window) struct Site {
    screens: Rc<Screens>,
    anchor: Anchor,
}
struct Directory {
    path: PathBuf,
    before: Names,
}
type Names = BTreeSet<OsString>;
fn contents(path: &Path) -> io::Result<Names> {
    fs::read_dir(path)?
        .map(|e| e.map(|e| e.file_name()))
        .collect()
}

#[derive(Default)]
struct DestinationScans(BTreeMap<PathBuf, Names>);
impl DestinationScans {
    fn read(&mut self, path: &Path) -> io::Result<&Names> {
        // All pending receipts in this settle pass see the same directory.
        // The cache never survives a pass, even while InOperation stays true.
        match self.0.entry(path.to_owned()) {
            Entry::Occupied(snapshot) => Ok(snapshot.into_mut()),
            Entry::Vacant(slot) => Ok(slot.insert(contents(path)?)),
        }
    }
}
impl Directory {
    fn begin(dir: &Path) -> Option<Self> {
        Some(Self {
            before: contents(dir).ok()?,
            path: dir.into(),
        })
    }
    fn added(&self, path: &Path) -> bool {
        path.parent() == Some(self.path.as_path())
            && path
                .file_name()
                .is_some_and(|name| !self.before.contains(name))
    }
    fn additions<'a>(&'a self, current: &'a Names) -> impl Iterator<Item = PathBuf> + 'a {
        current
            .difference(&self.before)
            .map(|name| self.path.join(name))
    }
}

pub(super) fn file_key(path: &Path) -> Option<organizer::ItemId> {
    shell::drag_drop::EntryWitness::read(path)
        .ok()
        .map(|w| w.into_key())
}

struct Source {
    path: PathBuf,
    key: Option<organizer::ItemId>,
    fingerprint: Option<(bool, u64, SystemTime)>,
}
fn fingerprint(path: &Path) -> Option<(bool, u64, SystemTime)> {
    let m = fs::symlink_metadata(path).ok()?;
    Some((m.is_dir(), m.len(), m.modified().ok()?))
}
impl Source {
    fn matches(&self, candidate: &Path, effect: DROPEFFECT) -> bool {
        if effect == DROPEFFECT_LINK {
            return shell::shortcut_targets(candidate, &self.path);
        }
        if self
            .key
            .as_ref()
            .is_some_and(|k| file_key(candidate).as_ref() == Some(k))
        {
            return true; // same-volume move, even if the conflict dialog renamed it
        }
        // A native optimized MOVE may return NONE. Only the actual moved
        // identity proves that case; NONE is also returned for a cancelled menu.
        if effect == DROPEFFECT_NONE {
            return false;
        }
        let exact = self.path.file_name() == candidate.file_name();
        if exact && self.fingerprint.is_some_and(|(dir, _, _)| dir) && candidate.is_dir() {
            return true;
        }
        // Only claim an alternate copy name if both its source stem and file
        // metadata agree. Never use a localized "Copy" suffix as an identity.
        let related = self.path.extension() == candidate.extension()
            && self
                .path
                .file_stem()
                .zip(candidate.file_stem())
                .is_some_and(|(s, c)| {
                    let (s, c) = (s.to_string_lossy(), c.to_string_lossy());
                    c.strip_prefix(s.as_ref())
                        .and_then(|tail| tail.strip_prefix(" ("))
                        .and_then(|tail| tail.strip_suffix(')'))
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                });
        (exact || related)
            && self.fingerprint.is_some()
            && fingerprint(candidate) == self.fingerprint
    }
}
struct Transfer {
    target: Directory,
    sources: Vec<Source>,
}
impl Transfer {
    fn reconcile(
        &mut self,
        effect: DROPEFFECT,
        recheck: Recheck,
        scans: Option<&mut DestinationScans>,
    ) -> Vec<PathBuf> {
        if let (Recheck::Shareable, Some(scans)) = (recheck, scans) {
            return scans
                .read(&self.target.path)
                .map(|current| self.take_results(effect, current))
                .unwrap_or_default();
        }
        contents(&self.target.path)
            .map(|current| self.take_results(effect, &current))
            .unwrap_or_default()
    }

    fn take_results(&mut self, effect: DROPEFFECT, current: &Names) -> Vec<PathBuf> {
        let mut added: BTreeSet<_> = self.target.additions(current).collect();
        if added.is_empty() {
            return Vec::new();
        }
        // Reserve exact names first, so "A (2)" in a multi-selection cannot
        // be misattributed to a conflicting copy of "A".
        let mut results: Vec<_> = self
            .sources
            .iter()
            .map(|s| {
                let path = self.target.path.join(s.path.file_name()?);
                (added.contains(&path) && s.matches(&path, effect))
                    .then(|| added.take(&path))
                    .flatten()
            })
            .collect();
        for (source, slot) in self
            .sources
            .iter()
            .zip(&mut results)
            .filter(|(_, s)| s.is_none())
        {
            let mut matches = added.iter().filter(|p| source.matches(p, effect));
            if let Some(path) = matches.next().cloned()
                && matches.next().is_none()
            {
                *slot = added.take(&path);
            }
        }
        let mut matched = results.iter();
        self.sources.retain(|_| matched.next().unwrap().is_none());
        let paths: Vec<_> = results.into_iter().flatten().collect();
        self.target.before.extend(
            paths
                .iter()
                .filter_map(|path| path.file_name())
                .map(OsString::from),
        );
        paths
    }
}

struct PendingTransfer {
    at: Anchor,
    op: Transfer,
    receipt: DropReceipt,
    settle: SettleWindow,
}

enum Recheck {
    Shareable,
    Independent,
}

#[derive(Default)]
struct SettleWindow(Option<Instant>);
impl SettleWindow {
    fn step(&mut self, pending: bool, now: Instant) -> Option<Recheck> {
        if let Some(until) = self.0 {
            // A receipt may be on its last permitted observation. An older
            // peer's snapshot cannot substitute for this last directory read.
            return (now <= until).then_some(Recheck::Independent);
        }
        if pending {
            return Some(Recheck::Shareable);
        }
        // Start the settling window after (not during) an async copy.
        self.0 = Some(now + Duration::from_secs(5));
        Some(Recheck::Independent)
    }
}
type Batch = (Anchor, Vec<PathBuf>);
#[derive(Default)]
pub(super) struct Pending {
    transfers: RefCell<Vec<PendingTransfer>>,
    // Store confirmed identities, not just reusable names, across view refreshes.
    ready: RefCell<Vec<(Anchor, Vec<(PathBuf, organizer::ItemId)>)>>,
    menu: RefCell<Option<(usize, Anchor, Directory, Option<Instant>)>>,
    fresh: RefCell<BTreeMap<PathBuf, (organizer::ItemId, [i32; 4], Point)>>,
}

impl Window {
    pub(in crate::window) fn arrival_site(&self, point: POINT) -> Option<Site> {
        let screens = self.model.try_borrow().ok()?.screens.clone()?;
        let peers = screens.peers.borrow();
        let at = Point {
            x: point.x,
            y: point.y,
        };
        let peer = peers.iter().find(|p| {
            let w = p.area.work;
            (w.left..w.right).contains(&at.x) && (w.top..w.bottom).contains(&at.y)
        })?;
        let mode = screens.placement_mode();
        let anchor = Anchor {
            monitor: monitor(peer.area),
            point: Point {
                x: at.x - peer.area.work.left,
                y: at.y - peer.area.work.top,
            },
            mode,
            first: true,
        };
        drop(peers);
        Some(Site { screens, anchor })
    }

    pub(in crate::window) fn watch_creation(&self, point: POINT) -> Option<Creation> {
        let site = self.arrival_site(point)?;
        let reg = self.transfer.borrow();
        let dir = Directory::begin(&reg.as_ref()?.wallpaper.as_ref()?.0)?;
        Some(Creation { site, dir })
    }

    pub(in crate::window) fn keyboard_creation(&self, hwnd: HWND) -> Option<Creation> {
        let mut at = POINT::default();
        if unsafe { GetCursorPos(&mut at) }.is_ok()
            && let Some(w) = self.watch_creation(at)
        {
            return Some(w);
        }
        let m = self.model.borrow();
        let at = m
            .pointer
            .filter(|p| m.profile.grid.bounds.contains(*p))
            .unwrap_or(m.profile.grid.origin);
        drop(m);
        self.watch_creation(screen(hwnd, at))
    }
}

pub(in crate::window) struct Creation {
    site: Site,
    dir: Directory,
}
impl Creation {
    pub(in crate::window) fn folder_created(self) {
        // The successful NewFolder verb creates a directory under its bound
        // folder. If multiple directories appeared, we cannot attribute one.
        let current = contents(&self.dir.path).unwrap_or_default();
        let dirs: Vec<_> = self
            .dir
            .additions(&current)
            .filter(|p| p.is_dir())
            .collect();
        if dirs.len() == 1 {
            self.site.screens.confirm((self.site.anchor, dirs));
        }
    }
    pub(in crate::window) fn menu_sent(self, token: usize) {
        self.site
            .screens
            .arrivals
            .menu
            .replace(Some((token, self.site.anchor, self.dir, None)));
    }
}
impl Site {
    pub(in crate::window) fn drop_files(
        self,
        dir: &Path,
        items: Vec<shell::drag_drop::ShellItem>,
    ) -> Option<Box<dyn FnOnce(DropReceipt)>> {
        let target = Directory::begin(dir)?;
        let sources: Vec<_> = items
            .into_iter()
            .filter(|i| i.filesystem)
            .map(|i| Source {
                key: file_key(&i.path),
                fingerprint: fingerprint(&i.path),
                path: i.path,
            })
            .collect();
        if sources.is_empty() {
            return None;
        }
        placement_trace(format_args!(
            "observe client=({}, {}) mode={:?} sources={}",
            self.anchor.point.x,
            self.anchor.point.y,
            self.anchor.mode,
            sources.len()
        ));
        let op = Transfer { target, sources };
        Some(Box::new(move |receipt| {
            self.screens.advance_transfer(
                PendingTransfer {
                    at: self.anchor,
                    op,
                    receipt,
                    settle: SettleWindow::default(),
                },
                None,
            );
        }))
    }
}
impl Screens {
    fn advance_transfer(
        &self,
        mut transfer: PendingTransfer,
        scans: Option<&mut DestinationScans>,
    ) {
        // Explorer can keep its async flag set after moving the file. The
        // witnessed directory entry, not EndOperation, is the placement event.
        let pending = transfer.receipt.pending();
        let now = Instant::now();
        let effect = if pending {
            transfer.receipt.negotiated
        } else {
            transfer.receipt.performed()
        };
        let Some(recheck) = transfer.settle.step(pending, now) else {
            return;
        };
        let results = transfer.op.reconcile(effect, recheck, scans);
        placement_trace(format_args!(
            "reconcile async={pending} effect={} found={} remaining={}",
            effect.0,
            results.len(),
            transfer.op.sources.len()
        ));
        if !results.is_empty() {
            self.confirm((transfer.at, results));
            transfer.at.first = false;
        }
        if transfer.op.sources.is_empty() {
            return;
        }
        // The Explorer worker and the directory notification can outlive Drop,
        // even when InOperation is false. Keep the original point and identities.
        self.arrivals.transfers.borrow_mut().push(transfer);
    }

    fn confirm(&self, (at, paths): Batch) {
        let rows: Vec<_> = paths
            .into_iter()
            .filter_map(|p| {
                let key = file_key(&p)?;
                Some((p, key))
            })
            .collect();
        placement_trace(format_args!("confirmed={}", rows.len()));
        if !rows.is_empty() {
            self.arrivals.ready.borrow_mut().push((at, rows));
        }
    }
    pub(in crate::window) fn menu_returned(&self, token: usize) {
        if let Some((t, _, _, until)) = self.arrivals.menu.borrow_mut().as_mut()
            && *t == token
        {
            *until = Some(Instant::now() + Duration::from_secs(4));
        }
    }
    pub(in crate::window) fn settle_arrivals(
        &self,
        selected: impl FnOnce() -> Option<PathBuf>,
    ) -> Result<bool> {
        // A COM selection/query may dispatch messages: never hold UI state
        // borrowed across it, and don't replace a newly opened menu's token.
        let watching = self
            .arrivals
            .menu
            .borrow()
            .as_ref()
            .and_then(|(t, _, _, u)| u.map(|u| (*t, u)));
        if let Some((token, until)) = watching {
            let selected = (Instant::now() <= until).then(selected).flatten();
            let mut menu = self.arrivals.menu.borrow_mut();
            if let Some((t, at, d, _)) = menu.as_ref()
                && token == *t
            {
                if let Some(path) = selected.filter(|p| d.added(p)) {
                    self.confirm((*at, vec![path]));
                    menu.take();
                } else if Instant::now() >= until {
                    menu.take();
                }
            }
        }
        let mut scans = DestinationScans::default();
        for transfer in self.arrivals.transfers.take() {
            self.advance_transfer(transfer, Some(&mut scans));
        }
        let ready = self.arrivals.ready.take();
        if ready.is_empty() {
            return Ok(false);
        }
        let mut next = self.seats.borrow().clone();
        let mut fresh = self.arrivals.fresh.borrow().clone();
        let mut changed = false;
        for (at, paths) in ready {
            let Some(w) = self
                .peers
                .borrow()
                .iter()
                .find(|p| monitor(p.area) == at.monitor)
                .and_then(|p| p.state.upgrade())
            else {
                continue;
            };
            let m = w.model.borrow();
            let p = &m.profile;
            let incoming: BTreeSet<_> = paths.iter().map(|(p, _)| p).collect();
            let arrivals: BTreeSet<_> = m
                .entries
                .iter()
                .filter(|e| incoming.contains(&e.path))
                .map(|e| e.id)
                .collect();
            let mut occupied: Vec<_> = m
                .visuals
                .iter()
                .filter(|v| !arrivals.contains(&v.item.id))
                .map(|v| v.icon)
                .collect();
            let furniture: Vec<_> = m
                .geometry
                .panels
                .iter()
                .map(|b| b.rect)
                .chain(m.geometry.docks.docks.iter().map(|d| d.bounds))
                .collect();
            occupied.extend(
                fresh
                    .values()
                    .filter(|(_, mon, _)| *mon == at.monitor)
                    .map(|(_, _, cell)| Visual::icon_rect(*cell, p)),
            );
            let mut placement = Landing {
                profile: p,
                at,
                occupied,
                furniture,
                slots: None,
            };
            for (path, key) in paths {
                if file_key(&path).as_ref() != Some(&key) {
                    continue;
                }
                let Some(cell) = placement.next() else {
                    break;
                };
                placement_trace(format_args!("saved cell=({},{})", cell.x, cell.y));
                next.insert(
                    path.clone(),
                    Seat {
                        monitor: at.monitor,
                        witness: Some(key.clone()),
                        anchor: [
                            m.area.work.left + cell.x + p.inset.x,
                            m.area.work.top + cell.y,
                        ],
                    },
                );
                fresh.insert(path, (key, at.monitor, cell));
                changed = true;
            }
        }
        if changed {
            self.save(next)?;
            self.arrivals.fresh.replace(fresh);
        }
        Ok(changed)
    }

    pub(in crate::window) fn apply_arrival_pixels(
        &self,
        m: &Model,
        update: &mut PreparedReload,
    ) -> Result<()> {
        let Some(ws) = &mut update.organizer else {
            return Ok(());
        };
        let fresh = self.arrivals.fresh.borrow();
        if fresh.is_empty() {
            return Ok(());
        }
        let items: Vec<_> = update
            .entries
            .iter()
            .filter(|e| e.external.is_none())
            .filter_map(|e| {
                let (key, mon, cell) = fresh.get(&e.path)?;
                if *mon != monitor(m.area) || file_key(&e.path).as_ref() != Some(key) {
                    return None;
                }
                Some(organizer::DesktopPlacement {
                    item: e.identity.clone(),
                    pixels: organizer::DesktopPixels {
                        x: cell.x,
                        y: cell.y,
                        dpi: m.profile.dpi,
                    },
                })
            })
            .collect();
        if !items.is_empty() {
            ws.remember_desktop_arrivals(&items)?;
            update.projection = m.project(&update.entries, Some(ws))?;
            if !shell::drag_drop::placement_tracing() {
                return Ok(());
            }
            for item in &items {
                if let Some(e) = update.entries.iter().find(|e| e.identity == item.item)
                    && let Some(v) = update.projection.visuals.iter().find(|v| v.item.id == e.id)
                {
                    placement_trace(format_args!(
                        "projected cell=({},{}) icon=({}, {})",
                        v.item.cell.x, v.item.cell.y, v.icon.left, v.icon.top
                    ));
                }
            }
        }
        Ok(())
    }
    pub(in crate::window) fn catalogue_committed(&self, rows: &[NativeEntry]) {
        let mut fresh = self.arrivals.fresh.borrow_mut();
        if fresh.is_empty() {
            return;
        }
        for row in rows {
            fresh.remove(&row.path);
            if fresh.is_empty() {
                return;
            }
        }
        fresh.retain(|p, _| p.exists());
    }
}

#[cfg(test)]
#[path = "arrivals/tests.rs"]
mod tests;

type RankedSlots = BinaryHeap<Reverse<(i64, i32, i32)>>;

struct Landing<'a> {
    profile: &'a Profile,
    at: Anchor,
    occupied: Vec<Rect>,
    furniture: Vec<Rect>,
    slots: Option<RankedSlots>,
}
impl Landing<'_> {
    fn next(&mut self) -> Option<Point> {
        let p = self.profile;
        let b = p.grid.bounds;
        let at = self.at.point;
        let first = self.at.first;
        let cell = if first
            && self.at.mode == organizer::DesktopPlacementMode::Free
            && b.right - b.left >= p.icon
            && b.bottom - b.top >= p.icon + p.inset.y
        {
            // A neighbouring label or a partially overlapping icon must not
            // turn a free wallpaper release into a grid search.
            Point {
                x: (at.x - p.icon / 2).clamp(b.left, b.right - p.icon) - p.inset.x,
                y: (at.y - p.icon / 2 - p.inset.y).clamp(b.top, b.bottom - p.icon - p.inset.y),
            }
        } else {
            let slots = self.slots.get_or_insert_with(|| {
                // Rank by the centre of the cell, with the original y/x
                // tiebreak. Heapify once; inspect only the best remaining seats.
                let step = p.grid.step;
                organization::grid_slots(p)
                    .map(|c| {
                        let dx = 2 * (i64::from(at.x) - i64::from(c.x)) + 1 - i64::from(step.x);
                        let dy = 2 * (i64::from(at.y) - i64::from(c.y)) + 1 - i64::from(step.y);
                        Reverse((dx * dx + dy * dy, c.y, c.x))
                    })
                    .collect()
            });
            loop {
                let Reverse((_, y, x)) = slots.pop()?;
                let cell = Point { x, y };
                let icon = Visual::icon_rect(cell, p);
                if self
                    .furniture
                    .iter()
                    .any(|r| icon.intersection(*r).is_some())
                {
                    continue;
                }
                // Rejected slots stay rejected: occupancy only grows and
                // later items use the stricter, non-overlapping rule.
                if if first {
                    !self.occupied.contains(&icon)
                } else {
                    icon.intersection(b) == Some(icon)
                        && self
                            .occupied
                            .iter()
                            .all(|r| icon.intersection(*r).is_none())
                } {
                    break cell;
                }
            }
        };
        self.at.first = false;
        self.occupied.push(Visual::icon_rect(cell, p));
        Some(cell)
    }
}

//! A preferred position is a user decision. A Cell is only its current
//! projection; in particular a temporarily disconnected monitor is not a move.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub struct ObjectKey {
    pub identity: Vec<u8>,
    pub leaf: Vec<u8>,
}

// This is only a reason to keep a reservation, never a usable object key.
// Without a verified parent we must defer every possible namesake.
#[derive(Clone, Debug)]
pub struct UnresolvedLeaf {
    pub parent_prefix: Option<Vec<u8>>,
    pub leaf: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct LayoutItem {
    pub key: Option<ObjectKey>,
    pub unresolved_leaf: Option<UnresolvedLeaf>,
    pub name: String,
    pub kind: String,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub size: IconSize,
    pub auto: bool,
    pub grid: bool,
    pub visible: bool,
    pub sort: Option<Sort>,
}
impl Default for View {
    fn default() -> Self {
        Self {
            size: IconSize::Medium,
            auto: false,
            grid: true,
            visible: true,
            sort: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Home {
    pub screen: String,
    pub work: Rect,
    pub physical: u32,
    pub measured: u32,
    pub col: i32,
    pub row: i32,
    pub dx: i32,
    pub dy: i32,
}

impl Home {
    pub fn new(screen: &Screen, cell: Cell) -> Self {
        Self {
            screen: screen.id.clone(),
            work: screen.work,
            physical: screen.physical_dpi,
            measured: screen.dpi,
            col: cell.col,
            row: cell.row,
            dx: cell.dx,
            dy: cell.dy,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutRecord {
    pub(super) view: View,
    // The wire order is the reservation order, not snapshot enumeration.
    // It survives both file renames and a changed initial listing order.
    pub(super) rows: Vec<(ObjectKey, Home)>,
    pub(super) focus: Option<ObjectKey>,
}

impl LayoutRecord {
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// Wire order, so companion archive sections can refer to a row without
    /// duplicating its identity or assuming snapshot enumeration order.
    pub fn keys(&self) -> impl Iterator<Item = &ObjectKey> {
        self.rows.iter().map(|(key, _)| key)
    }

    pub fn view(&self) -> View {
        self.view
    }

    // Match hard links by exact leaf first. Only a single unmatched name
    // on both sides can follow a rename; never use a path alone.
    fn mapping(
        &self,
        items: &[LayoutItem],
        priority: &mut [usize],
    ) -> (Vec<Option<usize>>, Pending) {
        let mut exact: HashMap<_, _> = self
            .rows
            .iter()
            .enumerate()
            .map(|(n, (k, _))| (k, n))
            .collect();
        let mut map: Vec<_> = items
            .iter()
            .map(|item| exact.remove(item.key.as_ref()?))
            .collect();
        let mut pending = Pending::default();
        let mut pending_order = HashMap::new();
        let unresolved = unresolved(items);
        let mut candidates = HashMap::new();
        for (n, (key, home)) in self.rows.iter().enumerate() {
            if !exact.contains_key(key) {
                continue;
            }
            // Count *all* unmatched old names, including pending ones.
            // Deferring one hard link cannot turn another into a unique
            // rename candidate, in either reservation order.
            let candidate = candidates
                .entry(&key.identity)
                .and_modify(|v| *v = None)
                .or_insert(Some(n));
            if let Some(id) = unresolved(key) {
                *candidate = None;
                pending_order.entry(id).or_insert(n);
                pending
                    .entry(id)
                    .or_default()
                    .push((key.clone(), home.clone()));
            }
        }
        let mut unique = BTreeSet::new();
        for (item, old) in items.iter().zip(&map) {
            if old.is_none()
                && let Some(key) = &item.key
                && !unique.insert(&key.identity)
            {
                candidates.remove(&key.identity);
            }
        }
        for (item, old) in items.iter().zip(&mut map) {
            if old.is_none()
                && let Some(key) = &item.key
            {
                *old = candidates.remove(&key.identity).flatten();
            }
        }
        priority.sort_by_key(|&id| {
            map[id]
                .or_else(|| pending_order.get(&id).copied())
                .unwrap_or(usize::MAX)
        });
        (map, pending)
    }
}

// A placeholder is only a position in reservation order. Keep the original
// object keys detached from its temporary home, selection and focus. Multiple
// roots may contain the same leaf; only the full key can redeem a reservation.
pub(super) type Pending = HashMap<usize, Vec<(ObjectKey, Home)>>;

fn unresolved(items: &[LayoutItem]) -> impl Fn(&ObjectKey) -> Option<usize> + '_ {
    let mut by_leaf = HashMap::new();
    for (id, item) in items.iter().enumerate() {
        if let Some(missing) = &item.unresolved_leaf {
            by_leaf
                .entry(missing.leaf.as_slice())
                .or_insert_with(Vec::new)
                .push((missing.parent_prefix.as_deref(), id));
        }
    }
    move |key| {
        let mut unknown = None;
        for &(parent, id) in by_leaf.get(key.leaf.as_slice())? {
            match parent {
                Some(prefix) if key.identity.starts_with(prefix) => return Some(id),
                None => unknown = Some(id),
                _ => {}
            }
        }
        unknown
    }
}

// The live desktop and both history stacks share immutable snapshots. Each
// plan owns its projection option so a reflow can forget it independently.
#[derive(Clone)]
struct Plan {
    view: View,
    follow: bool,
    spacing: Option<(u16, u16)>,
    homes: Arc<[Option<Home>]>,
    pending: Arc<Pending>,
    priority: Arc<[usize]>,
    // Exact undo is possible within an unchanged projection, even for a
    // temporary monitor that has no durable ID. Never serialize this.
    projection: Option<Arc<Vec<Cell>>>,
}

#[derive(Clone, Default)]
pub(super) struct History {
    undo: Vec<Plan>,
    redo: Vec<Plan>,
}

impl History {
    pub(super) fn forget_projection(&mut self) {
        for plan in self.undo.iter_mut().chain(&mut self.redo) {
            plan.projection = None;
        }
    }
}

impl Desktop {
    pub fn listed(items: Vec<LayoutItem>, view: View) -> Self {
        Self {
            items: items.into(),
            view,
            ..Self::default()
        }
    }

    pub fn view(&self) -> View {
        self.view
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn focus(&self) -> Option<usize> {
        self.focus.filter(|&id| self.can_target(id))
    }
    pub fn clear_history(&mut self) {
        self.history = History::default();
    }

    pub fn record(&self) -> LayoutRecord {
        let mut focus = None;
        let mut rows = Vec::new();
        for &i in self.priority.iter() {
            if let Some(deferred) = self.pending.get(&i) {
                rows.extend(deferred.iter().cloned());
            }
            if let Some(key) = self.items.get(i).and_then(|item| item.key.as_ref())
                && let Some(home) = &self.homes[i]
                && !home.screen.starts_with("transient:")
            {
                rows.push((key.clone(), home.clone()));
                if Some(i) == self.focus {
                    focus = Some(key.clone());
                }
            }
        }
        LayoutRecord {
            view: self.view,
            rows,
            focus,
        }
    }

    pub fn restore(&mut self, record: &LayoutRecord) -> Result<(), String> {
        if self.items.len() != self.cells.len() || self.grids.is_empty() {
            return Err("位置记录没有对应的项目清单".into());
        }
        self.change_size(record.view.size)?;
        self.restore_rows(record);
        self.project(None);
        self.sync_board();
        Ok(())
    }

    pub(super) fn restore_rows(&mut self, record: &LayoutRecord) {
        self.cancel();
        self.clear_history();
        self.view = record.view;
        self.selected.clear();
        self.focus = None;
        let (mapping, pending) = record.mapping(&self.items, Arc::make_mut(&mut self.priority));
        self.pending = Arc::new(pending);
        let homes = Arc::make_mut(&mut self.homes);
        for (id, prev) in mapping.into_iter().enumerate() {
            homes[id] = prev.map(|old| {
                let (key, home) = &record.rows[old];
                if Some(key) == record.focus.as_ref() {
                    self.focus = Some(id);
                }
                home.clone()
            });
        }
        self.anchor = self.focus;
    }

    pub(super) fn retry_pending(&mut self, prior: &Self, rank: &[usize], order: &mut [usize]) {
        if prior.pending.is_empty() {
            return;
        }
        let exact: HashMap<_, _> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(id, item)| Some((item.key.as_ref()?, id)))
            .collect();
        let unresolved = unresolved(&self.items);
        for &old in prior.priority.iter() {
            let Some(rows) = prior.pending.get(&old) else {
                continue;
            };
            for (key, home) in rows {
                if let Some(&id) = exact.get(key) {
                    if self.homes[id].is_none() {
                        Arc::make_mut(&mut self.homes)[id] = Some(home.clone());
                        order[id] = rank[old];
                    }
                } else if let Some(id) = unresolved(key) {
                    Arc::make_mut(&mut self.pending)
                        .entry(id)
                        .or_default()
                        .push((key.clone(), home.clone()));
                    order[id] = order[id].min(rank[old]);
                }
            }
        }
    }

    // Sorting acts on the already assigned screen of each object. The item
    // indices, focus, anchor and image/selection ownership never change.
    pub(super) fn sorted(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.cells.len()).collect();
        if self.items.is_empty() {
            return order;
        }
        let sort = self.view.sort.unwrap_or(Sort::Name);
        sort_indices(&mut order, &self.items, sort, false);
        order
    }

    fn plan(&self) -> Plan {
        Plan {
            view: self.view,
            follow: self.icon_size().is_none(),
            spacing: self.spacing,
            homes: self.homes.clone(),
            pending: self.pending.clone(),
            priority: self.priority.clone(),
            projection: Some(Arc::new(self.cells.clone())),
        }
    }

    fn changed(&mut self, prior: Plan) -> bool {
        if prior.view == self.view
            && prior.follow == self.icon_size().is_none()
            && prior.spacing == self.spacing
            && prior.homes == self.homes
            && prior.pending == self.pending
            && prior.priority == self.priority
            && prior.projection.as_deref() == Some(&self.cells)
        {
            return false;
        }
        if self.history.undo.len() == 16 {
            self.history.undo.remove(0);
        }
        self.history.undo.push(prior);
        self.history.redo.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    fn remember(&mut self, id: usize, manual: bool) {
        let cell = self.cells[id];
        let screen = &self.grids[cell.screen].screen;
        if self.native.is_none() && screen.id.starts_with("transient:") {
            return;
        }
        if !manual
            && self.homes[id]
                .as_ref()
                .is_some_and(|h| !self.grids[cell.screen].can_remember(h))
        {
            return;
        }
        Arc::make_mut(&mut self.homes)[id] = Some(Home::new(screen, cell));
    }

    pub(super) fn remember_visible(&mut self) {
        for id in 0..self.cells.len() {
            self.remember(id, false);
        }
    }

    pub(super) fn remember_arrangement(&mut self, order: &[usize]) {
        if self.native.is_some() || self.view.auto || self.view.sort.is_none() {
            self.remember_visible();
            return;
        }
        // A one-shot sort owns local slots even at reduced scale. For
        // guests, reorder only the slots they already own on each display.
        self.priority = order.into();
        let mut guests: HashMap<_, (Vec<_>, Vec<_>)> = HashMap::new();
        for &id in order {
            let screen = &self.grids[self.cells[id].screen].screen;
            if screen.id.starts_with("transient:") {
                continue;
            }
            let slot = &mut Arc::make_mut(&mut self.homes)[id];
            if let Some(home) = slot.take_if(|h| h.screen != screen.id) {
                let (ids, slots) = guests.entry(home.screen.clone()).or_default();
                ids.push(id);
                slots.push(home);
            } else {
                self.remember(id, true);
            }
        }
        for (ids, mut slots) in guests.into_values() {
            slots.sort_by_key(|h| (h.col, h.row, h.dx, h.dy));
            for (id, home) in ids.into_iter().zip(slots) {
                Arc::make_mut(&mut self.homes)[id] = Some(home);
            }
        }
    }

    pub(super) fn commit_drag(&mut self, cells: Vec<Cell>) {
        if self.view.auto || self.cells == cells {
            return;
        }
        let prior = self.plan();
        let before = self.replace_cells(cells);
        self.view.sort = None;
        // Displacement can be temporary; promoting just the moved selection
        // leaves a guest's original monitor and the other homes recoverable.
        Arc::make_mut(&mut self.priority).sort_by_key(|&i| {
            !(self.selected.contains(&i)
                && before[i] != self.cells[i]
                && !self.grids[self.cells[i].screen]
                    .screen
                    .id
                    .starts_with("transient:"))
        });
        for (i, &c) in before.iter().enumerate() {
            if c == self.cells[i] {
                continue;
            }
            // Keep the home of a displaced temporary guest. Only a drag of
            // the guest itself can transfer its ownership to another display.
            if self.selected.contains(&i)
                || self.homes[i].as_ref().is_some_and(|h| {
                    self.grids[c.screen].can_remember(h) && h.col == c.col && h.row == c.row
                })
            {
                self.remember(i, true);
            }
        }
        self.changed(prior);
    }

    /// A measured Explorer size (e.g. 74 px) and its nearest menu category
    /// (72 px) must survive F5, monitor changes and undo as distinct choices.
    pub fn icon_size(&self) -> Option<IconSize> {
        (!self.native.as_ref().is_some_and(NativeGrid::following)).then_some(self.view.size)
    }

    /// Requested horizontal and vertical pitch in DIP. None follows the
    /// calibrated system grid. Temporary capacity fallback never changes
    /// this preference; grid_centers() describes the effective projection.
    pub fn grid_spacing(&self) -> Option<(u16, u16)> {
        self.spacing
    }

    pub(super) fn validate_spacing(spacing: Option<(u16, u16)>) -> Result<(), String> {
        if let Some((x, y)) = spacing
            && (!(48..=256).contains(&x) || !(48..=256).contains(&y))
        {
            return Err("网格宽度和高度须在 48 到 256 之间".into());
        }
        Ok(())
    }

    pub fn set_grid_spacing(&mut self, spacing: Option<(u16, u16)>) -> Result<bool, String> {
        self.set_icon_layout(self.icon_size(), spacing)
    }

    /// Changing the image and pitch together must fit only the final grid,
    /// and produces one undo step, even if neither intermediate state fits.
    pub fn set_icon_layout(
        &mut self,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
    ) -> Result<bool, String> {
        self.update_icon_layout(size, spacing, false)
    }

    /// Reapply a previously saved choice at startup. Unlike a new edit,
    /// this may temporarily need the system pitch on a smaller display.
    pub fn restore_icon_layout(
        &mut self,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
    ) -> Result<bool, String> {
        self.update_icon_layout(size, spacing, true)
    }

    fn update_icon_layout(
        &mut self,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
        restoring: bool,
    ) -> Result<bool, String> {
        Self::validate_spacing(spacing)?;
        if self.spacing == spacing {
            if self.icon_size() == size {
                return Ok(false);
            }
            return self.set_icon_size(size);
        }
        if self.native.is_some() && self.grids.is_empty() {
            return Err("请先测量原生桌面布局".into());
        }
        if self.native.is_some() && !self.view.grid && !self.view.auto {
            if self.icon_size() != size {
                self.set_icon_size(size)?;
                self.spacing = spacing;
                return Ok(true);
            }
            let prior = self.plan();
            self.spacing = spacing;
            return Ok(self.changed(prior));
        }
        let follow = self.native.is_some() && size.is_none();
        let size = size.unwrap_or_else(|| {
            self.native
                .as_ref()
                .map_or(IconSize::Medium, NativeGrid::measured_size)
        });
        let view = View { size, ..self.view };
        if !self.fits_layout(view, follow, spacing)
            && !(restoring && spacing.is_some() && self.fits_layout(view, follow, None))
        {
            return Err("工作区不足，无法应用网格间距".into());
        }
        let prior = self.plan();
        self.cancel();
        self.spacing = spacing;
        if self.view.grid || self.view.auto {
            self.snap_native = self.native.is_some();
            self.resize_grids(size, follow);
            self.project(None);
        } else {
            self.rebase_spacing(size, follow);
            // A generated free layout reserves its compact title as well
            // as the image. A larger footprint may collide or cross an edge.
            self.project(None);
            self.remember_visible();
        }
        self.sync_board();
        Ok(self.changed(prior))
    }

    pub fn set_icon_size(&mut self, size: Option<IconSize>) -> Result<bool, String> {
        if let Some(size) = size {
            return self.apply(LayoutAction::Size(size));
        }
        let Some(native) = &self.native else {
            return self.apply(LayoutAction::Size(IconSize::Medium));
        };
        if native.following() {
            return Ok(false);
        }
        let measured = native.measured_size();
        if self.spacing.is_some()
            && (self.view.grid || self.view.auto)
            && !self.fits_size(measured, true)
        {
            return Err(ReflowError::CAPACITY_MESSAGE.into());
        }
        let prior = self.plan();
        self.resize_grids(measured, true);
        // Native free placement can fit more images than a packed grid.
        // Restore the actual cells before considering regular grid capacity.
        if self.projects_grid() {
            self.project(None);
        } else {
            let native = self.native.as_mut().unwrap();
            match native.place(&self.grids, &mut self.homes, measured, false) {
                Ok(cells) => {
                    self.replace_cells(cells);
                    self.update_order();
                }
                Err(_) if self.fits_size(measured, true) => self.reproject(),
                Err(error) => {
                    self.resize_grids(prior.view.size, false);
                    return Err(error.into());
                }
            }
        }
        self.cancel();
        self.sync_board();
        Ok(self.changed(prior))
    }

    pub fn can_apply(&self, action: LayoutAction) -> bool {
        use LayoutAction::*;
        // An exact native projection already fit these screens, even when
        // the number of free-position images exceeds the regular grid.
        let can_restore = |p: &Plan| {
            self.fits_layout(p.view, p.follow, p.spacing)
                || p.spacing.is_some() && self.fits_layout(p.view, p.follow, None)
                || (self.native.is_some() || p.view.size == self.view.size)
                    && p.projection.is_some()
        };
        match action {
            Grid => !self.view.auto && (self.view.grid || self.can_enable_grid()),
            Sort(_) => !self.cells.is_empty() && self.can_pack(),
            Size(size) => self.fits_size(size, false),
            Undo => self.history.undo.last().is_some_and(can_restore),
            Redo => self.history.redo.last().is_some_and(can_restore),
            Reset => self.fits_layout(View::default(), false, None),
            Auto => self.view.auto || self.can_enable_grid(),
            Visible => true,
        }
    }

    pub fn apply(&mut self, action: LayoutAction) -> Result<bool, String> {
        use LayoutAction::*;
        if !self.can_apply(action) {
            return Err("当前布局不支持此操作".into());
        }
        self.cancel();
        let prior = self.plan();
        match action {
            Undo | Redo => {
                let next = if action == Undo {
                    self.history.redo.push(prior);
                    self.history.undo.pop()
                } else {
                    self.history.undo.push(prior);
                    self.history.redo.pop()
                }
                .expect("checked history");
                self.view = next.view;
                self.spacing = next.spacing;
                self.resize_grids(next.view.size, next.follow);
                self.homes = next.homes;
                self.pending = next.pending;
                self.priority = next.priority;
                if let Some(cells) = next.projection {
                    self.replace_cells(Arc::unwrap_or_clone(cells));
                } else {
                    self.reproject();
                }
                self.revision = self.revision.wrapping_add(1);
                self.sync_board();
                return Ok(true);
            }
            Reset => {
                self.view = View::default();
                self.spacing = None;
                self.resize_grids(self.view.size, false);
                self.homes = vec![None; self.cells.len()].into();
                self.pending = Arc::default();
                self.priority = (0..self.cells.len()).collect();
                self.project(None);
            }
            Sort(sort) => {
                self.view.sort = Some(sort);
                self.arrange(&self.sorted())?;
            }
            Auto => {
                self.view.auto = !self.view.auto;
                if self.view.auto {
                    self.view.grid = true;
                    if self.spacing.is_some() && !prior.view.grid && self.native.is_some() {
                        self.rebase_spacing(self.view.size, prior.follow);
                    }
                    self.view.sort.get_or_insert(super::Sort::Name);
                    self.arrange(&self.sorted())?;
                } else {
                    if self.native.is_some() && !self.view.grid && self.spacing.is_some() {
                        self.rebase_spacing(self.view.size, prior.follow);
                    }
                    self.remember_visible();
                }
            }
            Grid => {
                self.view.grid = !self.view.grid;
                if self.native.is_some() {
                    self.snap_native = true;
                    if self.spacing.is_some() {
                        self.rebase_spacing(self.view.size, prior.follow);
                    }
                }
                if self.view.grid {
                    self.project(None);
                    self.remember_visible();
                } else if self.native.is_some() {
                    self.remember_visible();
                }
            }
            Visible => self.view.visible = !self.view.visible,
            Size(size) => {
                self.change_size(size)?;
                self.reproject();
            }
        }
        self.sync_board();
        Ok(self.changed(prior))
    }
}

/// Compare digit runs by magnitude without allocating or parsing bounded integers.
fn natural_name(mut a: &str, mut b: &str) -> std::cmp::Ordering {
    while !a.is_empty() && !b.is_empty() {
        let (i, j) = (
            a.bytes().take_while(u8::is_ascii_digit).count(),
            b.bytes().take_while(u8::is_ascii_digit).count(),
        );
        let cmp = if i > 0 && j > 0 {
            let x = a[..i].trim_start_matches('0');
            let y = b[..j].trim_start_matches('0');
            let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y)).then(i.cmp(&j));
            a = &a[i..];
            b = &b[j..];
            order
        } else {
            let x = a.chars().next().unwrap();
            let y = b.chars().next().unwrap();
            a = &a[x.len_utf8()..];
            b = &b[y.len_utf8()..];
            x.cmp(&y)
        };
        if !cmp.is_eq() {
            return cmp;
        }
    }
    a.len().cmp(&b.len())
}

impl LayoutItem {
    pub fn extension(&self) -> &str {
        self.kind.strip_prefix('2').unwrap_or_default()
    }
}

pub(crate) fn sort_indices(order: &mut [usize], items: &[LayoutItem], sort: Sort, natural: bool) {
    sort_with_sizes(order, items, sort, natural, |id| items[id].size)
}

pub(crate) fn sort_with_sizes(
    order: &mut [usize],
    items: &[LayoutItem],
    sort: Sort,
    natural: bool,
    size: impl Fn(usize) -> Option<u64>,
) {
    order.sort_by(|&l, &r| {
        let (a, b) = (&items[l], &items[r]);
        match sort {
            Sort::Name | Sort::NameDescending => std::cmp::Ordering::Equal,
            Sort::Type | Sort::TypeDescending => a.kind.cmp(&b.kind),
            Sort::Extension | Sort::ExtensionDescending => a.extension().cmp(b.extension()),
            Sort::Size | Sort::SizeDescending => {
                let (x, y) = (size(l), size(r));
                // Unknown directory totals stay last as measurements arrive.
                if natural && sort == Sort::SizeDescending {
                    (x.is_some(), x).cmp(&(y.is_some(), y))
                } else {
                    (x.is_none(), x).cmp(&(y.is_none(), y))
                }
            }
            Sort::Modified | Sort::ModifiedAscending => b.modified.cmp(&a.modified),
        }
        .then_with(|| {
            if natural {
                natural_name(&a.name, &b.name)
            } else {
                a.name.cmp(&b.name)
            }
        })
        .then_with(|| a.key.cmp(&b.key))
    });
    if sort != sort.default_order() {
        order.reverse();
    }
}

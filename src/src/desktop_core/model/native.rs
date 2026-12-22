//! Convert a one-shot Explorer image snapshot to the same Cells and Homes
//! used by drawing, hit testing and dragging. Never poll it during a rescan.
use super::*;

#[derive(Clone)]
pub(in crate::model) struct NativeGrid {
    seed: Option<Vec<Option<Point>>>,
    base: Pitch,
    panels: BTreeMap<String, Calibration>,
}

#[derive(Clone, Copy)]
struct Calibration {
    phase: Point,
    dpi: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Pitch {
    icon: i32,
    step: Point,
    size: IconSize,
    pub(super) follow: bool,
    primary_dpi: u32,
    panel: Calibration,
}

struct Projection {
    first: Point,
    step: Point,
    icon: i32,
}

impl Pitch {
    fn inset(icon: i32, step: Point, dpi: u32) -> Point {
        Point {
            x: (step.x - 1 - icon) / 2,
            y: px(dpi, 2),
        }
    }

    fn projection(self, dpi: u32, size: IconSize) -> Projection {
        // Explorer's initial snapshot is one physical surface even on mixed
        // displays. Apply only the change since this panel was first seen,
        // always from the original pixels (never the rounded last frame).
        let nominal = if self.follow {
            self.icon
        } else {
            size.pixels(self.primary_dpi)
        };
        let reference = i64::from(self.panel.dpi);
        let icon = ((i64::from(nominal) * i64::from(dpi) + reference / 2) / reference)
            .clamp(1, 4096) as i32;
        // Menu zoom reflows rows. A display change instead keeps the
        // physical grid centres, opening the pitch only if images outgrow it.
        let mut step = Point {
            x: self.step.x.max(nominal),
            y: self.step.y + nominal - self.icon,
        };
        let measured = Self::inset(self.icon, self.step, dpi);
        let inset = Self::inset(nominal, step, dpi);
        let shift = nominal / 2 - icon / 2;
        let first = Point {
            x: ((self.panel.phase.x + inset.x - measured.x).max(0) + shift).max(0),
            y: (self.panel.phase.y + shift).max(0),
        };
        step.x = step.x.max(icon);
        step.y = step.y.max(icon);
        Projection { first, step, icon }
    }

    pub(super) fn geometry(self, screen: &Screen, size: IconSize) -> (Metrics, Point, i32, i32) {
        let Projection { first, step, icon } = self.projection(screen.physical_dpi, size);
        let mut m = metrics(screen.dpi);
        m.icon = icon;
        m.step_x = step.x;
        m.step_y = step.y;
        m.text_width = m.text_width.min(m.step_x);
        let inset = Self::inset(icon, step, screen.dpi);
        let offset = Point {
            x: first.x - inset.x,
            y: first.y - inset.y,
        };
        let count = |extent: i32, start: i32, step: i32| {
            if extent < m.icon || (!self.follow && extent - m.icon < start) {
                0
            } else {
                1 + (extent - start - m.icon).max(0) / step
            }
        };
        let r = screen.work;
        let cols = count(r.right.saturating_sub(r.left), first.x, m.step_x);
        let rows = count(r.bottom.saturating_sub(r.top), first.y, m.step_y);
        (m, offset, cols, rows)
    }
}

fn panel(screens: &[Screen], p: Point, icon: i32) -> Option<usize> {
    let mid = Point {
        x: p.x.checked_add(icon / 2)?,
        y: p.y.checked_add(icon / 2)?,
    };
    let image = Rect {
        left: p.x,
        top: p.y,
        right: p.x.checked_add(icon)?,
        bottom: p.y.checked_add(icon)?,
    };
    screens
        .iter()
        .position(|s| s.work.contains(mid))
        .or_else(|| screens.iter().position(|s| s.work.overlaps(image)))
}

impl NativeGrid {
    pub(in crate::model) fn measured_size(&self) -> IconSize {
        self.base.size
    }

    pub(in crate::model) fn following(&self) -> bool {
        self.base.follow
    }

    pub(super) fn follow(&mut self, follow: bool) {
        self.base.follow = follow;
    }

    pub(in crate::model) fn title_width(&self) -> i32 {
        // The control leaves two physical pixels at each side of the text.
        (self.base.step.x - 4).max(1)
    }

    pub(in crate::model) fn new(layout: NativeLayout) -> Self {
        Self {
            seed: Some(layout.points),
            base: Pitch {
                icon: layout.icon,
                step: layout.step,
                size: IconSize::Medium,
                follow: true,
                primary_dpi: 96,
                panel: Calibration {
                    dpi: 96,
                    phase: Point::default(),
                },
            },
            panels: BTreeMap::new(),
        }
    }

    pub(super) fn calibrate(&mut self, screens: &[Screen], view: &mut View) -> Result<(), String> {
        let Some(points) = &self.seed else {
            for screen in screens {
                self.panels.entry(screen.id.clone()).or_insert(Calibration {
                    dpi: screen.physical_dpi,
                    phase: self.base.panel.phase,
                });
            }
            return Ok(());
        };
        let base = &mut self.base;
        base.primary_dpi = screens[0].physical_dpi;
        base.size = [IconSize::Medium, IconSize::Small, IconSize::Large]
            .into_iter()
            .min_by_key(|size| size.pixels(base.primary_dpi).abs_diff(base.icon))
            .unwrap();
        view.size = base.size;
        let mut phase = Pitch::inset(base.icon, base.step, base.primary_dpi);
        phase.y += px(base.primary_dpi, 5);

        // Infer each axis independently. A blank first column, a sparse
        // desktop, and a single off-grid item must not move the grid origin.
        let mut votes = vec![(BTreeMap::new(), BTreeMap::new()); screens.len()];
        for p in points.iter().flatten() {
            let index = panel(screens, *p, base.icon).ok_or("原生图标不在可见工作区")?;
            let r = screens[index].work;
            let (xs, ys) = &mut votes[index];
            *xs.entry((p.x - r.left).rem_euclid(base.step.x))
                .or_insert(0) += 1;
            *ys.entry((p.y - r.top).rem_euclid(base.step.y)).or_insert(0) += 1;
        }
        let mode = |votes: BTreeMap<i32, usize>, fallback: i32| {
            votes
                .into_iter()
                .filter(|&(_, n)| view.grid || view.auto || n > 1)
                .min_by_key(|&(value, n)| (std::cmp::Reverse(n), value.abs_diff(fallback)))
                .map_or(fallback, |(value, _)| value)
        };
        if let Some((xs, ys)) = votes.iter().find(|(xs, _)| !xs.is_empty()) {
            phase = Point {
                x: mode(xs.clone(), phase.x),
                y: mode(ys.clone(), phase.y),
            };
        }
        base.panel.phase = phase;
        for (s, (xs, ys)) in screens.iter().zip(votes) {
            self.panels.insert(
                s.id.clone(),
                Calibration {
                    dpi: s.physical_dpi,
                    phase: Point {
                        x: mode(xs, phase.x),
                        y: mode(ys, phase.y),
                    },
                },
            );
        }
        Ok(())
    }

    pub(super) fn pitch(&self, screen: &Screen) -> Pitch {
        Pitch {
            panel: self.panels[&screen.id],
            ..self.base
        }
    }

    pub(in crate::model) fn place(
        &mut self,
        grids: &[Grid],
        homes: &mut Arc<[Option<Home>]>,
        size: IconSize,
        preserve_free: bool,
    ) -> Result<Vec<Cell>, ReflowError> {
        let mut cells = vec![None; homes.len()];
        let mut enlarged = Vec::new();
        if let Some(points) = self.seed.take() {
            for (id, point) in points.into_iter().enumerate() {
                let Some(p) = point else { continue };
                let mid = Point {
                    x: p.x + self.base.icon / 2,
                    y: p.y + self.base.icon / 2,
                };
                let index = grids
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, g)| distance(g.clamp(mid), mid))
                    .unwrap()
                    .0;
                cells[id] = Some(grids[index].at_image(index, p));
            }
        } else {
            for (id, home) in homes.iter().enumerate() {
                let Some(h) = home else { continue };
                let Some(index) = grids.iter().position(|g| g.screen.id == h.screen) else {
                    continue;
                };
                let grid = &grids[index];
                let mut c = Cell {
                    screen: index,
                    col: h.col,
                    row: h.row,
                    dx: h.dx,
                    dy: h.dy,
                };
                if h.physical != grid.screen.physical_dpi {
                    // A clamped first slot or widened pitch must not shift
                    // every later row. Reconstruct this item's own centre,
                    // including edits made while the panel was rescaled.
                    let old = grid.pitch.unwrap().projection(h.physical, size);
                    let work = grid.screen.work;
                    let left = work.left + old.first.x + h.col * old.step.x + h.dx;
                    let top = work.top + old.first.y + h.row * old.step.y + h.dy;
                    let before = Rect {
                        left,
                        top,
                        right: left + old.icon,
                        bottom: top + old.icon,
                    };
                    if !work.overlaps(before) {
                        continue;
                    }
                    c = grid.free(index, before.middle());
                    if grid.m.icon > old.icon {
                        enlarged.push(id);
                    }
                }
                if !self.following() || grid.screen.work.overlaps(grid.icon(c)) {
                    cells[id] = Some(c);
                }
            }
        }
        // A DPI increase can lose the last canonical row while all the
        // actual images still fit. Don't treat that as a rejected menu zoom.
        let dense = !self.following()
            && cells.len() > capacity(grids)
            && (!enlarged.is_empty()
                || grids
                    .iter()
                    .any(|g| g.screen.physical_dpi != g.pitch.unwrap().panel.dpi));
        // Disabling a compact custom grid can leave more valid, freely
        // placed images than the system pitch can pack. A rescan is not
        // a new zoom request, even when the image size was set explicitly.
        let exact_free = preserve_free && !self.following() && enlarged.is_empty() && {
            let mut occupied = vec![Vec::new(); grids.len()];
            cells.iter().all(|cell| {
                cell.is_some_and(|c| grids[c.screen].reserve_image(c, &mut occupied[c.screen]))
            })
        };
        let cells = if self.following() || dense || exact_free {
            let mut placed = fill(grids, cells, std::iter::empty())?;
            if dense {
                // Also validate an archive or rescan whose homes already
                // refer to this DPI; their saved cells need no conversion.
                enlarged = (0..placed.len()).collect();
            }
            enlarged.sort_by_key(|&id| placed[id]);
            if !enlarged.is_empty()
                && !separate(grids, &mut placed, enlarged.iter().copied())
                && dense
            {
                return Err(ReflowError::Capacity {
                    needed: placed.len(),
                    available: capacity(grids),
                });
            }
            placed
        } else {
            zoom(grids, cells)?
        };
        // Zoom moves the projection, not the preferred positions. Detach
        // from the undo stack only when a new item needs a home.
        if homes.iter().any(Option::is_none) {
            for (home, &cell) in Arc::make_mut(homes).iter_mut().zip(&cells) {
                home.get_or_insert_with(|| Home::new(&grids[cell.screen].screen, cell));
            }
        }
        Ok(cells)
    }
}

fn capacity(grids: &[Grid]) -> usize {
    grids
        .iter()
        .map(|g| g.cols as usize * g.rows as usize)
        .sum()
}

// Reserve unchanged homes first, then all exact fits in caller priority
// order. Only a growth collision can move a free image.
pub(super) fn separate(
    grids: &[Grid],
    cells: &mut [Cell],
    enlarged: impl Iterator<Item = usize> + Clone,
) -> bool {
    let mut occupied = vec![Vec::<Rect>::new(); grids.len()];
    let mut moving = vec![false; cells.len()];
    for id in enlarged.clone() {
        moving[id] = true;
    }
    for (id, &c) in cells.iter().enumerate() {
        if !moving[id] {
            occupied[c.screen].push(grids[c.screen].icon(c));
        }
    }
    let mut displaced = Vec::new();
    for id in enlarged {
        let c = cells[id];
        if !grids[c.screen].reserve_image(c, &mut occupied[c.screen]) {
            displaced.push(id);
        }
    }
    let mut fit = true;
    for id in displaced {
        let c = cells[id];
        let grid = &grids[c.screen];
        let others = &mut occupied[c.screen];
        if let Some(next) = grid.nearest_open_image(c, others) {
            cells[id] = next;
        } else {
            fit = false;
        }
        others.push(grid.icon(cells[id]));
    }
    fit
}

// Projection only: leave even a displaced item's Home intact for F5 and
// Follow System. Reserve exact fits before moving overflow on either panel.
fn zoom(grids: &[Grid], mut cells: Vec<Option<Cell>>) -> Result<Vec<Cell>, ReflowError> {
    let needed = cells.len();
    let available = capacity(grids);
    if needed > available {
        return Err(ReflowError::Capacity { needed, available });
    }
    let mut taken = Occupancy::new(grids, needed);
    let mut candidates = Vec::with_capacity(needed);
    for (id, &cell) in cells.iter().enumerate() {
        if let Some(c) = cell {
            let spare = &mut taken.local_spare[c.screen];
            *spare = spare.saturating_sub(1);
            candidates.push((c, id));
        }
    }
    // Resolve collisions and edge ties by position, not by enumeration order.
    candidates.sort_unstable();
    let mut displaced = Vec::new();
    for (cell, id) in candidates {
        let g = &grids[cell.screen];
        let work = g.screen.work;
        let image = g.icon(cell);
        if cell.col >= g.cols
            || cell.row >= g.rows
            || image.left < work.left
            || image.right > work.right
            || image.top < work.top
            || image.bottom > work.bottom
            || !taken.reserve(grids, cell)
        {
            displaced.push((id, cell));
            cells[id] = None;
        }
    }
    // Only spill to another display after each display has served its own
    // residents. New items and disconnected displays use remaining capacity.
    for (id, old) in displaced {
        let at = center(grids, old);
        if let Some(slot) = slots(grids)
            .filter(|c| c.screen == old.screen && taken.vacant(grids, c))
            .min_by_key(|&c| distance(center(grids, c), at))
        {
            taken.reserve(grids, slot);
            cells[id] = Some(slot);
        }
    }
    fill_available(cells, slots(grids).filter(|c| taken.vacant(grids, c)))
}

impl Grid {
    fn reserve_image(&self, c: Cell, others: &mut Vec<Rect>) -> bool {
        let image = self.icon(c);
        let work = self.screen.work;
        if image.left < work.left
            || image.top < work.top
            || image.right > work.right
            || image.bottom > work.bottom
            || others.iter().any(|r| r.overlaps(image))
        {
            return false;
        }
        others.push(image);
        true
    }

    // The nearest free rectangle either keeps its y or touches an obstacle.
    // At each such height scan horizontal gaps, never individual pixels.
    fn nearest_open_image(&self, c: Cell, others: &mut [Rect]) -> Option<Cell> {
        let work = self.screen.work;
        let size = self.m.icon;
        let wanted = self.icon(c);
        let origin = Point {
            x: wanted.left,
            y: wanted.top,
        };
        let mut rows = vec![origin.y, work.top, work.bottom - size];
        for r in others.iter() {
            rows.extend([r.top - size, r.bottom]);
        }
        rows.retain(|&y| y >= work.top && y <= work.bottom - size);
        rows.sort_unstable_by_key(|&y| (y.abs_diff(origin.y), y));
        rows.dedup();
        others.sort_unstable_by_key(|r| r.left);
        let mut best = None;
        for y in rows {
            if best.is_some_and(|(d, _)| d <= u64::from(y.abs_diff(origin.y)).pow(2)) {
                break;
            }
            let mut gap = |left: i32, right: i32| {
                if left <= right - size {
                    let p = Point {
                        x: origin.x.clamp(left, right - size),
                        y,
                    };
                    let d = distance(origin, p);
                    if best.is_none_or(|(prev, _)| d < prev) {
                        best = Some((d, p));
                    }
                }
            };
            let mut left = work.left;
            for r in others.iter().filter(|r| r.top < y + size && r.bottom > y) {
                gap(left, r.left.min(work.right));
                left = left.max(r.right);
            }
            gap(left, work.right);
        }
        best.map(|(_, p)| self.at_image(c.screen, p))
    }

    // Quantize the cell index only. Signed residuals keep even a partially
    // visible edge icon pixel-exact, regardless of the alignment checkbox.
    pub(super) fn at_image(&self, screen: usize, p: Point) -> Cell {
        let first = self.icon(Cell {
            screen,
            col: 0,
            row: 0,
            dx: 0,
            dy: 0,
        });
        let split = |v: i32, step: i32, n: i32| {
            // The drag path visits the lower slot first on an exact tie.
            let index = ((v + (step - 1) / 2) / step).clamp(0, (n - 1).max(0));
            (index, v - index * step)
        };
        let (col, dx) = split(p.x - first.left, self.m.step_x, self.cols);
        let (row, dy) = split(p.y - first.top, self.m.step_y, self.rows);
        Cell {
            screen,
            col,
            row,
            dx,
            dy,
        }
    }

    fn covered(&self, c: Cell) -> impl Iterator<Item = Cell> {
        let image = self.icon(c);
        (c.col - 1..=c.col + 1)
            .flat_map(move |col| {
                (c.row - 1..=c.row + 1).map(move |row| Cell {
                    col,
                    row,
                    dx: 0,
                    dy: 0,
                    ..c
                })
            })
            .filter(move |&slot| image.overlaps(self.icon(slot)))
    }
}

// Imported images can be denser than a regular grid. Only *missing*
// coordinates need vacant slots. Labels are not obstacles to real images.
fn fill(
    grids: &[Grid],
    cells: Vec<Option<Cell>>,
    preferred: impl Iterator<Item = Cell>,
) -> Result<Vec<Cell>, ReflowError> {
    if cells.iter().all(Option::is_some) {
        return Ok(cells.into_iter().flatten().collect());
    }
    let mut occupied = BTreeSet::new();
    for &c in cells.iter().flatten() {
        occupied.extend(grids[c.screen].covered(c));
    }
    let available = preferred
        .chain(slots(grids))
        .filter(|&c| occupied.insert(c));
    fill_available(cells, available)
}

fn fill_available(
    cells: Vec<Option<Cell>>,
    mut available: impl Iterator<Item = Cell>,
) -> Result<Vec<Cell>, ReflowError> {
    let count = cells.len();
    let mut placed = cells.iter().flatten().count();
    cells
        .into_iter()
        .map(|c| {
            if let Some(cell) = c {
                return Ok(cell);
            }
            let cell = available.next().ok_or(ReflowError::Capacity {
                needed: count,
                available: placed,
            })?;
            placed += 1;
            Ok(cell)
        })
        .collect()
}

impl Desktop {
    pub(super) fn native_drop(&self, grabbed: usize, cells: Vec<Cell>) -> Vec<Cell> {
        if !self.view.grid {
            return cells;
        }
        // Displace only the occupants of the selected targets. Do not
        // normalize unrelated residuals or resolve pre-existing overlaps.
        let mut next: Vec<_> = cells.into_iter().map(Some).collect();
        let mut targets = BTreeSet::new();
        for id in
            std::iter::once(grabbed).chain(self.selected.iter().copied().filter(|&i| i != grabbed))
        {
            if !targets.insert(next[id].unwrap()) {
                next[id] = None;
            }
        }
        for (id, &c) in self.cells.iter().enumerate() {
            if !self.selected.contains(&id)
                && self.grids[c.screen]
                    .covered(c)
                    .any(|slot| targets.contains(&slot))
            {
                next[id] = None;
            }
        }
        let prior = self.selected.iter().map(|&i| Cell {
            dx: 0,
            dy: 0,
            ..self.cells[i]
        });
        fill(&self.grids, next, prior).unwrap_or_else(|_| self.cells.clone())
    }
}

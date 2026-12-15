//! Convert a one-shot Explorer image snapshot to the same Cells and Homes
//! used by drawing, hit testing and dragging. Never poll it during a rescan.
use super::*;

#[derive(Clone)]
pub(in crate::model) struct NativeGrid {
    seed: Option<Vec<Option<Point>>>,
    base: Pitch,
    phases: BTreeMap<String, Point>,
}

#[derive(Clone, Copy)]
pub(super) struct Pitch {
    icon: i32,
    step: Point,
    size: IconSize,
    pub(super) follow: bool,
    dpi: u32,
    phase: Point,
}

impl Pitch {
    fn inset(icon: i32, step: Point, dpi: u32) -> Point {
        Point {
            x: (step.x - 1 - icon) / 2,
            y: px(dpi, 2),
        }
    }

    pub(super) fn geometry(self, screen: &Screen, size: IconSize) -> (Metrics, Point, i32, i32) {
        // The Explorer list is one physical surface, even on mixed-DPI panels.
        // A zoom menu category must not round its measured custom icon size.
        let mut m = metrics(screen.dpi);
        m.icon = if self.follow {
            self.icon
        } else {
            size.pixels(self.dpi)
        };
        m.step_x = self.step.x.max(m.icon);
        m.step_y = self.step.y + m.icon - self.icon;
        m.text_width = m.text_width.min(m.step_x);
        let inset = Self::inset(
            m.icon,
            Point {
                x: m.step_x,
                y: m.step_y,
            },
            screen.dpi,
        );
        // Zoom about the same item origin; only the inset changes.
        let measured = Self::inset(self.icon, self.step, screen.dpi);
        let first = Point {
            x: (self.phase.x + inset.x - measured.x).max(0),
            y: self.phase.y,
        };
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
                dpi: 96,
                phase: Point::default(),
            },
            phases: BTreeMap::new(),
        }
    }

    pub(super) fn calibrate(&mut self, screens: &[Screen], view: &mut View) -> Result<(), String> {
        let Some(points) = &self.seed else {
            return Ok(());
        };
        let base = &mut self.base;
        base.dpi = screens[0].physical_dpi;
        base.size = [IconSize::Medium, IconSize::Small, IconSize::Large]
            .into_iter()
            .min_by_key(|size| size.pixels(base.dpi).abs_diff(base.icon))
            .unwrap();
        view.size = base.size;
        base.phase = Pitch::inset(base.icon, base.step, base.dpi);
        base.phase.y += px(base.dpi, 5);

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
            base.phase = Point {
                x: mode(xs.clone(), base.phase.x),
                y: mode(ys.clone(), base.phase.y),
            };
        }
        for (s, (xs, ys)) in screens.iter().zip(votes) {
            self.phases.insert(
                s.id.clone(),
                Point {
                    x: mode(xs, base.phase.x),
                    y: mode(ys, base.phase.y),
                },
            );
        }
        Ok(())
    }

    pub(super) fn pitch(&self, screen: &Screen) -> Pitch {
        Pitch {
            phase: self
                .phases
                .get(&screen.id)
                .copied()
                .unwrap_or(self.base.phase),
            ..self.base
        }
    }

    pub(in crate::model) fn place(
        &mut self,
        grids: &[Grid],
        homes: &mut [Option<Home>],
    ) -> Result<Vec<Cell>, ReflowError> {
        let mut cells = vec![None; homes.len()];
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
                let c = Cell {
                    screen: index,
                    col: h.col,
                    row: h.row,
                    dx: h.dx,
                    dy: h.dy,
                };
                if !self.following() || grid.screen.work.overlaps(grid.icon(c)) {
                    cells[id] = Some(c);
                }
            }
        }
        let cells = if self.following() {
            // Explorer owns the measured pixels, including partial images
            // and dense free positions that would not fit a packed grid.
            fill(grids, cells, std::iter::empty())?
        } else {
            zoom(grids, cells)?
        };
        for (home, &cell) in homes.iter_mut().zip(&cells) {
            home.get_or_insert_with(|| Home::new(&grids[cell.screen].screen, cell));
        }
        Ok(cells)
    }
}

// Projection only: leave even a displaced item's Home intact for F5 and
// Follow System. Reserve exact fits before moving overflow on either panel.
fn zoom(grids: &[Grid], mut cells: Vec<Option<Cell>>) -> Result<Vec<Cell>, ReflowError> {
    let needed = cells.len();
    let available = grids
        .iter()
        .map(|g| g.cols as usize * g.rows as usize)
        .sum();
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
            let index = ((v + step / 2) / step).clamp(0, (n - 1).max(0));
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

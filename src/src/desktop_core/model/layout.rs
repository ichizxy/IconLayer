use super::*;
use std::collections::BTreeMap;

#[path = "motion.rs"]
mod motion;
#[path = "native.rs"]
mod native;
pub(super) use native::NativeGrid;
use native::Pitch;

/// Capacity is retriable at a smaller scale. Invalid geometry and measurement
/// failures are not. A rejected user zoom is neither: it keeps the old view.
#[derive(Debug, PartialEq, Eq)]
pub enum ReflowError {
    Capacity { needed: usize, available: usize },
    Invalid(String),
}

impl ReflowError {
    pub const CAPACITY_MESSAGE: &str = "图标空间不足";
}

impl From<String> for ReflowError {
    fn from(value: String) -> Self {
        Self::Invalid(value)
    }
}

impl From<ReflowError> for String {
    fn from(value: ReflowError) -> Self {
        match value {
            ReflowError::Capacity { needed, available } => {
                format!(
                    "{}（{needed} 项，{available} 格）",
                    ReflowError::CAPACITY_MESSAGE
                )
            }
            ReflowError::Invalid(reason) => reason,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Cell {
    pub screen: usize,
    pub col: i32,
    pub row: i32,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Clone)]
pub(super) struct Grid {
    pub screen: Arc<Screen>,
    titles: Arc<[NativeTitle]>,
    m: Metrics,
    // Artwork, text and hit testing use the measured cell, not the
    // distance between two neighbouring images.
    span: i32,
    // Actual projection. Desktop::spacing keeps the unmodified request.
    custom: bool,
    cols: i32,
    rows: i32,
    height: i32,
    pitch: Option<Pitch>,
    offset: Point,
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub layer: Layer,
    pub bounds: Rect,
    pub icon: Rect,
    pub label: Rect,
    visible: usize,
}

#[derive(Clone, Copy)]
pub(super) struct CompactTitle {
    geometry: Geometry,
    shared: bool,
}

impl Geometry {
    // Include the raster margin. The native image pass covers the last
    // four pixels of a title immediately above its own image.
    fn ink(self) -> Rect {
        Rect {
            left: self.label.left - 2,
            top: self.label.top,
            right: self.label.right + 2,
            bottom: self.label.bottom + 4,
        }
    }

    fn other_side(mut self, screen: &Screen) -> Option<Self> {
        let height = self.label.bottom - self.label.top;
        if self.label.top < self.icon.top {
            // A two-line title can have room for one ordinary line below.
            // Use it rather than displacing a neighbour with nowhere to go.
            let below = self.icon.bottom + px(screen.dpi, 3);
            let room = screen.work.bottom - (below + 4).max(self.bounds.bottom);
            let rows = room / screen.line_px;
            if rows < 1 {
                return None;
            }
            self.visible = self.visible.min(rows as usize);
            self.label.top = below;
            self.label.bottom = below + self.visible as i32 * screen.line_px;
            self.bounds.top += height;
            self.bounds.bottom += self.label.bottom - below;
        } else {
            if self.icon.top - height < screen.work.top {
                return None;
            }
            self.label.top = self.icon.top - height;
            self.label.bottom = self.icon.top;
            self.bounds.top = (self.bounds.top - height).max(screen.work.top);
            // Do not let the old padding steal the next title's first pixels.
            self.bounds.bottom = self.icon.bottom;
        }
        Some(self)
    }

    fn hide_title(&mut self) {
        // No fragments of text or invisible title hits behind a panel.
        // Preserve the ordinary cell width around the visible image.
        if self.label.top < self.icon.top {
            self.bounds.top = self.icon.top;
        } else {
            self.bounds.bottom = self.label.top.max(self.icon.bottom);
        }
        self.label.bottom = self.label.top;
        self.visible = 0;
    }
}

fn distance(a: Point, b: Point) -> u64 {
    u64::from(a.x.abs_diff(b.x))
        .pow(2)
        .saturating_add(u64::from(a.y.abs_diff(b.y)).pow(2))
}

pub(crate) trait IconMetrics {
    fn pixels(self, dpi: u32) -> i32;
    fn capacity_ceiling(self, work: Rect, dpi: u32) -> usize;
}

impl IconMetrics for IconSize {
    // A label can only increase a row's footprint. Skip expensive font
    // measurement only when even this optimistic grid cannot fit.
    fn capacity_ceiling(self, work: Rect, dpi: u32) -> usize {
        let m = metrics(dpi);
        let icon = self.pixels(dpi);
        let width = work.right.saturating_sub(work.left);
        let height = work.bottom.saturating_sub(work.top);
        if width <= 0 || height < icon {
            return 0;
        }
        let cols = width.saturating_add(1) / m.step_x;
        let rows = 1 + (height - icon) / (m.step_y + icon - m.icon);
        cols as usize * rows as usize
    }

    fn pixels(self, dpi: u32) -> i32 {
        px(
            dpi,
            match self {
                Self::Small => 48,
                Self::Medium => 72,
                Self::Large => 96,
            },
        )
    }
}

impl Grid {
    fn new(
        screen: Screen,
        count: usize,
        size: IconSize,
        pitch: Option<Pitch>,
        titles: &[NativeTitle],
        slot_height: Option<i32>,
        spacing: Option<(u16, u16)>,
    ) -> Result<Self, String> {
        let work = screen.work;
        let w = work.right.saturating_sub(work.left);
        let h = work.bottom.saturating_sub(work.top);
        if screen.id.is_empty()
            || w <= 0
            || h <= 0
            || !(12..=1920).contains(&screen.dpi)
            || !(12..=1920).contains(&screen.physical_dpi)
            || !(1..=2048).contains(&screen.line_px)
            || screen.labels.len() != count
            || screen.labels.iter().any(Vec::is_empty)
            || (!titles.is_empty() && titles.len() != count)
        {
            return Err(format!("invalid screen, scale or label set: {}", screen.id));
        }
        let m = metrics(screen.dpi);
        let height = m.icon
            + px(screen.dpi, 7)
            + slot_height
                .unwrap_or_else(|| crate::screens::compact_height(&screen.labels, screen.line_px));
        let mut grid = Self {
            screen: Arc::new(screen),
            titles: titles.into(),
            m,
            span: m.step_x,
            custom: false,
            cols: 0,
            rows: 0,
            height,
            pitch,
            offset: Point::default(),
        };
        grid.resize(size, spacing);
        Ok(grid)
    }

    fn capacity_at(&self, size: IconSize, follow: bool, spacing: Option<(u16, u16)>) -> usize {
        let mut grid = self.clone();
        if let Some(pitch) = &mut grid.pitch {
            pitch.follow = follow;
        }
        grid.resize(size, spacing);
        grid.capacity()
    }

    fn capacity(&self) -> usize {
        self.cols as usize * self.rows as usize
    }

    fn resize(&mut self, size: IconSize, spacing: Option<(u16, u16)>) {
        self.custom = spacing.is_some();
        let dpi = self.screen.dpi;
        let work = self.screen.work;
        let w = work.right.saturating_sub(work.left);
        let h = work.bottom.saturating_sub(work.top);
        if let Some(pitch) = self.pitch {
            (self.m, self.offset, self.cols, self.rows) = pitch.geometry(&self.screen, size);
            self.span = self.m.step_x;
            self.height = self.m.step_y;
        } else {
            let icon = size.pixels(dpi);
            self.height += icon - self.m.icon;
            self.m = metrics(dpi);
            self.m.step_y = (self.m.step_y + icon - self.m.icon).max(self.height);
            self.m.icon = icon;
            self.span = self.m.step_x;
        }
        let count = |room: i32, step| if room < 0 { 0 } else { 1 + room / step };
        if let Some((x, y)) = spacing {
            // Keep the calibrated first image fixed. Reserve room for a
            // compact line even on a blank desktop; a rename cannot change
            // the grid. A narrower column may clip text, never the image.
            let dip = |v: u16| (i32::from(v) * dpi as i32 + 48) / 96;
            let icon = self.m.icon;
            let first = self.offset.x + (self.span - 1 - icon) / 2;
            self.m.step_x = dip(x).max(icon + px(dpi, 4));
            self.m.step_y = dip(y).max(icon + px(dpi, 7) + px(dpi, 24));
            self.span = self.span.min(self.m.step_x);
            if self.pitch.is_some() {
                self.offset.x = first - (self.span - 1 - icon) / 2;
                self.cols = count(w - first - icon, self.m.step_x);
                self.rows = count(h - self.offset.y - px(dpi, 2) - icon, self.m.step_y);
                self.height = self.m.step_y;
            }
        }
        if self.pitch.is_none() {
            self.cols = count(w - (self.span - 1), self.m.step_x);
            self.rows = count(h - self.footprint_height(), self.m.step_y);
        }
    }

    fn footprint_height(&self) -> i32 {
        self.height.min(self.m.step_y)
    }

    // Try the requested pitch on every projection, then the system pitch
    // once. The caller still validates capacity before installing cells.
    fn fit_pitch(grids: &mut [Self], size: IconSize, count: usize) {
        if grids.first().is_some_and(|g| g.custom)
            && grids.iter().map(Self::capacity).sum::<usize>() < count
        {
            for grid in grids {
                grid.resize(size, None);
            }
        }
    }

    pub(super) fn can_remember(&self, home: &Home) -> bool {
        self.screen.id == home.screen
            && home.col < self.cols
            && home.row < self.rows
            && self.screen.dpi == self.screen.physical_dpi
    }

    fn origin(&self, c: Cell) -> Point {
        Point {
            x: self.screen.work.left + self.offset.x + c.col * self.m.step_x + c.dx,
            y: self.screen.work.top + self.offset.y + c.row * self.m.step_y + c.dy,
        }
    }

    fn footprint(&self, c: Cell) -> Rect {
        if self.pitch.is_some() {
            // Explorer images can share a label area, but not image pixels
            // on a grid we project for an explicit size.
            return self.icon(c);
        }
        let p = self.origin(c);
        Rect {
            left: p.x,
            top: p.y,
            right: p.x + self.span - 1,
            bottom: p.y + self.footprint_height(),
        }
    }

    // Store a fine offset from the nearest grid line. Free positions still
    // share geometry, focus, drawing and hit testing with grid positions.
    fn free(&self, screen: usize, desired: Point) -> Cell {
        let (lo, hi) = self.limits(self.screen.work);
        self.at_image(
            screen,
            Point {
                x: desired.x.clamp(lo.x, hi.x.max(lo.x)) - self.m.icon / 2,
                y: desired.y.clamp(lo.y, hi.y.max(lo.y)) - self.m.icon / 2,
            },
        )
    }

    fn icon(&self, c: Cell) -> Rect {
        let p = self.origin(c);
        let left = p.x + (self.span - 1 - self.m.icon) / 2;
        let top = p.y + px(self.screen.dpi, 2);
        Rect {
            left,
            top,
            right: left + self.m.icon,
            bottom: top + self.m.icon,
        }
    }

    fn clamp(&self, p: Point) -> Point {
        let r = self.screen.work;
        Point {
            x: p.x.clamp(r.left, r.right - 1),
            y: p.y.clamp(r.top, r.bottom - 1),
        }
    }
}

fn slots(grids: &[Grid]) -> impl Iterator<Item = Cell> {
    grids.iter().enumerate().flat_map(|(screen, grid)| {
        (0..grid.cols).flat_map(move |col| {
            (0..grid.rows).map(move |row| Cell {
                screen,
                col,
                row,
                dx: 0,
                dy: 0,
            })
        })
    })
}

fn center(grids: &[Grid], cell: Cell) -> Point {
    let r = grids[cell.screen].icon(cell);
    Point {
        x: r.left + (r.right - r.left) / 2,
        y: r.top + (r.bottom - r.top) / 2,
    }
}

// A free placement can cover parts of up to four canonical slots. Accept
// it only if every unplaced object can still be given its own complete slot.
struct Occupancy {
    blocked: BTreeMap<Cell, Vec<Cell>>,
    // A free placement can straddle the last row. Keep a grid fallback
    // for each item on its own display, including after a one-shot sort.
    remaining: Vec<usize>,
    spare: usize,
    local_spare: Vec<usize>,
}

impl Occupancy {
    fn new(grids: &[Grid], count: usize) -> Self {
        let remaining: Vec<_> = grids
            .iter()
            .map(|g| g.cols as usize * g.rows as usize)
            .collect();
        Self {
            blocked: BTreeMap::new(),
            spare: remaining.iter().sum::<usize>() - count,
            local_spare: remaining.clone(),
            remaining,
        }
    }
    // A touched bucket is only a candidate collision. The inter-row
    // whitespace can contain part of a neighboring free placement.
    fn vacant(&self, grids: &[Grid], cell: &Cell) -> bool {
        self.remaining[cell.screen] != 0
            && self.blocked.get(cell).is_none_or(|others| {
                let g = &grids[cell.screen];
                let bounds = g.footprint(*cell);
                others.iter().all(|&c| !g.footprint(c).overlaps(bounds))
            })
    }
    fn reserve(&mut self, grids: &[Grid], cell: Cell) -> bool {
        if self.remaining[cell.screen] == 0 {
            return false;
        }
        if cell.dx == 0 && cell.dy == 0 {
            if !self.vacant(grids, &cell) {
                return false;
            }
            self.blocked.entry(cell).or_default().push(cell);
            self.remaining[cell.screen] -= 1;
            return true;
        }
        let g = &grids[cell.screen];
        let bounds = g.footprint(cell);
        let mut touched = Vec::new();
        // Native image buckets start at the measured phase, not the work
        // area's origin. A signed residual can extend before bucket zero.
        let first = g.footprint(Cell {
            screen: cell.screen,
            col: 0,
            row: 0,
            dx: 0,
            dy: 0,
        });
        let column = |x: i32| (x - first.left).div_euclid(g.m.step_x);
        let row_at = |y: i32| (y - first.top).div_euclid(g.m.step_y);
        let mut extra = 0usize;
        for col in column(bounds.left)..=column(bounds.right - 1) {
            for row in row_at(bounds.top)..=row_at(bounds.bottom - 1) {
                let slot = Cell {
                    screen: cell.screen,
                    col,
                    row,
                    dx: 0,
                    dy: 0,
                };
                if self
                    .blocked
                    .get(&slot)
                    .is_some_and(|others| others.iter().any(|&c| g.footprint(c).overlaps(bounds)))
                {
                    return false;
                }
                if (0..g.cols).contains(&col)
                    && (0..g.rows).contains(&row)
                    && g.footprint(slot).overlaps(bounds)
                    && self.vacant(grids, &slot)
                {
                    extra += 1;
                }
                touched.push(slot);
            }
        }
        // Never consume fewer than one canonical slot in the capacity
        // ledger, even for a fine offset sharing a boundary with its neighbor.
        let cost = extra.saturating_sub(1);
        if cost > self.spare || cost > self.local_spare[cell.screen] {
            return false;
        }
        self.remaining[cell.screen] -= 1;
        self.spare -= cost;
        self.local_spare[cell.screen] -= cost;
        for slot in touched {
            self.blocked.entry(slot).or_default().push(cell);
        }
        true
    }
}

fn fill_gaps(
    grids: &[Grid],
    cells: &mut [Cell],
    taken: &mut Occupancy,
    gaps: &[(usize, Point, Option<usize>)],
) {
    for &(id, p, preferred) in gaps {
        let cell = slots(grids)
            .filter(|cell| taken.vacant(grids, cell))
            .min_by_key(|&cell| {
                (
                    preferred.is_some_and(|s| s != cell.screen),
                    distance(center(grids, cell), p),
                )
            })
            .expect("enough grid capacity");
        cells[id] = cell;
        taken.reserve(grids, cell);
    }
}

impl Desktop {
    pub(super) fn replace_cells(&mut self, cells: Vec<Cell>) -> Vec<Cell> {
        self.compact_titles.take();
        std::mem::replace(&mut self.cells, cells)
    }

    // A free Explorer arrangement may contain more images than canonical
    // slots on one display. Sorting cannot silently move its overflow offscreen.
    pub(super) fn can_pack(&self) -> bool {
        self.fits_each_screen(Grid::capacity)
    }

    fn fits_each_screen(&self, capacity: impl Fn(&Grid) -> usize) -> bool {
        if self.native.is_none() {
            return true;
        }
        let mut counts = vec![0; self.grids.len()];
        for cell in &self.cells {
            counts[cell.screen] += 1;
        }
        self.grids.iter().zip(counts).all(|(g, n)| n <= capacity(g))
    }

    pub(super) fn can_enable_grid(&self) -> bool {
        let view = View {
            grid: true,
            ..self.view
        };
        if self.native.is_none()
            || self.spacing.is_none()
            || self.view.grid
            || !self.fits_layout(view, self.icon_size().is_none(), self.spacing)
        {
            return self.can_pack();
        }
        self.fits_each_screen(|g| {
            g.capacity_at(self.view.size, self.icon_size().is_none(), self.spacing)
        })
    }

    /// Only IDs change cells. Selections, anchors, labels and caches keep
    /// their object identities and all slots come from the current topology.
    pub fn arrange(&mut self, order: &[usize]) -> Result<(), String> {
        if !self.can_pack()
            || order.len() != self.cells.len()
            || order
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .ne(0..self.cells.len())
        {
            return Err("invalid arrangement".into());
        }
        self.cancel();
        self.pack(order);
        self.remember_arrangement(order);
        self.sync_board();
        Ok(())
    }

    pub(super) fn pack(&mut self, order: &[usize]) {
        self.compact_titles.take();
        let mut next = vec![0; self.grids.len()];
        for &id in order {
            let screen = self.cells[id].screen;
            let rows = self.grids[screen].rows;
            let n = next[screen];
            self.cells[id] = Cell {
                screen,
                col: n / rows,
                row: n % rows,
                dx: 0,
                dy: 0,
            };
            next[screen] += 1;
        }
    }

    /// The native gap filler does not know about panels. Only the freshly
    /// verified addition may move; collected icons keep their reserved cells.
    pub(super) fn avoid_panels_for_new_item(&mut self, id: usize) {
        if self.board.owner(id).is_some() || self.board.hit(self.center(self.cells[id])).is_none() {
            return;
        }
        let occupied: Vec<_> = self
            .cells
            .iter()
            .map(|&c| self.grids[c.screen].footprint(c))
            .collect();
        let mut partial = None;
        let free = slots(&self.grids).find(|&cell| {
            let grid = &self.grids[cell.screen];
            let icon = grid.icon(cell);
            if self.board.hit(icon.middle()).is_some() {
                return false;
            }
            let area = grid.footprint(cell);
            if occupied.iter().any(|r| r.overlaps(area)) {
                return false;
            }
            // Prefer a clear name and image, but keep a clickable image as
            // a fallback on a very crowded desktop.
            partial.get_or_insert(cell);
            let label = self.geometry_in(id, cell, grid.screen.work, false).label;
            self.board
                .frames()
                .iter()
                .all(|p| !p.bounds.overlaps(icon) && !p.bounds.overlaps(label))
        });
        if let Some(cell) = free.or(partial) {
            self.cells[id] = cell;
            self.compact_titles.take();
            if self.auto_packs() {
                self.created_spills.insert(id);
            } else {
                // Establish just this new item's in-session home. Explorer's
                // imported homes and the user's grid/auto flags stay intact.
                Arc::make_mut(&mut self.homes)[id] =
                    Some(Home::new(&self.grids[cell.screen].screen, cell));
            }
        }
    }

    pub fn select_created(&mut self, id: usize) -> Result<(), String> {
        if !self.view.visible
            || id >= self.cells.len()
            || self.board.owner(id).is_some() && !self.can_target(id)
        {
            return Err("已创建；当前视图尚未显示新项目，请刷新".into());
        }
        self.cancel();
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
        self.avoid_panels_for_new_item(id);
        if self.can_target(id) {
            self.select(id, Mods::default());
        }
        Ok(())
    }

    /// A rescan can reorder, add, remove or rename objects. The platform
    /// supplies only the old index for each surviving identity. Reserve every
    /// surviving cell *before* placing newcomers into the nearest free cells.
    pub fn replace(&mut self, mut next: Self, previous: &[Option<usize>]) -> Result<(), String> {
        if next.cells.len() != previous.len() {
            return Err("snapshot identity count mismatch".into());
        }
        let mut seen = BTreeSet::new();
        if next.native.is_none() || next.projects_grid() {
            Arc::make_mut(&mut next.homes).fill(None);
            // Measurement used listing order, before surviving homes were
            // available. Validate a one-shot sort on the final projection.
            if next.native.is_none() && !self.view.auto && !next.view.auto {
                next.view.sort = next.view.sort.or(self.view.sort);
            }
        }
        let retry_spills = !self.created_spills.is_empty() && next.auto_packs();
        let homes = Arc::make_mut(&mut next.homes);
        for (id, old) in previous.iter().copied().enumerate() {
            let Some(old) = old else { continue };
            if old >= self.cells.len() || !seen.insert(old) {
                return Err("invalid previous item ID".into());
            }
            if self.selected.contains(&old) {
                next.selected.insert(id);
            }
            if self.focus == Some(old) {
                next.focus = Some(id);
            }
            if self.anchor == Some(old) {
                next.anchor = Some(id);
            }
            if retry_spills && self.created_spills.contains(&old) {
                next.created_spills.insert(id);
            }
            homes[id] = self.homes[old].clone();
            if let Some(key) = self.items.get(old).and_then(|item| item.key.as_ref())
                && key.identity.starts_with(b"sample:")
                && let Some(item) = Arc::make_mut(&mut next.items).get_mut(id)
            {
                item.key = Some(key.clone());
            }
        }
        let mut rank = vec![0; self.priority.len()];
        for (position, &id) in self.priority.iter().enumerate() {
            rank[id] = position;
        }
        let mut order: Vec<_> = previous
            .iter()
            .map(|old| old.map_or(usize::MAX, |old| rank[old]))
            .collect();
        next.retry_pending(self, &rank, &mut order);
        Arc::make_mut(&mut next.priority).sort_by_key(|&id| order[id]);
        next.revision = self.revision;
        if self.cells.len() == previous.len()
            && previous
                .iter()
                .enumerate()
                .all(|(i, prev)| *prev == Some(i))
        {
            next.history = std::mem::take(&mut self.history);
            if next.native.is_none()
                || next
                    .grids
                    .iter()
                    .map(|g| (&g.screen.id, g.screen.work, g.screen.dpi))
                    .ne(self
                        .grids
                        .iter()
                        .map(|g| (&g.screen.id, g.screen.work, g.screen.dpi)))
            {
                next.history.forget_projection();
            }
        }
        if next.native.is_some() && !next.projects_grid() {
            // relisted measured these same identities before filling gaps.
            next.update_order();
        } else {
            next.project(Some((self, previous)));
        }
        next.focus = next.focus.or_else(|| next.selected.first().copied());
        next.anchor = next.anchor.or(next.focus);
        if !next.board.enabled() {
            next.board = std::mem::take(&mut self.board);
        }
        next.rebind_board(Some((self, previous)));
        *self = next;
        Ok(())
    }

    // Resolve the physical candidate using the very same grid projections as
    // the first frame. Trial placement is transient; never update preferences.
    pub fn grid_centers(&self) -> impl Iterator<Item = Point> + '_ {
        slots(&self.grids).map(|c| center(&self.grids, c))
    }

    pub fn anchor_sample(&mut self, point: Point) -> Result<(), String> {
        let cell = slots(&self.grids)
            .find(|&c| center(&self.grids, c) == point)
            .ok_or("试验格位与屏幕不符")?;
        self.compact_titles.take();
        if let Some(index) = self.cells.iter().position(|c| *c == cell) {
            self.cells.swap(0, index);
        } else {
            *self.cells.first_mut().ok_or("缺少试验样本")? = cell;
        }
        Ok(())
    }

    /// Replace only glyph runs and measurements. Even free-position residuals,
    /// temporary projections and the exact undo stack are independent of type.
    pub fn set_labels(
        &mut self,
        font: &LabelFont,
        visible: bool,
        measure: impl FnMut(u32) -> Result<MeasuredLabels, String>,
    ) -> Result<(), String> {
        font.validate()?;
        if self.label_font == *font && self.labels_visible() == visible {
            return Ok(());
        }
        if self.label_font != *font {
            self.refresh_labels(measure)?;
            self.label_font.clone_from(font);
        }
        self.hide_labels = !visible;
        self.painted_caption = None;
        self.pinned_title = None;
        Ok(())
    }

    /// The installed face and system metrics can change without changing
    /// the saved font. Stage all DPIs before replacing any live measurements.
    pub fn refresh_labels(
        &mut self,
        mut measure: impl FnMut(u32) -> Result<MeasuredLabels, String>,
    ) -> Result<(), String> {
        let mut by_dpi = BTreeMap::new();
        for grid in &self.grids {
            let dpi = grid.screen.dpi;
            if let std::collections::btree_map::Entry::Vacant(slot) = by_dpi.entry(dpi) {
                let text = measure(dpi)?;
                if text.labels.len() != self.cells.len()
                    || !(1..=2048).contains(&text.line_px)
                    || text.labels.iter().any(Vec::is_empty)
                    || !text.titles.is_empty() && text.titles.len() != self.cells.len()
                {
                    return Err("桌面文字与项目清单不匹配".into());
                }
                slot.insert(text);
            }
        }
        for grid in &mut self.grids {
            let text = &by_dpi[&grid.screen.dpi];
            grid.screen = Arc::new(Screen {
                id: grid.screen.id.clone(),
                line_px: text.line_px,
                labels: text.labels.clone(),
                ..*grid.screen
            });
            grid.titles = text.titles.as_slice().into();
        }
        self.compact_titles.take();
        self.display_names.take();
        self.painted_caption = None;
        self.pinned_title = None;
        Ok(())
    }

    /// Build and validate a replacement before cancelling any live pointer grab.
    /// The renderer may remeasure at a smaller scale and retry a crowded layout.
    pub fn reflow(&mut self, screens: Vec<Screen>) -> Result<(), ReflowError> {
        self.reflow_measured(screens, &BTreeMap::new(), &BTreeMap::new())
    }

    pub(crate) fn reflow_measured(
        &mut self,
        screens: Vec<Screen>,
        titles: &BTreeMap<u32, Vec<NativeTitle>>,
        slot_heights: &BTreeMap<u32, i32>,
    ) -> Result<(), ReflowError> {
        let count = screens
            .first()
            .ok_or_else(|| "no screens".to_owned())?
            .labels
            .len();
        if !self.grids.is_empty() && count != self.cells.len() {
            return Err(ReflowError::Invalid(
                "reflow requires the same item IDs".into(),
            ));
        }
        for (i, screen) in screens.iter().enumerate() {
            if screens[..i]
                .iter()
                .any(|s| s.id == screen.id || s.work.overlaps(screen.work))
            {
                return Err(ReflowError::Invalid(format!(
                    "duplicate screen or overlapping work areas: {}",
                    screen.id
                )));
            }
        }
        if (!self.items.is_empty() || self.native.is_some()) && self.items.len() != count {
            return Err(ReflowError::Invalid("layout item count mismatch".into()));
        }
        let mut view = self.view;
        let mut native = self.native.clone();
        if let Some(native) = &mut native {
            native.calibrate(&screens, &mut view)?;
        }
        let spacing = self.active_spacing(view, self.spacing);
        let mut grids = screens
            .into_iter()
            .map(|s| {
                let pitch = native.as_ref().map(|n| n.pitch(&s));
                let measured = titles.get(&s.dpi).map_or(&[][..], Vec::as_slice);
                let slot_height = slot_heights.get(&s.dpi).copied();
                Grid::new(s, count, view.size, pitch, measured, slot_height, spacing)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Grid::fit_pitch(&mut grids, view.size, count);
        let mut homes = if native.is_some() && !self.homes.is_empty() {
            self.homes.clone()
        } else {
            vec![None; count].into()
        };
        let snap = self.snap_native
            && (view.grid || view.auto)
            && (spacing.is_some() || grids.iter().map(Grid::capacity).sum::<usize>() >= count);
        let cells = if let Some(native) = &mut native
            && !snap
        {
            native.place(
                &grids,
                &mut homes,
                view.size,
                self.snap_native && !view.grid && !view.auto,
            )?
        } else {
            let cells: Vec<_> = slots(&grids).take(count).collect();
            if cells.len() < count {
                return Err(ReflowError::Capacity {
                    needed: count,
                    available: cells.len(),
                });
            }
            cells
        };
        let mut next = Self {
            grids,
            cells,
            spacing: self.spacing,
            snap_native: self.snap_native,
            label_font: self.label_font.clone(),
            hide_labels: self.hide_labels,
            homes,
            priority: (0..count).collect(),
            items: std::mem::take(&mut self.items),
            view,
            native,
            ..Self::default()
        };
        if self.grids.is_empty() {
            if next.native.is_none() || next.projects_grid() {
                next.project(None);
            }
            next.board = std::mem::take(&mut self.board);
            next.rebind_board(None);
            *self = next;
            return Ok(());
        }
        self.replace(next, &(0..count).map(Some).collect::<Vec<_>>())
            .map_err(Into::into)
    }

    // Explorer free placement can be denser than any rectangular grid.
    // Keep its physical coordinate system until alignment is enabled.
    fn active_spacing(&self, view: View, spacing: Option<(u16, u16)>) -> Option<(u16, u16)> {
        if self.native.is_some() && !view.grid && !view.auto {
            None
        } else {
            spacing
        }
    }

    pub(super) fn fits_layout(
        &self,
        view: View,
        follow: bool,
        spacing: Option<(u16, u16)>,
    ) -> bool {
        let spacing = self.active_spacing(view, spacing);
        self.grids
            .iter()
            .map(|g| g.capacity_at(view.size, follow, spacing))
            .sum::<usize>()
            >= self.cells.len()
    }

    pub(super) fn fits_size(&self, size: IconSize, follow: bool) -> bool {
        let view = View { size, ..self.view };
        self.fits_layout(view, follow, self.spacing)
            || self.spacing.is_some()
                && self.grids.first().is_some_and(|g| !g.custom)
                && self.fits_layout(view, follow, None)
    }

    pub(super) fn change_size(&mut self, size: IconSize) -> Result<(), String> {
        if self.icon_size() == Some(size) {
            return Ok(());
        }
        if !self.fits_size(size, false) {
            return Err("工作区不足，无法放大图标".into());
        }
        self.resize_grids(size, false);
        Ok(())
    }

    pub(super) fn resize_grids(&mut self, size: IconSize, follow: bool) {
        let spacing = self.active_spacing(self.view, self.spacing);
        if let Some(native) = &mut self.native {
            native.follow(follow);
        }
        for grid in &mut self.grids {
            if let Some(pitch) = &mut grid.pitch {
                pitch.follow = follow;
            }
            grid.resize(size, spacing);
        }
        Grid::fit_pitch(&mut self.grids, size, self.cells.len());
        self.view.size = size;
    }

    pub fn set_checkboxes(&mut self, enabled: bool) {
        for grid in &mut self.grids {
            if grid.screen.checkboxes != enabled {
                Arc::make_mut(&mut grid.screen).checkboxes = enabled;
            }
        }
    }

    pub(super) fn projects_grid(&self) -> bool {
        self.snap_native
            && (self.view.grid || self.view.auto)
            && self.grids.iter().map(Grid::capacity).sum::<usize>() >= self.cells.len()
    }

    /// Start normal placement after the host's pixel-exact import check.
    /// A dense Explorer layout has no lossless grid projection; leave it
    /// untouched until enough slots are available. Never create undo here.
    pub fn align_grid(&mut self) -> Result<bool, String> {
        if self.native.is_none() {
            return Ok(false);
        }
        if self.grids.is_empty() {
            return Err("请先测量原生桌面布局".into());
        }
        self.snap_native = true;
        if !self.projects_grid() {
            return Ok(false);
        }
        let before = self.cells.clone();
        self.project(None);
        if self.cells == before {
            return Ok(false);
        }
        self.cancel();
        self.sync_board();
        Ok(true)
    }

    // When toggling alignment the visible positions, not the previous
    // grid indices, are the starting point for nearest-slot placement.
    pub(super) fn rebase_spacing(&mut self, size: IconSize, follow: bool) {
        let images: Vec<_> = self
            .cells
            .iter()
            .map(|&c| self.grids[c.screen].icon(c))
            .collect();
        self.resize_grids(size, follow);
        for (c, image) in self.cells.iter_mut().zip(images) {
            *c = self.grids[c.screen].at_image(
                c.screen,
                Point {
                    x: image.left,
                    y: image.top,
                },
            );
        }
        self.compact_titles.take();
        for (id, &cell) in self.cells.iter().enumerate() {
            let screen = &self.grids[cell.screen].screen;
            if self.homes[id]
                .as_ref()
                .is_none_or(|h| h.screen == screen.id)
            {
                Arc::make_mut(&mut self.homes)[id] = Some(Home::new(screen, cell));
            }
        }
    }

    pub(super) fn reproject(&mut self) {
        if self.projects_grid() {
            self.project(None);
        } else if let Some(native) = &mut self.native
            && let Ok(cells) = native.place(&self.grids, &mut self.homes, self.view.size, false)
        {
            self.replace_cells(cells);
            self.update_order();
        } else {
            // The requested zoom may fit only after regular grid packing.
            self.project(None);
            if self.native.is_some() {
                self.remember_visible();
            }
        }
    }

    /// Record the image origin, not the label or a panel's temporary frame.
    /// Native pitch and grid origin are calibrated afresh on each launch;
    /// the archive stores work-relative pixels in col/row, plus edge overflow.
    pub fn archive_layout(&self) -> Result<LayoutRecord, String> {
        if self.native.is_none() {
            return Err("仅支持原生桌面布局".into());
        }
        let mut record = LayoutRecord {
            view: self.view,
            rows: Vec::with_capacity(self.items.len()),
            focus: None,
        };
        for &id in self.priority.iter() {
            let Some(key) = &self.items[id].key else {
                continue;
            };
            let c = self.cells[id];
            let grid = &self.grids[c.screen];
            if grid.screen.id.starts_with("transient:") {
                return Err("无法确定显示器身份，请先检查显示设置".into());
            }
            let rect = grid.icon(c);
            let mut h = Home::new(&grid.screen, c);
            let r = h.work;
            h.col = rect.left.clamp(r.left, r.right - 1) - r.left;
            h.row = rect.top.clamp(r.top, r.bottom - 1) - r.top;
            h.dx = rect.left - r.left - h.col;
            h.dy = rect.top - r.top - h.row;
            if h.dx.unsigned_abs() > 4096 || h.dy.unsigned_abs() > 4096 {
                return Err("图标超出显示范围".into());
            }
            if self.focus == Some(id) {
                record.focus = Some(key.clone());
            }
            record.rows.push((key.clone(), h));
        }
        Ok(record)
    }

    /// A display owns positions, not Explorer's flags, zoom or current focus.
    pub fn display_positions(&self) -> Result<LayoutRecord, String> {
        let mut record = self.archive_layout()?;
        record.view = View::default();
        record.focus = None;
        Ok(record)
    }

    /// Apply only to a candidate after a successful native reflow. Reserve
    /// existing identities before placing additions, with the current icon
    /// metrics and view. Neither this nor the board overlay is an undo step.
    pub fn restore_display(
        &mut self,
        mut positions: LayoutRecord,
        workspace: crate::shelf::Workspace,
    ) -> Result<(), String> {
        if self.native.is_none() || self.grids.is_empty() {
            return Err("需要原生桌面布局".into());
        }
        let selected = std::mem::take(&mut self.selected);
        let (focus, anchor) = (self.focus, self.anchor);
        positions.view = self.view;
        self.restore_rows(&positions);
        self.resolve_archive_cells();
        let additions: Vec<_> = self
            .homes
            .iter()
            .enumerate()
            .filter_map(|(id, home)| home.is_none().then_some(id))
            .collect();
        self.install_archive_cells()?;
        self.board.restore_display(workspace, &self.items);
        for id in additions {
            self.avoid_panels_for_new_item(id);
        }
        self.selected = selected;
        self.focus = focus;
        self.anchor = anchor;
        self.sync_board();
        Ok(())
    }

    /// Apply to a staged native desktop only. Missing monitors and new items
    /// use the native gap filler after all matching positions are reserved.
    pub fn restore_archive(
        &mut self,
        record: &LayoutRecord,
        size: Option<IconSize>,
    ) -> Result<(), String> {
        self.load_archive(record, size, self.spacing)
    }

    /// Resolve work-relative image pixels against the final size and pitch
    /// in one pass. The archive format remains independent of preferences.
    pub fn restore_archive_with_spacing(
        &mut self,
        record: &LayoutRecord,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
    ) -> Result<(), String> {
        Self::validate_spacing(spacing)?;
        let mut next = self.clone();
        next.snap_native = true;
        next.load_archive(record, size, spacing)?;
        *self = next;
        Ok(())
    }

    fn load_archive(
        &mut self,
        record: &LayoutRecord,
        size: Option<IconSize>,
        spacing: Option<(u16, u16)>,
    ) -> Result<(), String> {
        let measured = self
            .native
            .as_ref()
            .ok_or("需要原生桌面布局")?
            .measured_size();
        if size.is_some_and(|v| v != record.view.size) {
            return Err("图标尺寸与布局不一致".into());
        }
        self.restore_rows(record);
        self.spacing = spacing;
        self.resize_grids(size.unwrap_or(measured), size.is_none());
        self.resolve_archive_cells();
        self.install_archive_cells()?;
        self.sync_board();
        Ok(())
    }

    fn resolve_archive_cells(&mut self) {
        for home in Arc::make_mut(&mut self.homes) {
            let Some(h) = home else { continue };
            let Some(index) = self.grids.iter().position(|g| g.screen.id == h.screen) else {
                *home = None;
                continue;
            };
            let grid = &self.grids[index];
            let r = grid.screen.work;
            if h.col >= r.right - r.left || h.row >= r.bottom - r.top {
                *home = None;
                continue;
            }
            let point = Point {
                x: r.left + h.col + h.dx,
                y: r.top + h.row + h.dy,
            };
            let cell = grid.at_image(index, point);
            *home = Some(Home::new(&grid.screen, cell));
        }
    }

    fn install_archive_cells(&mut self) -> Result<(), String> {
        if self.projects_grid() {
            self.project(None);
            return Ok(());
        }
        if self.active_spacing(self.view, self.spacing).is_some() {
            return Err(ReflowError::CAPACITY_MESSAGE.into());
        }
        let cells = self.native.as_mut().unwrap().place(
            &self.grids,
            &mut self.homes,
            self.view.size,
            self.snap_native && !self.view.grid && !self.view.auto,
        )?;
        self.replace_cells(cells);
        self.update_order();
        Ok(())
    }

    // Project saved preferences onto available monitors, reserving all exact
    // fits before resolving collisions. Projection is never a user move.
    pub(super) fn project(&mut self, previous: Option<(&Self, &[Option<usize>])>) {
        let mut cells: Vec<_> = slots(&self.grids).take(self.cells.len()).collect();
        let mut taken = Occupancy::new(&self.grids, cells.len());
        let mut gaps = Vec::new();
        // An old pixel archive or Explorer snapshot can quantize two
        // images to the same slot. Reserve exact hits before residuals.
        let mut order = self.priority.clone();
        let snapping = self.native.is_some()
            && (self.view.grid || self.view.auto)
            && self.homes.iter().flatten().any(|h| h.dx != 0 || h.dy != 0);
        if snapping {
            Arc::make_mut(&mut order).sort_by_key(|&id| {
                self.homes[id]
                    .as_ref()
                    .map(|h| distance(Point::default(), Point { x: h.dx, y: h.dy }))
            });
        }
        for &id in order.iter() {
            let Some(home) = &self.homes[id] else {
                continue;
            };
            let screen = self.grids.iter().position(|g| g.screen.id == home.screen);
            if let Some(screen) = screen {
                let grid = &self.grids[screen];
                if grid.cols > 0 && grid.rows > 0 {
                    let mut cell = Cell {
                        screen,
                        col: home.col.min(grid.cols - 1),
                        row: home.row.min(grid.rows - 1),
                        dx: 0,
                        dy: 0,
                    };
                    let mut desired = center(&self.grids, cell);
                    if !self.view.grid && !self.view.auto {
                        let scale = |v: i32| {
                            (f64::from(v) * f64::from(grid.screen.dpi) / f64::from(home.measured))
                                .round() as i32
                        };
                        desired.x = desired.x.saturating_add(scale(home.dx));
                        desired.y = desired.y.saturating_add(scale(home.dy));
                        cell = grid.free(screen, desired);
                    } else if self.native.is_some() {
                        desired.x = desired.x.saturating_add(home.dx);
                        desired.y = desired.y.saturating_add(home.dy);
                    }
                    if home.col < grid.cols
                        && home.row < grid.rows
                        && taken.reserve(&self.grids, cell)
                    {
                        cells[id] = cell;
                    } else {
                        gaps.push((id, desired, Some(screen)));
                    }
                    continue;
                }
            }
            let (point, preferred) = previous
                .and_then(|(old, map)| {
                    let cell = old.cells[map[id]?];
                    let name = &old.grids[cell.screen].screen.id;
                    Some((
                        old.center(cell),
                        self.grids.iter().position(|g| g.screen.id == *name),
                    ))
                })
                .unwrap_or_else(|| (center(&self.grids, cells[id]), None));
            gaps.push((id, point, preferred));
        }
        fill_gaps(&self.grids, &mut cells, &mut taken, &gaps);
        if !gaps.is_empty() && self.native.is_some() && self.view.auto && self.view.sort.is_none() {
            self.preserve_native_order(&mut cells);
        }
        let missing = self.homes.iter().any(Option::is_none);
        let replay = !gaps.is_empty()
            && self.native.is_none()
            && !self.view.auto
            && self.view.sort.is_some()
            && !missing;
        if missing {
            let mut available = slots(&self.grids);
            for (id, home) in Arc::make_mut(&mut self.homes).iter_mut().enumerate() {
                if home.is_none() {
                    let c = available
                        .find(|c| taken.vacant(&self.grids, c))
                        .expect("capacity checked");
                    taken.remaining[c.screen] -= 1;
                    cells[id] = c;
                    *home = Some(Home::new(&self.grids[c.screen].screen, c));
                }
            }
        }
        self.replace_cells(cells);
        // A different row count or a missing screen can force a fallback
        // through an otherwise sorted column. Replay only the confirmed
        // order, never a fresh sort after a rename or an addition.
        if replay {
            let mut order = self.sorted();
            if order.as_slice() == self.priority.as_ref() {
                let mut affected = vec![false; self.grids.len()];
                for (id, ..) in gaps {
                    affected[self.cells[id].screen] = true;
                }
                order.retain(|&id| affected[self.cells[id].screen]);
                self.pack(&order);
            }
        }
        self.update_order();
        if snapping {
            // The next drag must displace the occupant of the slot it
            // actually sees, not the old colliding pixel preference.
            self.remember_visible();
        }
    }

    fn auto_packs(&self) -> bool {
        // Explorer's auto flag does not tell us its sort column. Until an
        // explicit in-session sort, its existing holes and order are authoritative.
        self.view.auto && (self.native.is_none() || self.view.sort.is_some()) && self.can_pack()
    }

    // Explorer did not supply a sort column. Preserve its sequence in
    // the available slots even when a pitch change removed the last row.
    fn preserve_native_order(&self, cells: &mut [Cell]) {
        for (screen, grid) in self.grids.iter().enumerate() {
            let mut residents = Vec::new();
            for (id, &c) in cells.iter().enumerate() {
                if c.screen == screen
                    && let Some(h) = &self.homes[id]
                    && h.screen == grid.screen.id
                {
                    residents.push((h.col, h.row, id));
                }
            }
            residents.sort_unstable();
            let mut positions: Vec<_> = residents.iter().map(|&(_, _, id)| cells[id]).collect();
            positions.sort_unstable();
            for ((_, _, id), c) in residents.into_iter().zip(positions) {
                cells[id] = c;
            }
        }
    }

    pub(super) fn update_order(&mut self) {
        if self.auto_packs() {
            self.pack(&self.sorted());
        } else if self.view.sort.is_some() {
            // A one-off sort must not silently become auto-arrange on
            // rescan. Remove its checkmark if the visual order now differs.
            let mut last = vec![None; self.grids.len()];
            for id in self.sorted() {
                let cell = self.cells[id];
                if last[cell.screen]
                    .replace(cell)
                    .is_some_and(|prev| prev > cell)
                {
                    self.view.sort = None;
                    break;
                }
            }
        }
    }

    pub(super) fn center(&self, cell: Cell) -> Point {
        center(&self.grids, cell)
    }

    // Give trapped titles the gap first, then work bottom-up so an upper
    // item's title can move above its image when it fits.
    // Only the static layout visits spatial buckets; every hit, frame and
    // UIA lookup then needs just its own entry and the active one.
    fn compact_titles(&self) -> &[CompactTitle] {
        self.compact_titles.get_or_init(|| {
            let m = self.grids[0].m;
            let buckets = |r: Rect| {
                let cols = r.left.div_euclid(m.step_x)..=(r.right - 1).div_euclid(m.step_x);
                let rows = r.top.div_euclid(m.step_y)..=(r.bottom - 1).div_euclid(m.step_y);
                cols.flat_map(move |x| rows.clone().map(move |y| (x, y)))
            };
            type Index = BTreeMap<(i32, i32), Vec<Rect>>;
            let reserve = |index: &mut Index, r| {
                for key in buckets(r) {
                    index.entry(key).or_default().push(r);
                }
            };
            let clear = |index: &Index, r| {
                buckets(r).all(|key| {
                    index
                        .get(&key)
                        .is_none_or(|group| group.iter().all(|other| !r.overlaps(*other)))
                })
            };
            let mut images = Index::new();
            let mut titles = Index::new();
            let mut entries = Vec::with_capacity(self.cells.len());
            for (id, &cell) in self.cells.iter().enumerate() {
                let work = self.grids[cell.screen].screen.work;
                let geometry = self.geometry_in(id, cell, work, false);
                if self.board.owner(id).is_none() {
                    reserve(&mut images, geometry.icon);
                }
                entries.push(CompactTitle {
                    geometry,
                    shared: false,
                });
            }
            let mut order: Vec<_> = entries
                .iter()
                .enumerate()
                .filter(|(id, e)| e.geometry.visible > 0 && self.board.owner(*id).is_none())
                .map(|(id, e)| {
                    let other = e
                        .geometry
                        .other_side(self.screen(id))
                        .filter(|g| clear(&images, g.label));
                    (id, other)
                })
                .collect();
            order.sort_unstable_by_key(|&(i, other)| {
                let icon = entries[i].geometry.icon;
                (other.is_some(), std::cmp::Reverse(icon.top), icon.left, i)
            });
            for (i, other) in order {
                let entry = &mut entries[i];
                if !clear(&titles, entry.geometry.ink()) {
                    if let Some(other) = other.filter(|g| clear(&titles, g.ink())) {
                        entry.geometry = other;
                    } else {
                        entry.shared = true;
                        continue;
                    }
                }
                reserve(&mut titles, entry.geometry.ink());
            }
            Arc::new(entries)
        })
    }

    pub(super) fn share_title(&self, a: usize, b: usize) -> bool {
        if self.hide_labels
            || self.native.is_none()
            || self.board.owner(a).is_some()
            || self.board.owner(b).is_some()
        {
            return false;
        }
        let slots = self.compact_titles();
        (slots[a].shared || slots[b].shared)
            && slots[a].geometry.ink().overlaps(slots[b].geometry.ink())
    }

    /// There is at most one expanded panel. Resolve it directly, once
    /// per hit or frame list, never by searching the other items.
    pub(super) fn unfolded_panel(&self) -> Option<Rect> {
        let id = self.expanded()?;
        let front = self.geometry(id, self.cells[id], None);
        (front.layer == Layer::Unfolded).then_some(front.bounds)
    }

    pub(super) fn geometry(&self, id: usize, c: Cell, panel: Option<Rect>) -> Geometry {
        let front = self.expanded() == Some(id);
        let mut g = if self.native.is_none() || self.hide_labels {
            self.geometry_in(id, c, self.screen(id).work, front)
        } else {
            let slots = self.compact_titles();
            let mut g = slots[id].geometry;
            if front {
                let mut expanded = self.geometry_in(id, c, self.screen(id).work, true);
                if expanded.layer == Layer::Unfolded || expanded.visible > g.visible {
                    expanded.layer = Layer::Unfolded;
                    return expanded;
                }
                // Selecting a short name must not move it back into the
                // other title's space, even for the first button-up.
                g.layer = Layer::Front;
            }
            let active = self
                .hot
                .or(self.focus)
                .or_else(|| self.selected.first().copied())
                .filter(|&i| self.board.owner(i).is_none());
            if active != Some(id)
                && (slots[id].shared
                    || active.is_some_and(|a| {
                        slots[a].shared && slots[a].geometry.ink().overlaps(g.ink())
                    }))
            {
                g.hide_title();
            }
            g
        };
        if !front && panel.is_some_and(|r| r.overlaps(g.label)) {
            g.hide_title();
        }
        g
    }

    // Static ink only. A selection, hover or expanded title is not an obstacle
    // when placing the shelf after a display change.
    pub(super) fn desktop_ink(&self, id: usize) -> Rect {
        let c = self.cells[id];
        let g = self.geometry_in(id, c, self.grids[c.screen].screen.work, false);
        if g.visible == 0 {
            g.icon
        } else {
            g.icon.enclosing(g.label)
        }
    }

    fn geometry_in(&self, id: usize, c: Cell, area: Rect, front: bool) -> Geometry {
        let grid = &self.grids[c.screen];
        let screen = &grid.screen;
        let p = grid.origin(c);
        let icon = grid.icon(c);
        let line = screen.line_px;
        let mut layer = if front { Layer::Front } else { Layer::Cell };
        if self.hide_labels {
            // Keep a zero-area EDIT/IME anchor. The old caption and all its
            // padding must be ordinary desktop, even for a selected icon.
            let x = icon.left + grid.m.icon / 2;
            let gap = px(screen.dpi, 3);
            let y = if icon.bottom + gap + line <= area.bottom || icon.top - gap - line < area.top {
                icon.bottom + gap
            } else {
                icon.top - gap
            };
            return Geometry {
                layer,
                bounds: icon,
                icon,
                label: Rect {
                    left: x,
                    right: x,
                    top: y,
                    bottom: y,
                },
                visible: 0,
            };
        }
        let pad = px(screen.dpi, 7);
        let below = if grid.pitch.is_some() {
            icon.bottom + px(screen.dpi, 3)
        } else {
            p.y + grid.m.icon + px(screen.dpi, 4)
        };
        let title = grid.titles.get(id);
        let full = screen.labels[id].len();
        let mut compact = full.min(title.map_or(2, |t| t.compact_lines));
        let mut compact_row = line;
        if self.label_font != LabelFont::default() || grid.custom {
            // Fold to one line before fitting the mask into a partial row.
            // A free icon can sit flush with the bottom: in that case let
            // the ordinary upward placement use full-size lines instead.
            let end = (p.y + grid.m.step_y).min(area.bottom);
            let space = (end - (below + 4).max(p.y + grid.m.icon + pad)).max(0);
            if space >= px(screen.dpi, 12) || p.y - area.top < line {
                compact_row = line.min(space.max(1));
                compact = compact.min((space / compact_row) as usize);
            }
        }
        // At the bottom prefer unfolding upwards to moving the icon under
        // the pointer. A short name already above a free icon is compact.
        let fit = |lines: usize, row: i32| {
            let available = ((area.bottom - p.y - grid.m.icon - pad) / row).max(0) as usize;
            let above = ((p.y - area.top) / row).max(0) as usize;
            let upwards = lines > available && above > available;
            (
                lines.min(if upwards { above } else { available }),
                row,
                upwards,
            )
        };
        let mut placement = fit(compact, compact_row);
        if front {
            let expanded = fit(full, line);
            if expanded.0 > 0 && expanded != placement {
                placement = expanded;
                layer = Layer::Unfolded;
            }
        }
        let (visible, row, upwards) = placement;
        let height = row * visible as i32;
        let top = if upwards { p.y - height } else { p.y };
        let mut width = title.map_or(grid.m.text_width, |t| t.width);
        if grid.custom {
            width = width.min((grid.span - 4).max(1));
        }
        // A title taking the last available pixel fills the usual 1px
        // gutter. Do not let that change the imported image or the pitch.
        let span = title
            .map_or(grid.span - 1, |_| {
                (grid.span - 1).max(width + 4).min(grid.span)
            })
            .max(grid.m.icon);
        let bounds = Rect {
            left: p.x,
            right: p.x + span,
            top,
            bottom: top + (grid.m.icon + pad + height),
        };
        let left = p.x + (span - width) / 2;
        let y = if upwards {
            top + px(screen.dpi, 2)
        } else {
            below
        };
        let label = Rect {
            left,
            right: left + width,
            top: y,
            bottom: y + height,
        };
        Geometry {
            layer,
            bounds,
            icon,
            label,
            visible,
        }
    }

    pub(super) fn frame(&self, id: usize, panel: Option<Rect>) -> Frame {
        let c = self.cells[id];
        self.frame_in(id, c, false, self.grids[c.screen].screen.work, panel)
    }

    fn frame_in(&self, id: usize, c: Cell, ghost: bool, area: Rect, panel: Option<Rect>) -> Frame {
        let screen = &self.grids[c.screen].screen;
        let Geometry {
            layer,
            bounds,
            icon,
            label,
            visible,
        } = if ghost {
            self.geometry_in(id, c, area, self.expanded() == Some(id))
        } else {
            self.geometry(id, c, panel)
        };
        let text = &screen.labels[id];
        let selected = self.selected.contains(&id);
        let hot = self.hot == Some(id) && !ghost;
        let checkbox = (screen.checkboxes && !ghost && (hot || selected)).then(|| {
            // A higher-DPI monitor must not scale the checkbox through the
            // centre. Keep the usual small-icon ratio (20px on 48px).
            let size = px(screen.dpi, 20).min(((icon.right - icon.left) * 5 / 12).max(1));
            let top = icon.top;
            let left = icon.left;
            Rect {
                left,
                top,
                right: left + size,
                bottom: top + size,
            }
        });
        Frame {
            id,
            layer,
            dpi: screen.dpi,
            image_size: icon.right - icon.left,
            bounds,
            icon,
            label,
            checkbox,
            lines: text[..visible].to_vec(),
            clipped: !self.hide_labels && visible < text.len(),
            line_px: screen.line_px,
            selected,
            hot,
            focused: !ghost && self.focus == Some(id),
            ghost,
        }
    }

    // Only cells sharing a source grid have comparable row/column offsets.
    fn group_offset(&self, first: Cell, member: Cell, target: &Grid) -> Point {
        if self.view.grid && self.native.is_none() {
            return Point {
                x: (member.col - first.col) * target.m.step_x,
                y: (member.row - first.row) * target.m.step_y,
            };
        }
        let a = self.center(first);
        let b = self.center(member);
        let ratio = if self.native.is_some() {
            1.0
        } else {
            target.screen.dpi as f64 / self.grids[first.screen].screen.dpi as f64
        };
        let scale = |n: i32| (n as f64 * ratio).round() as i32;
        Point {
            x: scale(b.x - a.x),
            y: scale(b.y - a.y),
        }
    }

    fn place_group(&self, cells: &mut [Cell], members: &[usize], screen: usize, desired: Point) {
        if !self.view.grid {
            self.free_group(members, screen, desired, |i, c| cells[i] = c);
            return;
        }
        let old = self.cells[members[0]];
        let target = &self.grids[screen];
        let delta = |i: usize| (self.cells[i].col - old.col, self.cells[i].row - old.row);
        let mut cols = 0..=target.cols - 1;
        let mut rows = 0..=target.rows - 1;
        for &i in members {
            let (x, y) = delta(i);
            cols = (*cols.start()).max(-x)..=(*cols.end()).min(target.cols - 1 - x);
            rows = (*rows.start()).max(-y)..=(*rows.end()).min(target.rows - 1 - y);
        }
        if cols.is_empty() {
            cols = 0..=target.cols - 1;
        }
        if rows.is_empty() {
            rows = 0..=target.rows - 1;
        }
        let anchor = slots(&self.grids)
            .filter(|c| c.screen == screen && cols.contains(&c.col) && rows.contains(&c.row))
            .min_by_key(|&c| distance(self.center(c), desired))
            .expect("nonempty target");
        for &i in members {
            let (x, y) = delta(i);
            cells[i] = Cell {
                screen,
                col: (anchor.col + x).clamp(0, target.cols - 1),
                row: (anchor.row + y).clamp(0, target.rows - 1),
                dx: 0,
                dy: 0,
            };
        }
    }

    fn free_group(
        &self,
        members: &[usize],
        screen: usize,
        desired: Point,
        mut place: impl FnMut(usize, Cell),
    ) {
        let target = &self.grids[screen];
        let first = self.cells[members[0]];
        let offset = |i: usize| self.group_offset(first, self.cells[i], target);
        // Clamp the shape, not each icon independently. A group can be
        // larger than the work area; then keep the grabbed icon in view.
        let (low, high) = target.limits(target.screen.work);
        let (mut min, mut max) = (low, high);
        for &i in members {
            let d = offset(i);
            min.x = min.x.max(low.x.saturating_sub(d.x));
            min.y = min.y.max(low.y.saturating_sub(d.y));
            max.x = max.x.min(high.x.saturating_sub(d.x));
            max.y = max.y.min(high.y.saturating_sub(d.y));
        }
        let constrain = |n: i32, l, h| if l <= h { n.clamp(l, h) } else { n };
        let x = constrain(desired.x, min.x, max.x);
        let y = constrain(desired.y, min.y, max.y);
        for &i in members {
            let d = offset(i);
            let at = Point {
                x: x.saturating_add(d.x),
                y: y.saturating_add(d.y),
            };
            place(i, target.free(screen, at));
        }
    }

    pub(super) fn drag_cells(&self, id: usize, origin: Point, p: Point) -> Vec<Cell> {
        let old = self.cells[id];
        let mut cells = self.cells.clone();
        if self.view.auto {
            return cells;
        }
        self.drop_groups(&mut cells, id, origin, p);
        // A finer-pitch monitor must not move independently while the
        // grabbed icon still snaps to its original cell.
        if cells[id] == old && self.held_slots().is_none() {
            return self.cells.clone();
        }
        if self.native.is_some() {
            return self.native_drop(id, cells);
        }
        let mut taken = Occupancy::new(&self.grids, cells.len());
        let mut gaps = Vec::new();
        for i in std::iter::once(id).chain(self.selected.iter().copied().filter(|&i| i != id)) {
            let cell = cells[i];
            if !taken.reserve(&self.grids, cell) {
                gaps.push((i, self.center(cell), Some(cell.screen)));
            }
        }
        for (i, &cell) in self.cells.iter().enumerate() {
            if !self.selected.contains(&i) && !taken.reserve(&self.grids, cell) {
                gaps.push((i, self.center(cell), Some(cell.screen)));
            }
        }
        fill_gaps(&self.grids, &mut cells, &mut taken, &gaps);
        cells
    }
}

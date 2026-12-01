//! The group and lattice stay fixed for one gesture. Only the pointer offset
//! and the tentative destination change until release or cancellation.
use super::{BTreeSet, DragPreview, Grid, Layout, Placement, Point, Rect};

#[derive(PartialEq)]
enum Landing {
    Blocked,
    Folder(usize),
    Cell(Point),
}

pub(super) struct Moving {
    pub(super) preview: DragPreview,
    grid: Option<DragGrid>,
    landing: Landing,
}

impl Moving {
    pub(super) fn new(layout: &Layout<'_>, selected: &BTreeSet<usize>) -> Self {
        Self {
            preview: DragPreview {
                delta: Point::default(),
                target: None,
                placements: Vec::new(),
            },
            grid: DragGrid::new(layout, selected),
            landing: Landing::Blocked,
        }
    }

    pub(super) fn update(
        &mut self,
        layout: &Layout<'_>,
        selected: &BTreeSet<usize>,
        origin: Point,
        pointer: Point,
    ) {
        let delta = Point {
            x: pointer.x.saturating_sub(origin.x),
            y: pointer.y.saturating_sub(origin.y),
        };
        self.preview.delta = delta;
        let landing = if !layout.grid.bounds.contains(pointer) {
            Landing::Blocked
        // The source must not block its own landing even when the pointer
        // crosses the midpoint from a grab near its trailing edge.
        } else if let Some(item) = layout.hit(pointer, None, |i| !selected.contains(&i.id)) {
            if item.folder {
                Landing::Folder(item.id)
            } else {
                Landing::Blocked
            }
        } else {
            self.grid
                .as_ref()
                .and_then(|grid| grid.snap(delta))
                .map_or(Landing::Blocked, Landing::Cell)
        };
        if landing == self.landing {
            return;
        }
        self.preview.placements.clear();
        self.preview.target = None;
        match landing {
            Landing::Folder(id) => self.preview.target = Some(id),
            Landing::Cell(delta) => self
                .grid
                .as_mut()
                .unwrap()
                .fill(delta, &mut self.preview.placements),
            Landing::Blocked => {}
        }
        self.landing = landing;
    }
}

const MAX_ITEMS: usize = 32_768;
const MAX_OFFSET: i32 = 65_536;

struct Slot {
    id: usize,
    x: i32,
    y: i32,
    image: Rect,
    moving: bool,
    on_grid: bool,
}

pub(super) struct DragGrid {
    origin: Point,
    step: Point,
    min_delta: Point,
    max_delta: Point,
    grid_end: Option<Point>,
    slots: Vec<Slot>,
    blockers: Vec<Rect>,
    source: BTreeSet<(i32, i32)>,
    vacated: Vec<(i32, i32)>,
}

impl DragGrid {
    pub(super) fn new(layout: &Layout<'_>, selected: &BTreeSet<usize>) -> Option<Self> {
        let Grid {
            bounds,
            origin,
            step,
        } = layout.grid;
        if step.x <= 0 || step.y <= 0 || !bounds.contains(origin) || layout.items.len() > MAX_ITEMS
        {
            return None;
        }
        let columns = bounds.right.checked_sub(origin.x)? / step.x;
        let rows = bounds.bottom.checked_sub(origin.y)? / step.y;
        if columns < 1 || rows < 1 {
            return None;
        }
        let mut ids = BTreeSet::new();
        let mut occupied = BTreeSet::new();
        let mut duplicate = BTreeSet::new();
        let mut slots = Vec::with_capacity(layout.items.len());
        for item in layout.items {
            let x = item.cell.x.checked_sub(origin.x)?;
            let y = item.cell.y.checked_sub(origin.y)?;
            if !ids.insert(item.id) {
                return None;
            }
            let on_grid = (0..columns * step.x).contains(&x)
                && (0..rows * step.y).contains(&y)
                && x <= MAX_OFFSET
                && y <= MAX_OFFSET
                && x % step.x == 0
                && y % step.y == 0;
            if on_grid && !occupied.insert((x, y)) {
                duplicate.insert((x, y));
            }
            slots.push(Slot {
                id: item.id,
                x,
                y,
                image: item.image,
                moving: selected.contains(&item.id),
                on_grid,
            });
        }
        if !duplicate.is_empty() {
            for s in &mut slots {
                s.on_grid &= !duplicate.contains(&(s.x, s.y));
            }
        }
        let mut moving = slots.iter().filter(|s| s.moving);
        let first = moving.next()?;
        let free = !first.on_grid || moving.any(|s| !s.on_grid);
        let source: BTreeSet<_> = slots
            .iter()
            .filter_map(|s| (s.moving && !free).then_some((s.x, s.y)))
            .collect();
        let blockers = slots
            .iter()
            .filter_map(|s| (!s.moving && (free || !s.on_grid)).then_some(s.image))
            .collect();
        let (min_delta, max_delta, grid_end) = if free {
            // Move an irregular selection as a rigid group. Do not increase
            // clipping of an icon that Explorer already put at an edge.
            let extent = slots
                .iter()
                .filter(|s| s.moving)
                .fold(first.image, |a, s| Rect {
                    left: a.left.min(s.image.left),
                    top: a.top.min(s.image.top),
                    right: a.right.max(s.image.right),
                    bottom: a.bottom.max(s.image.bottom),
                });
            (
                Point {
                    x: bounds.left.saturating_sub(extent.left).min(0),
                    y: bounds.top.saturating_sub(extent.top).min(0),
                },
                Point {
                    x: bounds.right.saturating_sub(extent.right).max(0),
                    y: bounds.bottom.saturating_sub(extent.bottom).max(0),
                },
                None,
            )
        } else {
            let (x, y) = (first.x, first.y);
            let (left, right, top, bottom) =
                source.iter().fold((x, x, y, y), |(l, r, t, b), &(x, y)| {
                    (l.min(x), r.max(x), t.min(y), b.max(y))
                });
            (
                Point { x: -left, y: -top },
                Point {
                    x: (columns - 1) * step.x - right,
                    y: (rows - 1) * step.y - bottom,
                },
                Some(Point {
                    x: right,
                    y: bottom,
                }),
            )
        };
        let vacated = Vec::with_capacity(source.len());
        Some(Self {
            origin,
            step,
            min_delta,
            max_delta,
            grid_end,
            slots,
            blockers,
            source,
            vacated,
        })
    }

    pub(super) fn snap(&self, delta: Point) -> Option<Point> {
        let snap = |value: i32, step: i32, min: i32, max: i32| {
            let step = i64::from(step);
            ((i64::from(value) + step / 2).div_euclid(step) * step)
                .clamp(i64::from(min), i64::from(max)) as i32
        };
        let x = snap(delta.x, self.step.x, self.min_delta.x, self.max_delta.x);
        let y = snap(delta.y, self.step.y, self.min_delta.y, self.max_delta.y);
        self.grid_end
            .is_none_or(|last| last.x + x <= MAX_OFFSET && last.y + y <= MAX_OFFSET)
            .then_some(Point { x, y })
    }

    pub(super) fn fill(&mut self, delta: Point, result: &mut Vec<Placement>) {
        if delta == Point::default() {
            return;
        }
        let overlaps_blocker = |image: Rect| {
            self.blockers
                .iter()
                .any(|other| image.intersection(*other).is_some())
        };
        if !self.blockers.is_empty()
            && self
                .slots
                .iter()
                .any(|s| s.moving && overlaps_blocker(s.image.translated(delta)))
        {
            return;
        }
        if self.grid_end.is_none() {
            // Free placement has no unambiguous slots to swap. Other icons
            // stay where they are; a collision cancels the entire move.
            result.extend(self.slots.iter().filter(|s| s.moving).map(|s| Placement {
                id: s.id,
                cell: Point {
                    x: self.origin.x + s.x + delta.x,
                    y: self.origin.y + s.y + delta.y,
                },
            }));
            return;
        }
        // Destination membership is the inverse translation of the source
        // group. Keep layout order for displaced occupants and nearest ties.
        let lands_at = |x, y| self.source.contains(&(x - delta.x, y - delta.y));
        self.vacated.clear();
        self.vacated.extend(
            self.slots
                .iter()
                .filter_map(|s| (s.moving && !lands_at(s.x, s.y)).then_some((s.x, s.y))),
        );
        for &Slot {
            id,
            x,
            y,
            moving,
            on_grid,
            image,
        } in &self.slots
        {
            let (x, y) = if moving {
                (x + delta.x, y + delta.y)
            } else if on_grid && lands_at(x, y) {
                // Every occupant under the translated group corresponds to
                // a genuinely vacated source cell (equal-size translation).
                let Some((index, _)) = self
                    .vacated
                    .iter()
                    .enumerate()
                    .filter(|(_, (vx, vy))| {
                        !overlaps_blocker(image.translated(Point {
                            x: vx - x,
                            y: vy - y,
                        }))
                    })
                    .min_by_key(|(_, (vx, vy))| {
                        let dx = i64::from(*vx) - i64::from(x);
                        let dy = i64::from(*vy) - i64::from(y);
                        dx * dx + dy * dy
                    })
                else {
                    result.clear();
                    return;
                };
                self.vacated.remove(index)
            } else {
                continue;
            };
            result.push(Placement {
                id,
                cell: Point {
                    x: self.origin.x + x,
                    y: self.origin.y + y,
                },
            });
        }
    }
}

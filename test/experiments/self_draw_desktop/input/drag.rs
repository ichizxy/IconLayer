//! The group and lattice stay fixed for one gesture. Only the pointer offset
//! and the tentative destination change until release or cancellation.
use super::{BTreeSet, DragPreview, Grid, Layout, Placement, Point};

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
    moving: bool,
}

pub(super) struct DragGrid {
    origin: Point,
    step: Point,
    min_delta: Point,
    max_delta: Point,
    last: Point,
    slots: Vec<Slot>,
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
        let mut source = BTreeSet::new();
        let mut slots = Vec::with_capacity(layout.items.len());
        for item in layout.items {
            let x = item.cell.x.checked_sub(origin.x)?;
            let y = item.cell.y.checked_sub(origin.y)?;
            if x < 0
                || x >= columns * step.x
                || x > MAX_OFFSET
                || x % step.x != 0
                || y < 0
                || y >= rows * step.y
                || y > MAX_OFFSET
                || y % step.y != 0
                || !ids.insert(item.id)
                || !occupied.insert((x, y))
            {
                return None;
            }
            let moving = selected.contains(&item.id);
            if moving {
                source.insert((x, y));
            }
            slots.push(Slot {
                id: item.id,
                x,
                y,
                moving,
            });
        }
        let &(x, y) = source.first()?;
        let (left, right, top, bottom) =
            source.iter().fold((x, x, y, y), |(l, r, t, b), &(x, y)| {
                (l.min(x), r.max(x), t.min(y), b.max(y))
            });
        let vacated = Vec::with_capacity(source.len());
        Some(Self {
            origin,
            step,
            min_delta: Point { x: -left, y: -top },
            max_delta: Point {
                x: (columns - 1) * step.x - right,
                y: (rows - 1) * step.y - bottom,
            },
            last: Point {
                x: right,
                y: bottom,
            },
            slots,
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
        (self.last.x + x <= MAX_OFFSET && self.last.y + y <= MAX_OFFSET).then_some(Point { x, y })
    }

    pub(super) fn fill(&mut self, delta: Point, result: &mut Vec<Placement>) {
        if delta == Point::default() {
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
        for &Slot { id, x, y, moving } in &self.slots {
            let (x, y) = if moving {
                (x + delta.x, y + delta.y)
            } else if lands_at(x, y) {
                // Every occupant under the translated group corresponds to
                // a genuinely vacated source cell (equal-size translation).
                let (index, _) = self
                    .vacated
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (vx, vy))| {
                        let dx = i64::from(*vx) - i64::from(x);
                        let dy = i64::from(*vy) - i64::from(y);
                        dx * dx + dy * dy
                    })
                    .expect("a displaced item has a vacated slot");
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

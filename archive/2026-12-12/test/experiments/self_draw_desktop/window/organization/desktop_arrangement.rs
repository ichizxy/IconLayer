use super::*;

struct Stationary<'a> {
    id: usize,
    item: &'a ItemId,
    cell: Point,
    folder: bool,
}

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn order(cell: Point) -> (i32, i32) {
    (cell.x, cell.y)
}

fn placement(item: &ItemId, cell: Point, profile: &Profile) -> DesktopPlacement {
    DesktopPlacement {
        item: item.clone(),
        pixels: DesktopPixels {
            x: cell.x,
            y: cell.y,
            dpi: profile.dpi,
        },
    }
}

#[derive(Clone, Copy)]
struct Lattice {
    first: Point,
    last: Point,
    step: Point,
}

impl Lattice {
    fn new(p: &Profile) -> Option<Self> {
        let grid = p.grid;
        let extent = |origin: i32, step: i32, start: i32, end: i32| {
            let first = start + (origin - start).rem_euclid(step);
            let end = end - step;
            (first <= end).then(|| (first, end - (end - first).rem_euclid(step)))
        };
        let (left, right) = extent(
            grid.origin.x,
            grid.step.x,
            grid.bounds.left,
            grid.bounds.right,
        )?;
        let (top, bottom) = extent(
            grid.origin.y,
            grid.step.y,
            grid.bounds.top,
            grid.bounds.bottom,
        )?;
        Some(Self {
            first: point(left, top),
            last: point(right, bottom),
            step: grid.step,
        })
    }

    fn slots(self) -> impl Iterator<Item = Point> {
        (self.first.x..=self.last.x)
            .step_by(self.step.x as usize)
            .flat_map(move |x| {
                (self.first.y..=self.last.y)
                    .step_by(self.step.y as usize)
                    .map(move |y| point(x, y))
            })
    }

    fn nearest(self, at: Point) -> Point {
        let axis = |at: i32, first: i32, last: i32, step: i32| {
            let delta = i64::from(at) - i64::from(first);
            let step = i64::from(step);
            let rounded = (delta + step / 2).div_euclid(step) * step + i64::from(first);
            rounded.clamp(i64::from(first), i64::from(last)) as i32
        };
        point(
            axis(at.x, self.first.x, self.last.x, self.step.x),
            axis(at.y, self.first.y, self.last.y, self.step.y),
        )
    }

    fn land_group(self, grip: &DragGrip, desired: Point, all_loose: bool) -> Option<Landing> {
        // Project the old spatial arrangement once. A common translation
        // keeps the row/column shape independent of which item was grabbed.
        let old: Vec<_> = grip
            .items
            .iter()
            .map(|item| self.nearest(item.cell))
            .collect();
        let anchor = old[grip.anchor];
        let left = old.iter().map(|cell| cell.x).min()?;
        let top = old.iter().map(|cell| cell.y).min()?;
        let right = old.iter().map(|cell| cell.x).max()?;
        let bottom = old.iter().map(|cell| cell.y).max()?;
        let target = self.nearest(desired);
        let at = point(
            target.x.clamp(
                anchor.x + self.first.x - left,
                anchor.x + self.last.x - right,
            ),
            target.y.clamp(
                anchor.y + self.first.y - top,
                anchor.y + self.last.y - bottom,
            ),
        );
        if all_loose && at == grip.anchor().cell {
            // A drag clamped to its starting seat (including at the edge)
            // must not silently rewrite the other members' old positions.
            return None;
        }
        let mut claimed = BTreeSet::new();
        let mut origins = BTreeMap::new();
        let mut deferred = Vec::new();
        // Reserve the grabbed item and all distinct well-formed seats first.
        // A previously stacked set keeps a common seat; other rows cannot
        // silently become stacked just because two old phases round alike.
        for i in std::iter::once(grip.anchor).chain(
            grip.desktop_order()
                .into_iter()
                .filter(|&i| i != grip.anchor),
        ) {
            let key = order(grip.items[i].cell);
            if let std::collections::btree_map::Entry::Vacant(entry) = origins.entry(key) {
                let seat = point(at.x + old[i].x - anchor.x, at.y + old[i].y - anchor.y);
                entry.insert(seat);
                if !claimed.insert(order(seat)) {
                    deferred.push((key, seat));
                }
            }
        }
        let mut stacked = BTreeSet::new();
        for (key, seat) in deferred {
            let actual = grip.anchor().cell;
            let projected = point(at.x + key.0 - actual.x, at.y + key.1 - actual.y);
            if let Some(empty) = self
                .slots()
                .filter(|&cell| !claimed.contains(&order(cell)))
                .min_by_key(|&cell| (distance(cell, projected), order(cell)))
            {
                claimed.insert(order(empty));
                origins.insert(key, empty);
            } else {
                stacked.insert(order(seat));
            }
        }
        Some(Landing {
            cells: grip
                .items
                .iter()
                .map(|item| origins[&order(item.cell)])
                .collect(),
            stacked,
        })
    }
}

pub(in crate::window) fn grid_slots(profile: &Profile) -> impl Iterator<Item = Point> {
    Lattice::new(profile).into_iter().flat_map(Lattice::slots)
}

#[derive(Default)]
struct Landing {
    cells: Vec<Point>,
    stacked: BTreeSet<(i32, i32)>,
}

impl Geometry {
    pub(super) fn plan_desktop(
        &self,
        p: &Profile,
        visuals: &[Visual],
        grip: &DragGrip,
        delta: Point,
        aim: DesktopAim,
    ) -> DropPlan {
        let grid = self.desktop_mode == DesktopPlacementMode::Grid;
        let all_loose = grip.items.iter().all(|item| item.home == Home::Desktop);
        if all_loose && delta == Point::default() {
            return Self::unchanged_grip(p, grip);
        }
        let selected: BTreeSet<_> = grip.rendered_ids().collect();
        let stationary: Vec<_> = visuals
            .iter()
            .filter_map(|v| {
                let id = v.item.id;
                let (item, home) = self.homes.get(&id)?;
                (*home == Home::Desktop && !selected.contains(&id)).then_some(Stationary {
                    id,
                    item,
                    cell: v.item.cell,
                    folder: v.item.folder,
                })
            })
            .collect();
        let lattice = grid.then(|| Lattice::new(p)).flatten();
        let native = if all_loose {
            self.native_return(grip, delta, p).filter(|cells| {
                if !grid {
                    return cells.iter().zip(&grip.items).all(|(cell, item)| {
                        point(cell.x - item.cell.x, cell.y - item.cell.y) == delta
                    });
                }
                cells.iter().all(|&cell| {
                    Visual::icon_rect(cell, p)
                        .intersection(p.grid.bounds)
                        .is_some()
                }) && (lattice
                    .is_some_and(|grid| cells.iter().all(|&cell| grid.nearest(cell) == cell))
                    || self
                        .direct_collisions(p, &stationary, cells, true)
                        .is_empty())
            })
        } else {
            None
        };
        let anchor = grip.anchor().cell;
        let desired = point(
            anchor.x.saturating_add(delta.x),
            anchor.y.saturating_add(delta.y),
        );
        let native_return = native.is_some();
        let landing = if let Some(cells) = native {
            Some(Landing {
                cells,
                ..Landing::default()
            })
        } else if let Some(lattice) = lattice {
            // Direct aiming still picks that nominal occupied seat, never
            // the off-grid coordinates of the item currently covering it.
            let occupied = {
                let reach = p.px(SNAP) / 2;
                stationary
                    .iter()
                    .map(|row| row.cell)
                    .filter(|cell| {
                        (cell.x - desired.x).abs() <= reach && (cell.y - desired.y).abs() <= reach
                    })
                    .min_by_key(|cell| (distance(*cell, desired), order(*cell)))
            };
            // Pointer gestures carry the artwork by its grab offset. Columns
            // contain its horizontal midpoint; rows snap its painted top to a
            // Shell Y anchor. An explicit IPC position is already a cell origin.
            let seat = occupied.unwrap_or_else(|| match aim {
                DesktopAim::Pointer { .. } if all_loose => {
                    let image = Visual::icon_rect(desired, p);
                    let middle_x = image.left + (p.icon - 1) / 2;
                    point(middle_x - lattice.step.x / 2, image.top)
                }
                _ => desired,
            });
            lattice.land_group(grip, seat, all_loose)
        } else if grid {
            None
        } else {
            let shift = clamp_free_group(p, grip, delta);
            Some(Landing {
                cells: grip
                    .items
                    .iter()
                    .map(|item| point(item.cell.x + shift.x, item.cell.y + shift.y))
                    .collect(),
                ..Landing::default()
            })
        };
        let Some(Landing {
            cells: landed,
            stacked,
        }) = landing
        else {
            return Self::unchanged_grip(p, grip);
        };
        if all_loose
            && landed
                .iter()
                .zip(&grip.items)
                .all(|(cell, item)| *cell == item.cell)
        {
            return Self::unchanged_grip(p, grip);
        }
        if let Some(lattice) = lattice
            && all_loose
            && !native_return
            && stacked.is_empty()
            && let DesktopAim::Pointer {
                hit: Some(pointed_icon),
            } = aim
            && !visuals
                .iter()
                .any(|v| v.item.folder && selected.contains(&v.item.id))
            && let Some(plan) =
                self.plan_dense_mouse_queue(p, lattice, grip, &landed, &stationary, pointed_icon)
        {
            return plan;
        }
        let paint_order = grip.desktop_order();
        let frames: Vec<_> = paint_order
            .iter()
            .map(|&i| loose_footprint(p, landed[i]))
            .collect();
        let mut preview = PlacementPreview {
            frames,
            dragged_ids: paint_order.iter().map(|&i| grip.items[i].render).collect(),
            ..PlacementPreview::default()
        };
        let mut items = Vec::new();
        let mut grid_stack: BTreeSet<_> = grip
            .items
            .iter()
            .zip(&landed)
            .filter_map(|(item, &cell)| {
                stacked
                    .contains(&order(cell))
                    .then(|| item.identity.clone())
            })
            .collect();
        preview.stacked = !grid_stack.is_empty();
        if let Some(lattice) = lattice {
            let blocked = self.direct_collisions(p, &stationary, &landed, native_return);
            let vacated = grip
                .items
                .iter()
                .filter(|item| item.home == Home::Desktop)
                .map(|item| item.cell);
            let pushed = push_grid(p, lattice, &stationary, &preview.frames, &blocked, vacated);
            let terminal = pushed.terminal;
            preview.stacked |= terminal.is_some();
            if let Some(terminal) = terminal {
                // Record every member of the forced stack, including any
                // native occupant that didn't change cells. Unshifted ones
                // stay below those actually previewed into that seat.
                let final_cells: BTreeMap<_, _> = pushed.moves.iter().copied().collect();
                for (id, row) in stationary.iter().enumerate() {
                    if final_cells.get(&id).copied().unwrap_or(row.cell) == terminal {
                        grid_stack.insert(row.item.clone());
                        if row.cell == terminal {
                            items.push(placement(row.item, terminal, p));
                        }
                    }
                }
                grid_stack.extend(
                    grip.items
                        .iter()
                        .zip(&landed)
                        .filter(|&(_, &cell)| cell == terminal)
                        .map(|(row, _)| row.identity.clone()),
                );
            }
            for (id, cell) in pushed.moves {
                let row = &stationary[id];
                if row.cell != cell {
                    items.push(placement(row.item, cell, p));
                    preview.displaced.push(DesktopShift {
                        render: row.id,
                        item: row.item.clone(),
                        rect: loose_footprint(p, cell),
                    });
                }
            }
        }
        if !self.grid_stack_hidden.is_empty() {
            // An existing stack can be carried together by stable ID. Moving
            // its members does not make the lower rows reachable by clicking.
            let mut translated = BTreeMap::<_, Vec<_>>::new();
            for (row, &cell) in grip.items.iter().zip(&landed) {
                translated
                    .entry((order(row.cell), order(cell)))
                    .or_default()
                    .push(row);
            }
            for rows in translated.into_values() {
                if rows.len() > 1
                    && rows
                        .iter()
                        .any(|row| self.grid_stack_hidden.contains(&row.render))
                {
                    grid_stack.extend(rows.into_iter().map(|row| row.identity.clone()));
                }
            }
            preview.stacked |= !grid_stack.is_empty();
        }
        items.extend(
            paint_order
                .iter()
                .map(|&i| placement(&grip.items[i].identity, landed[i], p)),
        );
        DropPlan {
            command: Some(Command::PlaceDesktopItems { items, grid_stack }),
            preview,
        }
    }

    fn direct_collisions(
        &self,
        p: &Profile,
        stationary: &[Stationary<'_>],
        landed: &[Point],
        native_return: bool,
    ) -> Vec<usize> {
        stationary
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                let occupied = loose_footprint(p, row.cell);
                landed
                    .iter()
                    .any(|&cell| {
                        loose_footprint(p, cell).intersection(occupied).is_some()
                            && !(native_return
                                && self.native_anchors.get(&row.id) == Some(&row.cell)
                                && Visual::icon_rect(cell, p)
                                    .intersection(Visual::icon_rect(row.cell, p))
                                    .is_none())
                    })
                    .then_some(i)
            })
            .collect()
    }

    fn plan_dense_mouse_queue(
        &self,
        profile: &Profile,
        lattice: Lattice,
        grip: &DragGrip,
        landed: &[Point],
        stationary: &[Stationary<'_>],
        pointed_icon: usize,
    ) -> Option<DropPlan> {
        if !self.grid_stack_hidden.is_empty() || !self.overflow.is_empty() {
            return None;
        }
        let slots: Vec<_> = lattice.slots().collect();
        let slot = |cell| slots.binary_search_by_key(&order(cell), |&p| order(p)).ok();
        let mut occupants = vec![None; slots.len()];
        for row in stationary {
            if occupants[slot(row.cell)?]
                .replace((row.id, row.item, row.folder))
                .is_some()
            {
                return None;
            }
        }
        let mut insertions = Vec::new();
        for (item, &cell) in grip.items.iter().zip(landed) {
            let source = slot(item.cell)?;
            let target = slot(cell)?;
            if occupants[source]
                .replace((item.render, &item.identity, false))
                .is_some()
            {
                return None;
            }
            insertions.push((source, target));
        }

        let (grabbed, pointed) = insertions[grip.anchor];
        let (id, _, folder) = occupants[pointed]?;
        if id != pointed_icon || folder || occupants[pointed + 1..].iter().any(Option::is_none) {
            return None;
        }
        insertions.sort_unstable();
        // The recorded multi-item case is an adjacent vertical pair grabbed
        // by its lower item, inserted over another adjacent vertical pair.
        match insertions.as_slice() {
            [_] => {}
            &[(a, b), (c, d)]
                if c == grabbed
                    && d == pointed
                    && slots[a].x == slots[c].x
                    && slots[c].y - slots[a].y == lattice.step.y
                    && slots[b].x == slots[d].x
                    && slots[d].y - slots[b].y == lattice.step.y => {}
            _ => return None,
        }

        let mut queue: Vec<_> = occupants
            .iter()
            .enumerate()
            .map(|(i, row)| row.map(|_| i))
            .collect();
        for &(source, target) in &insertions {
            let (src, _, _) = occupants[source]?;
            let (dst, _, folder) = occupants[target]?;
            if folder || insertions.iter().any(|&(index, _)| index == target) {
                return None;
            }
            // Match the recorded queues: when physical and Shell relative
            // order agree, land on the source side of the target; otherwise
            // take its slot. Shift only the occupied interval into the source.
            let old = source.cmp(&target);
            let rank = self
                .native_order
                .get(&src)?
                .cmp(self.native_order.get(&dst)?);
            if rank.is_eq() || old.is_eq() {
                return None;
            }
            for row in &occupants[source.min(target)..=source.max(target)] {
                self.native_order.get(&row.as_ref()?.0)?;
            }
            let end = if old == rank {
                if source < target {
                    target - 1
                } else {
                    target + 1
                }
            } else {
                target
            };
            let current = queue.iter().position(|&row| row == Some(source))?;
            if current < end {
                queue[current..=end].rotate_left(1);
            } else {
                queue[end..=current].rotate_right(1);
            }
        }

        let mut final_cells = BTreeMap::new();
        let mut items = Vec::new();
        let mut preview = PlacementPreview::default();
        for (end, start) in queue.into_iter().enumerate() {
            let Some(start) = start else { continue };
            let (render, item, _) = occupants[start]?;
            let cell = slots[end];
            final_cells.insert(render, cell);
            if start != end {
                items.push(placement(item, cell, profile));
                if !grip.items.iter().any(|g| g.render == render) {
                    preview.displaced.push(DesktopShift {
                        render,
                        item: item.clone(),
                        rect: loose_footprint(profile, cell),
                    });
                }
            }
        }
        for i in grip.desktop_order() {
            let render = grip.items[i].render;
            preview
                .frames
                .push(loose_footprint(profile, final_cells[&render]));
            preview.dragged_ids.push(render);
        }
        Some(DropPlan {
            command: (!items.is_empty()).then(|| Command::PlaceDesktopItems {
                items,
                grid_stack: BTreeSet::new(),
            }),
            preview,
        })
    }
}

fn distance(a: Point, b: Point) -> i64 {
    let x = i64::from(a.x) - i64::from(b.x);
    let y = i64::from(a.y) - i64::from(b.y);
    x * x + y * y
}

fn clamp_free_group(p: &Profile, grip: &DragGrip, shift: Point) -> Point {
    let first = grip.items[0].cell;
    let (left, top, right, bottom) = grip.items.iter().fold(
        (first.x, first.y, first.x, first.y),
        |(l, t, r, b), item| {
            (
                l.min(item.cell.x),
                t.min(item.cell.y),
                r.max(item.cell.x),
                b.max(item.cell.y),
            )
        },
    );
    let area = p.grid.bounds;
    let limit = |horizontal| {
        let (delta, lo, hi, area_start, area_end, step) = if horizontal {
            (shift.x, left, right, area.left, area.right, p.grid.step.x)
        } else {
            (shift.y, top, bottom, area.top, area.bottom, p.grid.step.y)
        };
        let min = area_start - lo;
        let max = area_end - hi - step;
        let (lower, upper) = if min <= max {
            (min, max)
        } else {
            // Even when the full grid footprints can't fit, preserve all
            // each member's currently visible icon pixels along this axis.
            // An already clipped edge member must not leave the canvas.
            grip.items
                .iter()
                .fold((i32::MIN, i32::MAX), |(lower, upper), item| {
                    let icon = Visual::icon_rect(item.cell, p);
                    let (start, end) = if horizontal {
                        (icon.left, icon.right)
                    } else {
                        (icon.top, icon.bottom)
                    };
                    let visible = (end.min(area_end) - start.max(area_start)).max(1);
                    (
                        lower.max(area_start + visible - end),
                        upper.min(area_end - visible - start),
                    )
                })
        };
        if lower > upper {
            return 0;
        }
        delta.clamp(lower, upper)
    };
    point(limit(true), limit(false))
}

#[derive(Default)]
struct Push {
    moves: Vec<(usize, Point)>,
    terminal: Option<Point>,
}

fn occupants_in(footprints: &[(usize, Rect)], tile: Rect) -> impl Iterator<Item = usize> + '_ {
    // All footprints have the same width, so both edges have the same
    // sort order. Search only the columns that can intersect this seat,
    // then use the exact physical rectangles for manually placed icons.
    let start = footprints.partition_point(|&(_, footprint)| footprint.right <= tile.left);
    footprints[start..]
        .iter()
        .take_while(move |&&(_, footprint)| footprint.left < tile.right)
        .filter_map(move |&(id, footprint)| footprint.intersection(tile).map(|_| id))
}

// As in the native roster projection, consume positions top-to-bottom,
// then the next column to the right. One wrap can reuse the source's seat.
fn push_grid(
    p: &Profile,
    lattice: Lattice,
    stationary: &[Stationary<'_>],
    targets: &[Rect],
    blocked: &[usize],
    vacated: impl Iterator<Item = Point>,
) -> Push {
    let Some(pivot) = blocked
        .iter()
        .map(|&id| lattice.nearest(stationary[id].cell))
        .min_by_key(|&cell| order(cell))
    else {
        return Push::default();
    };
    let area = p.grid.bounds;
    let slots: Vec<_> = lattice.slots().collect();
    let mut footprints: Vec<_> = stationary
        .iter()
        .enumerate()
        .map(|(id, row)| (id, loose_footprint(p, row.cell)))
        .collect();
    footprints.sort_unstable_by_key(|&(_, footprint)| footprint.left);
    let pivot = order(pivot);
    let key = |cell| {
        let (x, y) = order(cell);
        ((x, y) < pivot, x, y)
    };
    let mut taken = vec![false; stationary.len()];
    let mut pending = BTreeSet::new();
    let rank = |id: usize| {
        let cell = stationary[id].cell;
        (key(lattice.nearest(cell)), order(cell), id)
    };
    for &id in blocked {
        taken[id] = true;
        pending.insert(rank(id));
    }
    let start = slots.partition_point(|&cell| order(cell) < pivot);
    let mut result = Push::default();
    let mut last = point(targets[0].left, targets[0].top);
    for &slot in slots[start..].iter().chain(&slots[..start]) {
        let Some(&(first, _, _)) = pending.first() else {
            break;
        };
        let tile = loose_footprint(p, slot);
        if first > key(slot)
            || targets
                .iter()
                .any(|target| target.intersection(tile).is_some())
        {
            continue;
        }
        // A gap ends the chain. Only occupants along that chain are touched,
        // even when a manually positioned item occupies part of a slot.
        for id in occupants_in(&footprints, tile) {
            if !taken[id] {
                taken[id] = true;
                pending.insert(rank(id));
            }
        }
        let (_, _, id) = pending.pop_first().unwrap();
        result.moves.push((id, slot));
        last = slot;
    }
    if !pending.is_empty() {
        // Reuse a source's nominal cell or another open standard cell before
        // stacking. Never recreate an off-grid source as a displaced seat.
        for slot in vacated.map(|cell| lattice.nearest(cell)).chain(slots) {
            if pending.is_empty() {
                break;
            }
            let tile = loose_footprint(p, slot);
            if tile.intersection(area) != Some(tile)
                || targets
                    .iter()
                    .any(|target| target.intersection(tile).is_some())
                || result
                    .moves
                    .iter()
                    .any(|&(_, cell)| loose_footprint(p, cell).intersection(tile).is_some())
                || occupants_in(&footprints, tile).any(|id| !taken[id])
            {
                continue;
            }
            let (_, _, id) = pending.pop_first().unwrap();
            result.moves.push((id, slot));
            last = slot;
        }
    }
    if !pending.is_empty() {
        // All eligible seats were visited. Keep a real terminal stack rather
        // than forgetting a row or inventing an invisible grid position.
        result.terminal = Some(last);
        result
            .moves
            .extend(pending.into_iter().map(|(_, _, id)| (id, last)));
    }
    result
}

#[cfg(test)]
#[test]
fn queue_occupants_include_off_grid_overlaps_but_not_touching_edges() {
    let footprints = [
        (0, rect(-6, 1, 6, 5)),
        (1, rect(-4, -3, 6, 5)),
        (2, rect(-4, -5, 6, 5)),
        (3, rect(0, 0, 6, 5)),
        (4, rect(5, 4, 6, 5)),
        (5, rect(6, 0, 6, 5)),
    ];
    let tile = rect(0, 0, 6, 5);
    assert_eq!(
        occupants_in(&footprints, tile).collect::<Vec<_>>(),
        [1, 3, 4]
    );
}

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

impl Geometry {
    pub(super) fn plan_desktop(
        &self,
        p: &Profile,
        visuals: &[Visual],
        grip: &DragGrip,
        delta: Point,
        pointed_icon: Option<usize>,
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
        let native = if all_loose {
            self.native_return(grip, delta, p).filter(|cells| {
                grid || cells
                    .iter()
                    .zip(&grip.items)
                    .all(|(cell, item)| point(cell.x - item.cell.x, cell.y - item.cell.y) == delta)
            })
        } else {
            None
        };
        let anchor = grip.anchor().cell;
        let desired = point(
            anchor.x.saturating_add(delta.x),
            anchor.y.saturating_add(delta.y),
        );
        // A deliberate drop on an existing, possibly off-grid item keeps
        // the old occupied-seat behavior. It does not redefine the empty grid.
        let occupied_shift = grid
            .then(|| {
                let reach = p.px(SNAP) / 2;
                stationary
                    .iter()
                    .map(|row| row.cell)
                    .filter(|cell| {
                        (cell.x - desired.x).abs() <= reach && (cell.y - desired.y).abs() <= reach
                    })
                    .min_by_key(|cell| (distance(*cell, desired), order(*cell)))
                    .map(|seat| point(seat.x - anchor.x, seat.y - anchor.y))
            })
            .flatten()
            .filter(|&shift| clamp_group(p, grip, shift, false) == shift);
        let shift = occupied_shift.unwrap_or_else(|| clamp_group(p, grip, delta, grid));
        let landed = native.clone().unwrap_or_else(|| {
            grip.items
                .iter()
                .map(|item| point(item.cell.x + shift.x, item.cell.y + shift.y))
                .collect()
        });
        if all_loose
            && landed
                .iter()
                .zip(&grip.items)
                .all(|(cell, item)| *cell == item.cell)
        {
            return Self::unchanged_grip(p, grip);
        }
        if grid
            && all_loose
            && native.is_none()
            && let Some(pointed_icon) = pointed_icon
            && !visuals
                .iter()
                .any(|v| v.item.folder && selected.contains(&v.item.id))
            && let Some(plan) =
                self.plan_dense_mouse_queue(p, grip, &landed, &stationary, pointed_icon)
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
        let mut grid_stack = BTreeSet::new();
        if grid {
            let blocked: Vec<_> = stationary
                .iter()
                .enumerate()
                .filter_map(|(id, row)| {
                    let cell = loose_footprint(p, row.cell);
                    let direct = preview.frames.iter().any(|candidate| {
                        let origin = point(candidate.left, candidate.top);
                        candidate.intersection(cell).is_some()
                            && !(native.is_some()
                                && self.native_cells.get(&row.id) == Some(&row.cell)
                                && Visual::icon_rect(origin, p)
                                    .intersection(Visual::icon_rect(row.cell, p))
                                    .is_none())
                    });
                    direct.then_some(id)
                })
                .collect();
            let vacated = grip
                .items
                .iter()
                .filter(|item| item.home == Home::Desktop)
                .map(|item| item.cell);
            let pushed = push_grid(p, &stationary, &preview.frames, &blocked, vacated);
            let terminal = pushed.terminal;
            preview.stacked = terminal.is_some();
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

    fn plan_dense_mouse_queue(
        &self,
        profile: &Profile,
        grip: &DragGrip,
        landed: &[Point],
        stationary: &[Stationary<'_>],
        pointed_icon: usize,
    ) -> Option<DropPlan> {
        if !self.grid_stack_hidden.is_empty() || !self.overflow.is_empty() {
            return None;
        }
        let grid = profile.grid;
        let slots: Vec<_> = (grid.origin.x.max(grid.bounds.left)..=grid.bounds.right - grid.step.x)
            .step_by(grid.step.x as usize)
            .flat_map(|x| {
                (grid.origin.y.max(grid.bounds.top)..=grid.bounds.bottom - grid.step.y)
                    .step_by(grid.step.y as usize)
                    .map(move |y| point(x, y))
            })
            .collect();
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
                    && slots[c].y - slots[a].y == grid.step.y
                    && slots[b].x == slots[d].x
                    && slots[d].y - slots[b].y == grid.step.y => {}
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

fn clamp_group(p: &Profile, grip: &DragGrip, shift: Point, align: bool) -> Point {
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
    let anchor = grip.anchor().cell;
    let area = p.grid.bounds;
    let limit = |horizontal| {
        let (delta, lo, hi, area_start, area_end, anchor, origin, step) = if horizontal {
            (
                shift.x,
                left,
                right,
                area.left,
                area.right,
                anchor.x,
                p.grid.origin.x,
                p.grid.step.x,
            )
        } else {
            (
                shift.y,
                top,
                bottom,
                area.top,
                area.bottom,
                anchor.y,
                p.grid.origin.y,
                p.grid.step.y,
            )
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
        if align {
            let step = i64::from(step);
            let from = i64::from(anchor) - i64::from(origin);
            let first = (from + i64::from(lower) + step - 1).div_euclid(step);
            let last = (from + i64::from(upper)).div_euclid(step);
            if first <= last {
                let nearest = (from + i64::from(delta) + step / 2).div_euclid(step);
                return (nearest.clamp(first, last) * step - from) as i32;
            }
            // An oversized/off-grid group may have no legal lattice point.
            // Preserve its common translation and exposed icon pixels.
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

// As in the native roster projection, consume positions top-to-bottom,
// then the next column to the right. One wrap can reuse the source's seat.
fn push_grid(
    p: &Profile,
    stationary: &[Stationary<'_>],
    targets: &[Rect],
    blocked: &[usize],
    vacated: impl Iterator<Item = Point>,
) -> Push {
    let Some(pivot) = blocked
        .iter()
        .map(|&id| stationary[id].cell)
        .min_by_key(|&cell| order(cell))
    else {
        return Push::default();
    };
    let area = p.grid.bounds;
    let step = p.grid.step;
    let phase = |point: i32, left: i32, right: i32, step: i32| {
        left + (point - left)
            .rem_euclid(step)
            .min((right - left - step).max(0))
    };
    let x = phase(pivot.x, area.left, area.right, step.x);
    let y = phase(pivot.y, area.top, area.bottom, step.y);
    let slots: Vec<_> = (x..=area.right - step.x)
        .step_by(step.x as usize)
        .flat_map(|x| {
            (y..=area.bottom - step.y)
                .step_by(step.y as usize)
                .map(move |y| point(x, y))
        })
        .collect();
    let pivot = order(pivot);
    let key = |cell| {
        let (x, y) = order(cell);
        ((x, y) < pivot, x, y)
    };
    let mut taken = BTreeSet::new();
    let mut pending = BTreeSet::new();
    for &id in blocked {
        taken.insert(id);
        pending.insert((key(stationary[id].cell), id));
    }
    let start = slots.partition_point(|&cell| order(cell) < pivot);
    let mut result = Push::default();
    let mut last = point(targets[0].left, targets[0].top);
    for &slot in slots[start..].iter().chain(&slots[..start]) {
        let Some(&(first, _)) = pending.first() else {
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
        for (id, row) in stationary.iter().enumerate() {
            if !taken.contains(&id) && loose_footprint(p, row.cell).intersection(tile).is_some() {
                taken.insert(id);
                pending.insert((key(row.cell), id));
            }
        }
        let (_, id) = pending.pop_first().unwrap();
        result.moves.push((id, slot));
        last = slot;
    }
    if !pending.is_empty() {
        // An off-grid source can leave a real opening outside the phase of
        // the first blocked column. Use that opening (or an empty canonical
        // seat) before falling back to a terminal stack. The extra pass
        // never pushes stationary rows outside the forward shift chain.
        let origin = p.grid.origin;
        let canonical = (origin.x.max(area.left)..=area.right - step.x)
            .step_by(step.x as usize)
            .flat_map(|x| {
                (origin.y.max(area.top)..=area.bottom - step.y)
                    .step_by(step.y as usize)
                    .map(move |y| point(x, y))
            });
        for slot in vacated.chain(canonical) {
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
                || stationary.iter().enumerate().any(|(id, row)| {
                    !taken.contains(&id)
                        && loose_footprint(p, row.cell).intersection(tile).is_some()
                })
            {
                continue;
            }
            let (_, id) = pending.pop_first().unwrap();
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
            .extend(pending.into_iter().map(|(_, id)| (id, last)));
    }
    result
}

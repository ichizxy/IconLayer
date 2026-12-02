use super::*;

struct Stationary<'a> {
    id: usize,
    item: &'a ItemId,
    cell: Point,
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
    ) -> DropPlan {
        let grid = self.desktop_mode == DesktopPlacementMode::Grid;
        let all_loose = grip.items.iter().all(|item| item.home == Home::Desktop);
        if all_loose
            && (delta == Point::default()
                || grid && snap(delta.x, p.px(SNAP)) == 0 && snap(delta.y, p.px(SNAP)) == 0)
        {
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
        let step = p.px(SNAP);
        let desired = point(
            anchor.x.saturating_add(delta.x),
            anchor.y.saturating_add(delta.y),
        );
        let shift = if !grid {
            delta
        } else if let Some(seat) = stationary
            .iter()
            .map(|row| row.cell)
            .filter(|cell| {
                (cell.x - desired.x).abs() <= step / 2 && (cell.y - desired.y).abs() <= step / 2
            })
            .min_by_key(|cell| (distance(*cell, desired), order(*cell)))
        {
            point(seat.x - anchor.x, seat.y - anchor.y)
        } else if all_loose {
            point(snap(delta.x, step), snap(delta.y, step))
        } else {
            point(
                snap(desired.x, step) - anchor.x,
                snap(desired.y, step) - anchor.y,
            )
        };
        let shift = clamp_group(p, grip, shift);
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
        let order = grip.desktop_order();
        let frames: Vec<_> = order
            .iter()
            .map(|&i| loose_footprint(p, landed[i]))
            .collect();
        let mut preview = PlacementPreview {
            frames,
            dragged_ids: order.iter().map(|&i| grip.items[i].render).collect(),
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
        items.extend(
            order
                .iter()
                .map(|&i| placement(&grip.items[i].identity, landed[i], p)),
        );
        DropPlan {
            command: Some(Command::PlaceDesktopItems { items, grid_stack }),
            preview,
        }
    }
}

fn distance(a: Point, b: Point) -> i64 {
    let x = i64::from(a.x) - i64::from(b.x);
    let y = i64::from(a.y) - i64::from(b.y);
    x * x + y * y
}

fn clamp_group(p: &Profile, grip: &DragGrip, shift: Point) -> Point {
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
    let limit = |delta: i32,
                 lo: i32,
                 hi: i32,
                 area_start: i32,
                 area_end: i32,
                 span: i32,
                 horizontal: bool| {
        let min = area_start - lo;
        let max = area_end - hi - span;
        if min <= max {
            delta.clamp(min, max)
        } else {
            // Even when the full grid footprints can't fit, preserve all
            // each member's currently visible icon pixels along this axis.
            // An already clipped edge member must not leave the canvas.
            let (lower, upper) =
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
                    });
            if lower <= upper {
                delta.clamp(lower, upper)
            } else {
                0
            }
        }
    };
    point(
        limit(
            shift.x,
            left,
            right,
            p.grid.bounds.left,
            p.grid.bounds.right,
            p.grid.step.x,
            true,
        ),
        limit(
            shift.y,
            top,
            bottom,
            p.grid.bounds.top,
            p.grid.bounds.bottom,
            p.grid.step.y,
            false,
        ),
    )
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

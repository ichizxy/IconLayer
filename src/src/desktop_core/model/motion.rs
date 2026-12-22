//! A drag moves image centers in virtual desktop pixels. A cell belongs
//! to one monitor; a moving image (or part of a group) need not.
use super::*;

struct Shadow {
    id: usize,
    screen: usize,
    center: Point,
    size: i32,
    image_size: i32,
}

impl Grid {
    // Inclusive center limits. Explorer constrains the image; generated
    // layouts also reserve the footprint of the compact title.
    pub(super) fn limits(&self, area: Rect) -> (Point, Point) {
        let half = self.m.icon / 2;
        let (x, y, w, h) = if self.pitch.is_some() {
            (half, half, self.m.icon, self.m.icon)
        } else {
            let w = self.span - 1;
            (
                (w - self.m.icon) / 2 + half,
                px(self.screen.dpi, 2) + half,
                w,
                self.footprint_height(),
            )
        };
        (
            Point {
                x: area.left + x,
                y: area.top + y,
            },
            Point {
                x: area.right - w + x,
                y: area.bottom - h + y,
            },
        )
    }
}

impl Desktop {
    fn nearest_grid(&self, p: Point) -> Option<usize> {
        self.grids
            .iter()
            .enumerate()
            .filter(|(_, g)| g.cols > 0 && g.rows > 0)
            .min_by_key(|(_, g)| distance(g.clamp(p), p))
            .map(|(i, _)| i)
    }

    fn drag_area(&self) -> Rect {
        let mut r = self.grids[0].screen.work;
        for g in &self.grids[1..] {
            let w = g.screen.work;
            r.left = r.left.min(w.left);
            r.top = r.top.min(w.top);
            r.right = r.right.max(w.right);
            r.bottom = r.bottom.max(w.bottom);
        }
        r
    }

    // Generated layouts scale the grip and grid pitch together. Keep the
    // source geometry at the seam, then reach target scale over one icon's
    // travel. This depends only on position, including on a turn or re-entry.
    fn transition(&self, source: &Grid, target: &Grid, p: Point) -> f64 {
        if self.native.is_some() || source.screen.dpi == target.screen.dpi {
            return 1.0;
        }
        let depth = self
            .grids
            .iter()
            .filter(|g| g.cols > 0 && g.rows > 0 && g.screen.dpi != target.screen.dpi)
            .map(|g| distance(g.clamp(p), p))
            .min()
            .unwrap_or(u64::MAX);
        let here = distance(target.clamp(p), p);
        (((depth as f64).sqrt() - (here as f64).sqrt())
            / f64::from(source.m.icon.max(target.m.icon)))
        .clamp(0.0, 1.0)
    }

    fn projected_group(&self, id: usize, origin: Point, p: Point) -> Option<(usize, Point)> {
        let first = self.cells[id];
        // A mixed selection has no single DPI. Native groups also keep
        // their physical grip and spacing across displays.
        if self.native.is_some()
            || self
                .selected
                .iter()
                .any(|&i| self.cells[i].screen != first.screen)
        {
            return None;
        }
        let screen = self.nearest_grid(p)?;
        let factor = f64::from(self.grids[screen].screen.dpi)
            / f64::from(self.grids[first.screen].screen.dpi);
        let scale = |n: i32| (f64::from(n) * factor).round() as i32;
        let start = self.center(first);
        Some((
            screen,
            Point {
                x: p.x.saturating_add(scale(start.x - origin.x)),
                y: p.y.saturating_add(scale(start.y - origin.y)),
            },
        ))
    }

    // Take the smallest correction at each side across all work areas.
    // At a shared edge the other panel cancels the limit. At a stepped
    // corner the perpendicular gap restores it one pixel at a time.
    fn edge_shift(
        &self,
        center: Point,
        grip: Point,
        source: &Grid,
        target: &Grid,
        mix: impl Fn(i32, i32) -> i32,
    ) -> Point {
        let mut low = Point {
            x: i32::MAX,
            y: i32::MAX,
        };
        let mut high = low;
        for g in &self.grids {
            let w = g.screen.work;
            let (a, b) = source.limits(w);
            let (c, d) = target.limits(w);
            // Evaluate the opening at the grip, not at each companion.
            // A trailing row behind a step cannot push the grip sideways.
            let dx = grip
                .x
                .clamp(w.left, w.right)
                .saturating_sub(grip.x)
                .saturating_abs();
            let dy = grip
                .y
                .clamp(w.top, w.bottom)
                .saturating_sub(grip.y)
                .saturating_abs();
            let spill = |u: i32, v, gap| u.saturating_sub(v).max(0).saturating_add(gap);
            low.x = low.x.min(spill(mix(a.x, c.x), center.x, dy));
            low.y = low.y.min(spill(mix(a.y, c.y), center.y, dx));
            high.x = high.x.min(spill(center.x, mix(b.x, d.x), dy));
            high.y = high.y.min(spill(center.y, mix(b.y, d.y), dx));
        }
        Point {
            x: low.x - high.x,
            y: low.y - high.y,
        }
    }

    fn shadows(&self, id: usize, origin: Point, p: Point) -> Vec<Shadow> {
        // A mixed selection has neither a common grid nor a common DPI.
        // Keep every physical offset from the press until the actual drop.
        if let Some(slots) = self.held_slots() {
            return std::iter::once(id)
                .chain(self.selected.iter().copied().filter(|&i| i != id))
                .map(|id| {
                    let cell = self.cells[id];
                    let slot = slots.get(&id);
                    let start = slot.map_or_else(|| self.center(cell), |s| s.icon.middle());
                    let center = Point {
                        x: start.x.saturating_add(p.x.saturating_sub(origin.x)),
                        y: start.y.saturating_add(p.y.saturating_sub(origin.y)),
                    };
                    let screen = self.nearest_grid(center).unwrap_or(cell.screen);
                    let size = self.grids[cell.screen].m.icon;
                    Shadow {
                        id,
                        screen,
                        center,
                        size: slot.map_or(size, |s| s.icon.right - s.icon.left),
                        image_size: slot.map_or(size, |s| s.image_size),
                    }
                })
                .collect();
        }
        let group = self.projected_group(id, origin, p);
        let mut shadows = Vec::with_capacity(self.selected.len());
        // Keep each original shape together at the outside of the desktop.
        // A far companion already on another monitor must not pin the grip.
        let mut shifts = vec![(None, Point::default(), Point::default()); self.grids.len()];
        for i in std::iter::once(id).chain(self.selected.iter().copied().filter(|&i| i != id)) {
            let cell = self.cells[i];
            let source = &self.grids[cell.screen];
            let start = self.center(cell);
            let raw = Point {
                x: start.x.saturating_add(p.x.saturating_sub(origin.x)),
                y: start.y.saturating_add(p.y.saturating_sub(origin.y)),
            };
            let (screen, scaled, at) = if let Some((screen, anchor)) = group {
                let d = self.group_offset(self.cells[id], cell, &self.grids[screen]);
                (
                    screen,
                    Point {
                        x: anchor.x.saturating_add(d.x),
                        y: anchor.y.saturating_add(d.y),
                    },
                    p,
                )
            } else {
                let Some(screen) = self.nearest_grid(raw) else {
                    continue;
                };
                (screen, raw, raw)
            };
            let target = &self.grids[screen];
            let t = self.transition(source, target, at);
            let mix =
                |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
            let center = Point {
                x: mix(raw.x, scaled.x),
                y: mix(raw.y, scaled.y),
            };
            let (grip, lo, hi) = &mut shifts[cell.screen];
            let shift = self.edge_shift(center, *grip.get_or_insert(center), source, target, mix);
            lo.x = lo.x.max(shift.x);
            lo.y = lo.y.max(shift.y);
            hi.x = hi.x.min(shift.x);
            hi.y = hi.y.min(shift.y);
            shadows.push(Shadow {
                id: i,
                screen,
                center,
                size: mix(source.m.icon, target.m.icon),
                image_size: if t < 1.0 {
                    source.m.icon
                } else {
                    target.m.icon
                },
            });
        }
        for f in &mut shadows {
            let (_, lo, hi) = shifts[self.cells[f.id].screen];
            f.center.x = f.center.x.saturating_add(lo.x + hi.x);
            f.center.y = f.center.y.saturating_add(lo.y + hi.y);
            if group.is_none() {
                f.screen = self.nearest_grid(f.center).unwrap_or(f.screen);
                if self.native.is_some() {
                    f.size = self.grids[f.screen].m.icon;
                    f.image_size = f.size;
                }
            }
        }
        if self.enlarged_free_group(&shadows) {
            // Keep the grip first, then preserve all non-conflicting group
            // offsets. Use this exact projection again at button-up.
            let mut cells: Vec<_> = shadows
                .iter()
                .map(|s| self.grids[s.screen].free(s.screen, s.center))
                .collect();
            native::separate(&self.grids, &mut cells, 0..shadows.len());
            for (s, c) in shadows.iter_mut().zip(cells) {
                s.center = self.center(c);
            }
        }
        shadows
    }

    fn enlarged_free_group(&self, shadows: &[Shadow]) -> bool {
        self.native.is_some()
            && !self.view.grid
            && shadows.len() > 1
            && shadows
                .iter()
                .any(|s| s.size > self.grids[self.cells[s.id].screen].m.icon)
    }

    pub(in crate::model) fn drag_frames(
        &self,
        frames: &mut Vec<Frame>,
        id: usize,
        origin: Point,
        p: Point,
    ) {
        let start = frames.len();
        let area = self.drag_area();
        for s in self.shadows(id, origin, p) {
            if let Some(slot) = self.held_slots().and_then(|slots| slots.get(&s.id)) {
                let mut frame = self.slot_frame(slot);
                for r in [&mut frame.icon, &mut frame.label, &mut frame.bounds] {
                    let dx = p.x.saturating_sub(origin.x);
                    let dy = p.y.saturating_sub(origin.y);
                    r.left = r.left.saturating_add(dx);
                    r.right = r.right.saturating_add(dx);
                    r.top = r.top.saturating_add(dy);
                    r.bottom = r.bottom.saturating_add(dy);
                }
                frame.ghost = true;
                frame.hot = false;
                frame.focused = false;
                frames.push(frame);
                continue;
            }
            let g = &self.grids[s.screen];
            let image = Point {
                x: s.center.x - g.m.icon / 2,
                y: s.center.y - g.m.icon / 2,
            };
            // Signed residuals place even a straddling image exactly. Using
            // the whole desktop for titles avoids flipping at a vertical seam.
            let c = g.at_image(s.screen, image);
            let mut f = self.frame_in(s.id, c, true, area, None);
            f.image_size = s.image_size;
            if s.size != g.m.icon {
                let left = s.center.x - s.size / 2;
                let top = s.center.y - s.size / 2;
                let dy = if f.label.top < f.icon.top {
                    top - f.icon.top
                } else {
                    top + s.size - f.icon.bottom
                };
                f.icon = Rect {
                    left,
                    top,
                    right: left + s.size,
                    bottom: top + s.size,
                };
                f.label.top += dy;
                f.label.bottom += dy;
                f.bounds.left = f.bounds.left.min(left);
                f.bounds.top = f.bounds.top.min(top).min(f.label.top);
                f.bounds.right = f.bounds.right.max(f.icon.right);
                f.bounds.bottom = f.bounds.bottom.max(f.icon.bottom).max(f.label.bottom);
                if self.hide_labels {
                    f.bounds = f.icon;
                }
            }
            frames.push(f);
        }
        frames[start..].sort_unstable_by_key(|f| f.id);
    }

    pub(super) fn drop_groups(&self, cells: &mut [Cell], id: usize, origin: Point, p: Point) {
        if self.held_slots().is_some() {
            // The old desktop cells may even be on a disconnected monitor.
            // Snap projected centers, prioritising the grabbed item when a
            // tightly packed Dock would put two icons in the same grid slot.
            let mut taken = BTreeSet::new();
            for s in self.shadows(id, origin, p) {
                let target = &self.grids[s.screen];
                if target.cols == 0 || target.rows == 0 {
                    continue;
                }
                if !self.view.grid {
                    cells[s.id] = target.free(s.screen, s.center);
                } else if let Some(c) = slots(&self.grids)
                    .filter(|c| c.screen == s.screen && !taken.contains(c))
                    .min_by_key(|&c| distance(self.center(c), s.center))
                {
                    cells[s.id] = c;
                    taken.insert(c);
                }
            }
            return;
        }
        if let Some((screen, desired)) = self.projected_group(id, origin, p) {
            let members =
                std::iter::once(id).chain(self.selected.iter().copied().filter(|&i| i != id));
            self.place_group(cells, &members.collect::<Vec<_>>(), screen, desired);
            return;
        }
        // Only now assign physical centers to a display. Preserve offsets
        // within each source/destination pair and snap on the receiving grid.
        let shadows = self.shadows(id, origin, p);
        if self.enlarged_free_group(&shadows) {
            for s in shadows {
                cells[s.id] = self.grids[s.screen].free(s.screen, s.center);
            }
            return;
        }
        let mut groups = BTreeMap::<(usize, usize), (Point, Vec<usize>)>::new();
        for s in shadows {
            if self.grids[s.screen].cols == 0 || self.grids[s.screen].rows == 0 {
                continue;
            }
            groups
                .entry((self.cells[s.id].screen, s.screen))
                .or_insert_with(|| (s.center, Vec::new()))
                .1
                .push(s.id);
        }
        for ((_, screen), (desired, members)) in groups {
            self.place_group(cells, &members, screen, desired);
        }
    }

    // Freeze the actual projected centers before rescan retires the gesture
    // and renumbers the rows. The receipt and selection share source order.
    pub fn copy_centers(&self, release: Point) -> Vec<Point> {
        let Some((id, origin)) = self.drag_origin() else {
            return Vec::new();
        };
        let mut cells = self.cells.clone();
        self.drop_groups(&mut cells, id, origin, release);
        self.selection().map(|i| self.center(cells[i])).collect()
    }

    pub fn place_created(&mut self, created: &[(usize, Point)]) {
        let Some(&(first, _)) = created.first() else {
            return;
        };
        if !self.view.visible || created.iter().any(|&(i, _)| i >= self.cells.len()) {
            return;
        }
        self.cancel();
        self.select(first, Mods::default());
        self.selected.extend(created.iter().map(|&(id, _)| id));
        if self.view.auto {
            self.sync_board();
            return;
        }
        // A rescan only provisionally places the new rows. Unreserve the
        // entire batch, then give exact hits priority over fallback slots.
        let mut cells: Vec<_> = self.cells.iter().copied().map(Some).collect();
        for &(id, _) in created {
            cells[id] = None;
        }
        let fits = |cells: &[Option<Cell>], cell: Cell| {
            let grid = &self.grids[cell.screen];
            let bounds = grid.footprint(cell);
            cells
                .iter()
                .flatten()
                .all(|&c| c.screen != cell.screen || !bounds.overlaps(grid.footprint(c)))
        };
        for &(id, at) in created {
            let Some(screen) = self.nearest_grid(at) else {
                continue;
            };
            let free = self.grids[screen].free(screen, at);
            if (!self.view.grid || (free.dx == 0 && free.dy == 0)) && fits(&cells, free) {
                cells[id] = Some(free);
            }
        }
        // Canonical slots never overlap one another. Check them against
        // existing and exact placements once, only if a fallback is needed.
        let mut vacancies = None;
        for &(id, at) in created {
            if cells[id].is_some() {
                continue;
            }
            let available = vacancies.get_or_insert_with(|| {
                slots(&self.grids)
                    .filter(|&c| fits(&cells, c))
                    .map(|c| (c, self.center(c)))
                    .collect::<Vec<_>>()
            });
            let preferred = self.nearest_grid(at);
            let Some((index, _)) = available
                .iter()
                .enumerate()
                .min_by_key(|&(_, (c, center))| {
                    (preferred != Some(c.screen), distance(*center, at))
                })
            else {
                break;
            };
            // Preserve slot order for equal distances.
            cells[id] = Some(available.remove(index).0);
        }
        // An imported free layout can be denser than its grid. If exact
        // placements exhausted all slots, keep the original valid batch.
        let Some(cells) = cells.into_iter().collect::<Option<Vec<_>>>() else {
            self.sync_board();
            return;
        };
        self.commit_drag(cells);
        self.sync_board();
        // The single undoable operation is the file creation, not an
        // artificial layout move of its freshly inserted rows.
        self.clear_history();
    }
}

//! Container capture never takes over a file/item gesture. During capture,
//! compute one landing plan for both the visual hint and the final command.
use super::*;
use geometry::{center, dip, h, nearest, px, rect, shift, w};
use std::time::Instant;

#[derive(Clone)]
pub(super) struct Press {
    pub start: PanelFrame,
    pub part: Part,
    origin: Point,
    pub dragging: bool,
    velocity: liquid::Velocity,
}

enum Landing {
    Place(Placement, Edge),
    Join {
        target: PanelId,
        at: usize,
        marker: Rect,
    },
    Detach {
        placement: Placement,
        bounds: Rect,
    },
    Hold,
}

impl Press {
    pub(super) fn widths(&self, p: Point) -> Option<[u16; 5]> {
        let Part::Divider(field) = self.part else {
            return None;
        };
        Some(self.start.resized_columns(field, p.x - self.origin.x))
    }

    fn resizing(&self, p: Point, panel: &Panel) -> Rect {
        let mut r = self.start.bounds;
        let (width, height) = geometry::minimum(panel, self.start.dpi, panel.style.edge);
        if let Part::Resize { x, y } = self.part {
            let dx = p.x - self.origin.x;
            let dy = p.y - self.origin.y;
            if x < 0 {
                r.left = (r.left + dx).min(r.right - width);
            }
            if x > 0 {
                r.right = (r.right + dx).max(r.left + width);
            }
            if y < 0 {
                r.top = (r.top + dy).min(r.bottom - height);
            }
            if y > 0 {
                r.bottom = (r.bottom + dy).max(r.top + height);
            }
        }
        r
    }

    pub(super) fn preview(
        &self,
        p: Point,
        panel: &Panel,
        m: &Monitor,
        items: &[usize],
        first: Offset,
    ) -> PanelFrame {
        if let Part::Resize { .. } = self.part {
            return geometry::project(
                panel,
                m,
                items,
                first,
                None,
                false,
                Some(self.resizing(p, panel)),
                panel.active_tab().widths,
            );
        }
        // Preserve the exact physical grip while the cursor crosses a DPI
        // boundary. Rescale into the destination work area only on release.
        let mut f = self.start.clone();
        f.hot = None;
        f.paint.transfer = None;
        f.translate(p.x - self.origin.x, p.y - self.origin.y);
        f
    }

    fn ghost(&self, p: Point) -> Option<(TabId, Rect)> {
        let Part::Tab(id) = self.part else {
            return None;
        };
        let tab = self.start.tabs.iter().find(|t| t.id == id)?;
        Some((
            id,
            shift(tab.bounds, p.x - self.origin.x, p.y - self.origin.y),
        ))
    }

    fn landing(&self, p: Point, board: &Board) -> Landing {
        let Some(panel) = board.workspace.panel(self.start.id) else {
            return Landing::Hold;
        };
        let tab = matches!(self.part, Part::Tab(_));
        if let Part::Resize { .. } = self.part {
            let r = self.resizing(p, panel);
            let m = board
                .monitors
                .iter()
                .find(|m| m.id == panel.placement.screen)
                .unwrap_or(&board.monitors[0]);
            return Landing::Place(
                Placement {
                    screen: m.id.clone(),
                    x: dip(m.dpi, r.left - m.work.left),
                    y: dip(m.dpi, r.top - m.work.top),
                    width: dip(m.dpi, w(r)),
                    height: dip(m.dpi, h(r)),
                },
                panel.style.edge,
            );
        }
        if let Some(f) = board
            .frames
            .iter()
            .rev()
            .find(|f| (tab || f.id != panel.id) && f.hit(p).is_some())
            && f.grip.contains(p)
            && (panel.id == f.id || !panel.locked && !f.locked)
        {
            let gap = f.tabs.iter().find(|t| p.x < center(t.bounds).x);
            let (at, x) = if let Some(t) = gap {
                (t.index, t.bounds.left)
            } else if let Some(t) = f.tabs.last() {
                (t.index + 1, t.bounds.right)
            } else {
                (usize::MAX, f.grip.right - px(f.dpi, 12))
            };
            let d = px(f.dpi, 2).max(1);
            return Landing::Join {
                target: f.id,
                at,
                marker: rect(x - d / 2, f.grip.top + d, d, h(f.grip) - 2 * d),
            };
        }
        if panel.locked {
            return Landing::Hold;
        }
        let Some(m) = nearest(&board.monitors, p) else {
            return Landing::Hold;
        };
        let grip = if let Some((_, r)) = self.ghost(self.origin) {
            r
        } else if self.start.collapsed && self.start.paint.closed == 255 {
            // An upward island preview is not part of the saved placement.
            self.start.grip
        } else {
            self.start.bounds
        };
        let mut placement = Placement {
            screen: m.id.clone(),
            x: dip(m.dpi, p.x - m.work.left) - dip(self.start.dpi, self.origin.x - grip.left),
            y: dip(m.dpi, p.y - m.work.top) - dip(self.start.dpi, self.origin.y - grip.top),
            ..panel.placement.clone()
        };
        let bounds = geometry::bounds(panel, &placement, m, self.start.collapsed, self.start.total);
        // A lateral nudge keeps the chosen edge. Pulling away from it is a
        // deliberate undock; don't spring back across the monitor on release.
        let edge = panel.style.edge;
        if !tab && panel.style.layout == Layout::Dock && edge != Edge::Free {
            let dx = px(m.dpi, placement.x) + m.work.left - bounds.left;
            let dy = px(m.dpi, placement.y) + m.work.top - bounds.top;
            let away = match edge {
                Edge::Left => dx,
                Edge::Right => -dx,
                Edge::Top => dy,
                Edge::Bottom => -dy,
                Edge::Free => 0,
            };
            if away > px(m.dpi, 24) {
                if edge.vertical() {
                    std::mem::swap(&mut placement.width, &mut placement.height);
                    let (width, height) = geometry::projected_size(
                        panel,
                        Edge::Free,
                        &placement,
                        m,
                        self.start.collapsed,
                        self.start.total,
                    );
                    placement.x = dip(m.dpi, p.x - m.work.left - width / 2);
                    placement.y = dip(m.dpi, p.y - m.work.top - height / 2);
                }
                return Landing::Place(placement, Edge::Free);
            }
        }
        placement.x = dip(m.dpi, bounds.left - m.work.left);
        placement.y = dip(m.dpi, bounds.top - m.work.top);
        if tab {
            Landing::Detach { placement, bounds }
        } else {
            Landing::Place(placement, edge)
        }
    }

    fn commit(&self, workspace: &mut Workspace, landing: Landing) -> AppResult<()> {
        let source = self.start.id;
        let id = match landing {
            Landing::Place(place, edge) => {
                workspace.place(source, place)?;
                if let Some(panel) = workspace.panel_mut(source) {
                    panel.style.edge = edge;
                    if matches!(self.part, Part::Resize { .. }) {
                        panel.style.fit_content = false;
                    }
                }
                source
            }
            Landing::Join { target, at, .. } => {
                if let Part::Tab(tab) = self.part {
                    workspace.move_tab(tab, target, at)?;
                } else {
                    workspace.merge(source, target, at)?;
                }
                if let Some(p) = workspace.panel_mut(target) {
                    p.collapsed = false;
                }
                target
            }
            Landing::Detach { placement, .. } => {
                let Part::Tab(tab) = self.part else {
                    return Ok(());
                };
                workspace.detach(tab, placement)?
            }
            Landing::Hold => return Ok(()),
        };
        workspace.raise(id)
    }
}

impl Board {
    pub fn column_drag(&self) -> Option<(PanelId, Sort)> {
        let press = self.press.as_ref()?;
        let Part::Divider(field) = press.part else {
            return None;
        };
        Some((press.start.id, field))
    }

    pub fn capturing(&self) -> bool {
        self.press.is_some()
    }

    pub fn dragging(&self) -> bool {
        self.press.as_ref().is_some_and(|press| press.dragging)
    }

    // Button-up may be the first sample across the drag threshold. Decide
    // without moving the live board before the host accepts the operation.
    pub fn starts_drag(&self, p: Point) -> bool {
        let Some(press) = &self.press else {
            return false;
        };
        if press.dragging || !self.enabled || self.pointer == Some(p) {
            return false;
        }
        let draggable = match press.part {
            Part::Grip | Part::Body | Part::Resize { .. } => !press.start.locked,
            Part::Tab(_) => true,
            _ => false,
        };
        let delta = press
            .origin
            .x
            .abs_diff(p.x)
            .max(press.origin.y.abs_diff(p.y));
        draggable && delta >= px(press.start.dpi, 4).max(2) as u32
    }

    pub fn down(&mut self, p: Point) -> bool {
        self.down_at(p, Instant::now())
    }

    /// Use the same monotonic timeline for the whole capture, including
    /// a button-up that supplies the final pointer sample.
    pub fn down_at(&mut self, p: Point, now: Instant) -> bool {
        self.down_projected(p, now, None)
    }

    /// Mapped tabs add a navigation bar and have their own horizontal pan.
    /// Take their visible divider, then share normal board capture and commit.
    pub fn down_projected(&mut self, p: Point, now: Instant, view: Option<&PanelFrame>) -> bool {
        let Some(mut hit) = self.hit(p) else {
            return false;
        };
        let Some(frame) = self.frames.iter().find(|f| f.id == hit.panel) else {
            return false;
        };
        let frame = if let Some(v) = view
            && v.id == frame.id
            && v.active == frame.active
            && v.bounds == frame.bounds
            && let Some(
                edge @ Hit {
                    part: Part::Divider(_),
                    ..
                },
            ) = v.hit(p)
        {
            hit = edge;
            v
        } else {
            frame
        };
        if matches!(hit.part, Part::Item(_)) {
            return false;
        }
        self.glide = None;
        self.press = Some(Press {
            start: frame.clone(),
            origin: p,
            part: hit.part,
            dragging: false,
            velocity: liquid::Velocity::new(now),
        });
        self.pointer = Some(p);
        self.dropping = false;
        if hit.part == Part::Pan {
            self.drag_pan(p);
        }
        self.feedback();
        true
    }

    fn drag_pan(&mut self, p: Point) {
        if let Some(press) = &self.press
            && let Some(table) = press.start.details()
        {
            self.pans
                .insert(press.start.active, table.drag(press.origin, p));
            self.refresh(false);
        }
    }

    pub fn move_to(&mut self, p: Point) {
        // Ordinary desktop hover has no velocity and needs no clock read.
        self.move_sample(p, Instant::now);
    }

    pub fn move_to_at(&mut self, p: Point, now: Instant) {
        self.move_sample(p, || now);
    }

    fn move_sample(&mut self, p: Point, time: impl FnOnce() -> Instant) {
        if !self.enabled || self.pointer == Some(p) {
            return;
        }
        let starts_drag = self.starts_drag(p);
        self.edge_origin = None;
        let previous = self.pointer.replace(p);
        if self
            .press
            .as_ref()
            .is_some_and(|press| press.part == Part::Pan)
        {
            self.drag_pan(p);
            return;
        }
        if let Some(press) = &mut self.press {
            if let Some(old) = previous {
                press.velocity.track(old, p, time());
            }
            press.dragging |= starts_drag;
        } else if !self.dropping
            && !self.frames.iter().any(|f| {
                f.bounds.contains(p)
                    || previous.is_some_and(|old| f.bounds.contains(old))
                    || f.hot.is_some()
            })
        {
            return;
        }
        self.refresh(false);
    }

    pub fn up(&mut self, p: Point) -> AppResult<Option<Intent>> {
        self.up_at(p, Instant::now())
    }

    pub fn up_at(&mut self, p: Point, now: Instant) -> AppResult<Option<Intent>> {
        if self.press.is_none() {
            return Ok(None);
        }
        if self.pointer != Some(p) {
            self.move_to_at(p, now);
        }
        let Some(press) = self.press.take() else {
            return Ok(None);
        };
        self.pointer = Some(p);
        let mut workspace = self.workspace.clone();
        let id = press.start.id;
        let mut release = None;
        if let Some(widths) = press.widths(p) {
            if let Some(tab) = workspace
                .panel_mut(id)
                .filter(|panel| panel.active == press.start.active)
                .and_then(|panel| panel.tabs.iter_mut().find(|t| t.id == press.start.active))
            {
                tab.widths = widths;
            }
        } else if press.dragging {
            let landing = press.landing(p, self);
            if self.animate && press.start.style.duration_ms != 0 {
                release = match landing {
                    Landing::Join { target, .. } => {
                        let mover = self.frames.iter().find(|f| f.id == id).unwrap();
                        Some(Release::Join(target, Transfer::new(mover, press.ghost(p))))
                    }
                    Landing::Detach { .. } => press.ghost(p).map(|(tab, r)| Release::Split(tab, r)),
                    Landing::Place(..) if matches!(press.part, Part::Grip | Part::Body) => {
                        press.velocity.release(id, press.start.dpi, now)
                    }
                    _ => None,
                };
            }
            if let Err(e) = press.commit(&mut workspace, landing) {
                self.refresh(true);
                return Err(e);
            }
        } else if self.hit(p)
            == Some(Hit {
                panel: id,
                part: press.part,
            })
        {
            match press.part {
                Part::Column(column) => {
                    let sort = if press.start.sort == Some(column) {
                        match column {
                            Sort::Name => Sort::NameDescending,
                            Sort::Type => Sort::TypeDescending,
                            Sort::Modified => Sort::ModifiedAscending,
                            Sort::Size => Sort::SizeDescending,
                            Sort::Extension => Sort::ExtensionDescending,
                            _ => unreachable!(),
                        }
                    } else {
                        column
                    };
                    self.refresh(false);
                    return Ok(Some(Intent::Sort(press.start.active, sort)));
                }
                Part::More => {
                    self.refresh(false);
                    return Ok(Some(Intent::More(id)));
                }
                Part::Tab(tab) => workspace.activate(tab)?,
                Part::Fold => {
                    if let Some(panel) = workspace.panel_mut(id) {
                        panel.collapsed = !press.start.collapsed;
                    }
                }
                Part::Grip if press.start.collapsed => {
                    if let Some(panel) = workspace.panel_mut(id) {
                        panel.collapsed = false;
                    }
                }
                _ => {}
            }
            workspace.raise(id)?;
        }
        self.publish(workspace, release);
        Ok(None)
    }

    pub fn cancel(&mut self) {
        if self.press.take().is_some() || self.dropping {
            self.dropping = false;
            self.pointer = None;
            self.refresh(true);
        }
    }

    pub fn leave(&mut self) {
        if self.press.is_none() && self.pointer.take().is_some() {
            if self.glide.as_ref().is_some_and(|g| g.settled()) {
                self.glide = None;
            }
            self.dropping = false;
            self.refresh(false);
        }
    }

    pub fn cycle(&mut self, panel: PanelId, steps: i32) -> bool {
        if self.capturing() {
            return false;
        }
        let Some(p) = self.workspace.panel_mut(panel) else {
            return false;
        };
        if p.tabs.len() < 2 {
            return false;
        }
        let Some(i) = p.tabs.iter().position(|t| t.id == p.active) else {
            return false;
        };
        let next = (i as i64 + i64::from(steps)).rem_euclid(p.tabs.len() as i64) as usize;
        if i != next {
            self.glide = None;
            p.active = p.tabs[next].id;
            self.revision = self.revision.wrapping_add(1);
            self.project_placements();
            self.refresh(false);
        }
        true
    }
}

impl PanelFrame {
    // Keep insertion addressing independent of the animated displacement.
    pub(super) fn make_space(&mut self, p: Point) {
        let (to, _) = self.insertion(p);
        if to.at == usize::MAX {
            return;
        }
        let horizontal =
            (self.horizontal() && !self.style.layout.list()) || self.style.layout == Layout::Grid;
        let d = px(self.dpi, 4).min((px(self.dpi, self.style.gap) / 2).max(1));
        for slot in &mut self.slots {
            let shift_by = if slot.index == to.at {
                d
            } else if slot.index + 1 == to.at {
                -d
            } else {
                continue;
            };
            let (dx, dy) = if horizontal {
                (shift_by, 0)
            } else {
                (0, shift_by)
            };
            let icon = shift(slot.icon, dx, dy);
            if self.content.intersection(icon) != Some(icon) {
                continue;
            }
            slot.icon = icon;
            if self.style.layout.list() {
                slot.label = slot.label.map(|r| shift(r, dx, dy));
            }
        }
    }

    fn insertion(&self, p: Point) -> (Insertion, Option<Rect>) {
        let mut to = Insertion {
            panel: self.id,
            tab: self.active,
            at: usize::MAX,
        };
        if let Some(t) = self.tabs.iter().find(|t| t.bounds.contains(p)) {
            to.tab = t.id;
            return (to, Some(t.bounds));
        }
        if self.collapsed && !self.paint.peek.is_empty() && h(self.content) >= px(self.dpi, 12) {
            // A closed page still appends. Highlight the page as a whole,
            // never imply an insertion between the non-actionable miniatures.
            return (to, None);
        }
        if self.sort.is_some() || self.grip.contains(p) || self.collapsed {
            return (to, Some(self.grip));
        }
        let horizontal =
            (self.horizontal() && !self.style.layout.list()) || self.style.layout == Layout::Grid;
        let Some(slot) = self
            .slots
            .iter()
            .filter(|s| s.interactive())
            .min_by_key(|s| {
                let c = center(s.bounds);
                if horizontal {
                    (c.y.abs_diff(p.y), c.x.abs_diff(p.x))
                } else {
                    (c.x.abs_diff(p.x), c.y.abs_diff(p.y))
                }
            })
        else {
            return (to, None);
        };
        let r = slot.bounds;
        let d = px(self.dpi, 2).max(1);
        let (after, mark) = if horizontal {
            let after = p.x >= center(r).x || p.y >= r.bottom;
            let x = if after { r.right } else { r.left };
            (after, rect(x - d / 2, r.top, d, h(r)))
        } else {
            let after = p.y >= center(r).y;
            let y = if after { r.bottom } else { r.top };
            (after, rect(r.left, y - d / 2, w(r), d))
        };
        to.at = slot.index + usize::from(after);
        (to, self.viewport().and_then(|r| r.intersection(mark)))
    }
}

impl Board {
    fn destination(&self, p: Point) -> Option<(&PanelFrame, Insertion, Option<Rect>)> {
        let f = self.frames.iter().rev().find(|f| f.hit(p).is_some())?;
        let (to, mark) = f.insertion(p);
        Some((f, to, mark))
    }

    pub fn drop_target(&self, p: Point) -> Option<Insertion> {
        self.destination(p).map(|(_, to, _)| to)
    }

    pub fn drop_feedback(&mut self, p: Option<Point>) {
        if !self.enabled || self.capturing() {
            return;
        }
        // Every DragOver pins a fresh insertion, even at the same point.
        self.edge_origin = None;
        if self.dropping == p.is_some() && self.pointer == p {
            return;
        }
        self.glide = None;
        self.dropping = p.is_some();
        self.pointer = p;
        self.refresh(false);
    }

    pub(in crate::model) fn drop_items(
        &mut self,
        items: &[LayoutItem],
        ids: &[usize],
        p: Point,
    ) -> AppResult<()> {
        if !self.enabled || ids.is_empty() {
            self.drop_feedback(None);
            return Ok(());
        }
        let to = self.drop_target(p);
        if to.is_some_and(|dest| self.visits.contains(&dest.tab)) {
            return Err("请先返回收纳页".into());
        }
        let mut workspace = self.workspace.clone();
        self.dropping = false;
        self.hint = None;
        if let Err(e) = workspace.move_items(
            items,
            ids,
            to.map(|d| d.tab),
            to.map_or(usize::MAX, |d| d.at),
        ) {
            self.refresh(false);
            return Err(e);
        }
        if let Some(to) = to {
            workspace.raise(to.panel)?;
            if let Some(panel) = workspace.panel_mut(to.panel) {
                panel.collapsed = false;
            }
        }
        self.pointer = Some(p);
        self.replace(workspace, items);
        if let Some(to) = to {
            self.reveal(to.panel, ids.first().copied());
        }
        Ok(())
    }

    pub(super) fn feedback(&mut self) {
        let hot = self.pointer.and_then(|p| self.hit(p));
        let drag = self.column_drag();
        for f in &mut self.frames {
            f.resizing_column = drag.filter(|(id, _)| *id == f.id).map(|(_, field)| field);
            f.hot = hot
                .filter(|hit| {
                    hit.panel == f.id
                        && !(matches!(hit.part, Part::Item(_))
                            && (f.paint.scrolling || self.dropping || self.press.is_some()))
                })
                .map(|hit| hit.part);
        }
        self.hint = self.pointer.and_then(|p| {
            if self.dropping {
                let (f, _, marker) = self.destination(p)?;
                return Some(Hint {
                    kind: HintKind::Insert,
                    bounds: f.bounds,
                    marker,
                    ghost: None,
                });
            }
            let press = self.press.as_ref().filter(|s| s.dragging)?;
            let ghost = press.ghost(p);
            match press.landing(p, self) {
                Landing::Join { target, marker, .. } => {
                    let f = self.frames.iter().find(|f| f.id == target)?;
                    let kind = if target == press.start.id {
                        HintKind::Reorder
                    } else {
                        HintKind::Merge
                    };
                    Some(Hint {
                        kind,
                        bounds: f.bounds,
                        marker: Some(marker),
                        ghost,
                    })
                }
                Landing::Detach { bounds, .. } => Some(Hint {
                    kind: HintKind::Detach,
                    bounds,
                    marker: None,
                    ghost,
                }),
                _ => None,
            }
        });
    }
}

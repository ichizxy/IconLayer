//! A tab remembers its first row and a subpixel remainder, not a page
//! number. Projection always crops whole source rectangles at the viewport.
use super::*;
use geometry::{h, px, w};

const UNIT: i64 = 120; // fixed-point units per pixel; one per wheel tick at unit gain
const QUIET: Duration = Duration::from_millis(130);

/// A partial detent belongs to one panel and one gesture. Never quantize
/// content scrolling, which supports subpixel movement.
#[derive(Clone, Copy, Default)]
pub struct WheelSteps {
    pending: Option<(PanelId, bool, i32)>,
}

impl WheelSteps {
    pub fn filter(&mut self, board: &Board, p: Point, zoom: bool, delta: i32) -> Option<i32> {
        let pending = self.pending.take();
        let frame = board.frames.iter().rev().find(|f| f.hit(p).is_some())?;
        if !zoom && !frame.page_strip(p) {
            return Some(delta);
        }
        let total = delta
            + pending
                .filter(|&(id, view, _)| id == frame.id && view == zoom)
                .map_or(0, |(_, _, rest)| rest);
        self.pending = Some((frame.id, zoom, total % 120));
        Some(total / 120 * 120)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Offset {
    pub index: usize,
    pub remainder: i64,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Track {
    pub step: i32,
    pub(super) columns: usize,
    pub position: i64,
    pub limit: i64,
    pub wheel_point: Option<Point>,
}

impl Track {
    pub fn offset(self, value: i64) -> Offset {
        let stride = i64::from(self.step.max(1)) * UNIT;
        Offset {
            index: (value / stride) as usize * self.columns,
            remainder: value % stride,
        }
    }

    /// (first item, physical displacement, visible item budget).
    pub fn window(&self, length: i32) -> (usize, i32, usize) {
        let position = (self.position + UNIT / 2) / UNIT;
        let row = position / i64::from(self.step);
        let delta = (position % i64::from(self.step)) as i32;
        let count = ((length + delta) as usize).div_ceil(self.step as usize);
        (row as usize * self.columns, delta, count * self.columns)
    }
}

impl PanelFrame {
    pub(super) fn track(&mut self, offset: Offset, columns: usize, step: i32, gap: i32) -> i32 {
        let step = step.max(1);
        let len = if self.horizontal() {
            w(self.content)
        } else {
            h(self.content)
        };
        let extent = self.total.div_ceil(columns) as i64 * i64::from(step) - i64::from(gap);
        let limit = (extent - i64::from(len)).max(0) * UNIT;
        let position = ((offset.index / columns) as i64 * i64::from(step) * UNIT
            + offset.remainder)
            .min(limit);
        self.track = Track {
            step,
            columns,
            position,
            limit,
            wheel_point: None,
        };
        if limit != 0 {
            let size = (i64::from(len).pow(2) / extent) as i32;
            let size = size.max(px(self.dpi, 12)).min(len);
            self.thumb(size, (i64::from(len - size) * position / limit) as i32);
        }
        (i64::from(len) - extent).max(0) as i32 / 2
    }
}

#[derive(Clone)]
pub(super) struct Glide {
    pub tab: TabId,
    pub point: Point,
    track: Track,
    goal: i64,
    elapsed: Duration,
    duration: Duration,
}

impl Glide {
    pub fn settled(&self) -> bool {
        self.elapsed >= self.duration
    }

    pub fn delay(&self) -> Duration {
        if self.settled() {
            QUIET.saturating_sub(self.elapsed)
        } else {
            Duration::ZERO
        }
    }
}

impl Board {
    /// Follow the same down-first order as projection. Scroll synchronously
    /// before changing keyboard focus so an invisible item is never selected.
    pub(in crate::model) fn column_neighbor(
        &mut self,
        current: usize,
        key: super::super::Key,
    ) -> Option<usize> {
        use super::super::Key;
        let (frame, slot, _) = self.live_slot(current)?;
        if frame.style.layout != Layout::Columns || frame.track.columns == 0 || self.capturing() {
            return None;
        }
        let tab = frame.active;
        let rows = frame.track.columns;
        let order = self.bindings.indices(tab);
        let index = order.iter().position(|&i| i == current)?;
        let last = order.len() - 1;
        let next = match key {
            Key::Home => 0,
            Key::End => last,
            Key::Up => index.checked_sub(1)?,
            Key::Down if index < last => index + 1,
            Key::Left => index.checked_sub(rows)?,
            Key::Right if index / rows < last / rows => (index + rows).min(last),
            _ => return None,
        };
        let id = order[next];
        if !frame
            .slots
            .iter()
            .any(|s| s.id == id && frame.content.intersection(s.bounds) == Some(s.bounds))
        {
            let stride = i64::from(frame.track.step) * UNIT;
            let left = (next / rows) as i64 * stride;
            let right = left + i64::from(w(slot.bounds).min(w(frame.content))) * UNIT;
            let scroll = frame
                .track
                .position
                .clamp(right - i64::from(w(frame.content)) * UNIT, left);
            self.offsets.insert(tab, frame.track.offset(scroll));
            self.glide = None;
            self.refresh(true);
        }
        self.visible(id).then_some(id)
    }

    pub fn wheel(&mut self, p: Point, steps: i32) -> bool {
        self.wheel_delta(p, steps.saturating_mul(120))
    }

    pub fn step_view(&mut self, p: Point, steps: i32) -> bool {
        let Some(hit) = self.hit(p) else { return false };
        if self.capturing() || steps == 0 {
            return false;
        }
        // During a transition the painted frame can lag behind the last
        // detent. Always advance from the committed style.
        let mut workspace = self.workspace.clone();
        let Some(panel) = workspace.panel_mut(hit.panel) else {
            return false;
        };
        let old = panel.style;
        panel.style.step_view(steps);
        if panel.style == old {
            return false;
        }
        self.edge_origin = None;
        self.pointer = Some(p);
        self.publish(workspace, None);
        if let Part::Item(id) = hit.part {
            self.reveal(hit.panel, Some(id));
        }
        true
    }

    /// Content uses raw signed Win32 deltas. Hosts accumulate complete
    /// detents for discrete tab and view changes only.
    pub fn wheel_delta(&mut self, p: Point, delta: i32) -> bool {
        let Some(hit) = self.hit(p) else { return false };
        if self.capturing() || delta == 0 {
            return true;
        }
        self.edge_origin = None;
        let f = self.frames.iter().find(|f| f.id == hit.panel).unwrap();
        if f.page_strip(p) {
            self.pointer = Some(p);
            self.cycle(hit.panel, -(delta / 120));
            return true;
        }
        if f.track.limit == 0 {
            return true;
        }
        self.pointer = Some(p);
        let track = f.track;
        let tab = f.active;
        let start = self
            .glide
            .as_ref()
            .filter(|s| s.tab == tab)
            .map_or(track.position, |s| s.goal);
        // Wheel travel is independent of icon size, label height and layout.
        let distance = px(f.dpi, f.style.wheel_distance).max(1);
        let goal = (start - i64::from(delta) * i64::from(distance)).clamp(0, track.limit);
        if start == goal && self.glide.as_ref().is_none_or(|g| g.tab == tab) {
            // Repeated detents against an end must not restart the spring
            // or keep suppressing hover after the last actual movement.
            return true;
        }
        let ms = if !self.animate || delta.unsigned_abs() < 120 || goal == track.position {
            0
        } else if f.style.scroll_ms >= 0 {
            f.style.scroll_ms
        } else {
            // Only the inherited impulse has the original short deadline.
            (f64::from(f.style.duration_ms) * f.design.panel_motion().scroll_duration)
                .round()
                .clamp(0., 140.) as i32
        };
        self.glide = Some(Glide {
            tab,
            point: p,
            track,
            goal,
            elapsed: Duration::ZERO,
            duration: Duration::from_millis(ms as u64),
        });
        if ms == 0 {
            self.offsets.insert(tab, track.offset(goal));
        }
        self.refresh(false);
        true
    }

    pub(super) fn finish_scroll(&mut self) {
        if let Some(g) = self.glide.take() {
            self.offsets.insert(g.tab, g.track.offset(g.goal));
        }
    }

    /// Gap under the last drop feedback before edge scrolling moved the
    /// content. Retain it at the limit, where no further tick is scheduled.
    pub fn edge_drop_origin(&self, p: Point) -> Option<Insertion> {
        self.edge_origin
            .filter(|_| self.dropping && self.pointer == Some(p))
    }

    pub(super) fn edge_scroll(&self) -> Option<(TabId, Track, i32)> {
        if !self.dropping {
            return None;
        }
        let point = self.pointer?;
        let id = self.hit(point)?.panel;
        let f = self.frames.iter().find(|f| f.id == id)?;
        let r = f.viewport()?;
        if f.style.edge_speed == 0 || f.track.limit == 0 || !r.contains(point) {
            return None;
        }
        let (before, after) = if f.horizontal() {
            (point.x - r.left, r.right - point.x - 1)
        } else {
            (point.y - r.top, r.bottom - point.y - 1)
        };
        let band = px(f.dpi, 20).min((before + after + 1) / 3).max(1);
        let direction = if before < band && f.track.position > 0 {
            -1
        } else if after < band && f.track.position < f.track.limit {
            1
        } else {
            return None;
        };
        Some((f.active, f.track, direction * f.style.edge_speed))
    }

    pub(super) fn scroll_tick(&mut self, dt: Duration) -> bool {
        if let Some((tab, track, speed)) = self.edge_scroll() {
            let delta = (f64::from(speed * track.step) * dt.as_secs_f64().min(0.1) * UNIT as f64)
                .round() as i64;
            let pos = (track.position + delta).clamp(0, track.limit);
            if self.edge_origin.is_none() && pos != track.position {
                self.edge_origin = self.pointer.and_then(|p| self.drop_target(p));
            }
            self.offsets.insert(tab, track.offset(pos));
            return true;
        }
        let Some(g) = self.glide.as_mut() else {
            return false;
        };
        let settled = g.settled();
        g.elapsed = g.elapsed.saturating_add(dt);
        if g.elapsed >= g.duration.max(QUIET) {
            self.finish_scroll();
            return true;
        }
        if settled {
            return false;
        }
        let t = (g.elapsed.as_secs_f64() / g.duration.as_secs_f64()).min(1.);
        let pos = g.goal + ((g.track.position - g.goal) as f64 * (1. - t).powi(3)).round() as i64;
        self.offsets.insert(g.tab, g.track.offset(pos));
        true
    }
}

impl PanelFrame {
    pub fn page_strip(&self, p: Point) -> bool {
        // Scrolling lowers a lifted icon. Keep routing the wheel to its
        // content until the burst ends or the pointer moves to the title.
        self.collapsed
            || self.grip.contains(p)
                && self.track.wheel_point != Some(p)
                && !self
                    .slots
                    .iter()
                    .any(|s| self.lifted(s) && s.icon.contains(p))
    }
}

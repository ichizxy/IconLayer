//! A tab remembers its first row and a subpixel remainder, not a page
//! number. Projection always crops whole source rectangles at the viewport.
use super::*;
use geometry::{h, px, w};

const UNIT: i64 = 120; // fixed-point units per pixel; one per wheel tick at unit gain
const QUIET: Duration = Duration::from_millis(130);

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Offset {
    pub index: usize,
    pub remainder: i64,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Track {
    pub step: i32,
    columns: usize,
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
    pub fn wheel(&mut self, p: Point, steps: i32) -> bool {
        self.wheel_delta(p, steps.saturating_mul(120))
    }

    /// Content uses raw signed Win32 deltas. Hosts accumulate complete
    /// detents only for a tab strip, where the action really is discrete.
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

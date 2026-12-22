//! Only the paint projection moves. Hit tests, archives and undo always see
//! a real layout, and repeated slider edits start at the last painted pose.
use crate::model::{Desktop, Frame, Point, Rect};
use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_millis(165);

pub(crate) struct Motion {
    from: Vec<Option<Point>>,
    since: Instant,
    remaining: f64,
}

impl Motion {
    pub(crate) fn between(previous: &[Frame], next: &Desktop, now: Instant) -> Option<Self> {
        let mut from = vec![None; next.layout_items().len()];
        for f in previous.iter().filter(|f| !f.ghost) {
            if let Some(origin) = from.get_mut(f.id) {
                *origin = Some(f.icon.middle());
            }
        }
        let moved = next.frames().iter().any(|frame| {
            next.board.owner(frame.id).is_none()
                && from[frame.id].is_some_and(|p| p != frame.icon.middle())
        });
        moved.then_some(Self {
            from,
            since: now,
            remaining: 1.0,
        })
    }

    /// The shared window pulse stops requesting frames at the deadline,
    /// even when a nested pump delayed the first tick past it.
    pub(crate) fn advance(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.since);
        let t = elapsed.as_secs_f64() / DURATION.as_secs_f64();
        self.remaining = (1.0 - t).max(0.0).powi(3);
        elapsed < DURATION
    }

    pub(crate) fn apply(&self, frames: &mut [Frame]) {
        for frame in frames {
            let Some(Some(origin)) = self.from.get(frame.id) else {
                continue;
            };
            let center = frame.icon.middle();
            let shift =
                |from, to| ((f64::from(from) - f64::from(to)) * self.remaining).round() as i32;
            let dx = shift(origin.x, center.x);
            let dy = shift(origin.y, center.y);
            let translate = |r: &mut Rect| {
                r.left += dx;
                r.right += dx;
                r.top += dy;
                r.bottom += dy;
            };
            translate(&mut frame.icon);
            translate(&mut frame.bounds);
            translate(&mut frame.label);
            if let Some(r) = &mut frame.checkbox {
                translate(r);
            }
        }
    }
}

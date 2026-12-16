//! One gesture per edit burst. Reproject from rest at the elapsed time of
//! that gesture, not time zero on every trackbar notification.
use super::*;
use crate::model::Desktop;

#[derive(Clone, Copy, PartialEq)]
enum Gesture {
    Hover,
    Scroll,
    Edge,
    Expand,
}

#[derive(Clone, Copy)]
pub(super) struct Playback {
    gesture: Gesture,
    started: Instant,
    updated: Instant,
    release: Option<Instant>,
}

impl Playback {
    pub fn held(self) -> bool {
        self.release.is_some()
    }

    pub fn done(self, now: Instant) -> bool {
        self.release.is_some_and(|end| now >= end)
    }
}

pub(super) fn play(
    desktop: &mut Desktop,
    old: Style,
    previous: Option<Playback>,
    now: Instant,
) -> Option<Playback> {
    let board = &mut desktop.board;
    let frame = &board.frames()[0];
    let s = frame.style;
    let view = frame.viewport()?;
    let mut at = view.middle();
    let mut hold = None;
    let gesture = if old.edge_speed != s.edge_speed && s.edge_speed > 0 {
        if s.layout == Layout::Dock && !s.edge.vertical() {
            at.x = view.right - 1;
        } else {
            at.y = view.bottom - 1;
        }
        board.drop_feedback(Some(at));
        hold = Some(0);
        Gesture::Edge
    } else if old.wheel_distance != s.wheel_distance || old.scroll_ms != s.scroll_ms {
        board.wheel_delta(at, -120);
        board.leave();
        Gesture::Scroll
    } else if old.zoom != s.zoom
        || old.lens_radius != s.lens_radius
        || old.lens_lift != s.lens_lift
        || old.hover_ms != s.hover_ms
        || old.hover_labels != s.hover_labels
    {
        let focus = frame
            .slots
            .iter()
            .map(|slot| slot.icon.middle())
            .filter(|&p| view.contains(p))
            .min_by_key(|p| p.x.abs_diff(at.x) + p.y.abs_diff(at.y))?;
        hold = Some(if s.hover_ms >= 0 {
            s.hover_ms
        } else {
            s.duration_ms
        });
        board.move_to(focus);
        Gesture::Hover
    } else if old.duration_ms != s.duration_ms && s.duration_ms > 0 {
        // Opening from a capsule uses the structural duration, independent
        // of both hover and scrolling overrides.
        let expanded = board.workspace().clone();
        let mut folded = expanded.clone();
        folded.panels[0].collapsed = true;
        board.set_motion(false);
        desktop.set_workspace(folded);
        desktop.board.set_motion(true);
        desktop.set_workspace(expanded);
        Gesture::Expand
    } else {
        return None;
    };
    let started = previous
        .filter(|p| {
            p.gesture == gesture
                && now.saturating_duration_since(p.updated) < Duration::from_millis(250)
        })
        .map_or(now, |p| p.started);
    let elapsed = now.saturating_duration_since(started);
    if gesture == Gesture::Edge {
        // Edge scrolling intentionally caps a single delayed tick at 100 ms.
        let mut remaining = elapsed.min(Duration::from_millis(450));
        while !remaining.is_zero() {
            let step = remaining.min(Duration::from_millis(100));
            desktop.board.tick(step);
            remaining -= step;
        }
    } else {
        desktop.board.tick(elapsed);
    }
    let release = hold
        .map(|ms| now.max(started + Duration::from_millis(ms as u64)) + Duration::from_millis(450));
    Some(Playback {
        gesture,
        started,
        updated: now,
        release,
    })
}

//! A capture is still a rigid, pixel-exact grip. Surface tension is a
//! paint-only relationship; momentum starts only after the command succeeds.
use super::*;
use geometry::{center, h, px, rect, shift, w};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) enum Release {
    Join(PanelId, Transfer),
    Split(TabId, Rect),
    Coast(PanelId, Point),
}

#[derive(Clone)]
pub(super) struct Velocity {
    time: Instant,
    speed: [f64; 2],
}

impl Velocity {
    const MIN_SAMPLE_SECONDS: f64 = 0.001;
    const FILTER_SECONDS: f64 = 0.026;
    const REST_SECONDS: f64 = 0.085;
    const COAST_SECONDS: f64 = 0.010;
    const MAX_COAST_DIP: i32 = 8;

    pub(super) fn new(time: Instant) -> Self {
        Self {
            time,
            speed: [0.; 2],
        }
    }

    pub(super) fn track(&mut self, from: Point, to: Point, now: Instant) {
        let dt = now
            .duration_since(self.time)
            .as_secs_f64()
            .max(Self::MIN_SAMPLE_SECONDS);
        self.time = now;
        // Low-pass in seconds, not mouse reports. A short burst of coalesced
        // events contributes its total travel, not an enormous last delta.
        let keep = (-dt / Self::FILTER_SECONDS).exp();
        for (v, delta) in self.speed.iter_mut().zip([to.x - from.x, to.y - from.y]) {
            *v = keep * *v + (1. - keep) * f64::from(delta) / dt;
        }
    }

    pub(super) fn release(&self, id: PanelId, dpi: u32, now: Instant) -> Option<Release> {
        let pause = now.duration_since(self.time).as_secs_f64();
        let decay = (1. - pause / Self::REST_SECONDS).clamp(0., 1.);
        let speed = self.speed[0].hypot(self.speed[1]);
        // Elastic travel in physical pixels. Cap the vector (not each axis)
        // so crossing a monitor can't throw the panel out of reach.
        let s = (decay * Self::COAST_SECONDS)
            .min(f64::from(px(dpi, Self::MAX_COAST_DIP)) / speed.max(1.));
        let p = Point {
            x: (self.speed[0] * s).round() as i32,
            y: (self.speed[1] * s).round() as i32,
        };
        (p != Point::default()).then_some(Release::Coast(id, p))
    }
}

impl PanelFrame {
    pub(super) fn translate(&mut self, dx: i32, dy: i32) {
        let by = |r| shift(r, dx, dy);
        self.bounds = by(self.bounds);
        self.grip = by(self.grip);
        self.content = by(self.content);
        self.title = self.title.map(by);
        self.fold = self.fold.map(by);
        self.more = self.more.map(by);
        self.scroll = self.scroll.map(by);
        self.indicator = self.indicator.map(by);
        self.paint.lens = self.paint.lens.map(|(r, strength)| (by(r), strength));
        self.paint.title = self.paint.title.map(by);
        self.paint.indicator = self.paint.indicator.map(by);
        for tab in self.tabs.iter_mut().chain(&mut self.paint.tabs) {
            tab.bounds = by(tab.bounds);
        }
        for slot in self
            .slots
            .iter_mut()
            .chain(&mut self.paint.slots)
            .chain(&mut self.paint.peek)
        {
            slot.icon = by(slot.icon);
            slot.bounds = by(slot.bounds);
            slot.label = slot.label.map(by);
        }
    }

    /// A detached page grows from the pill the hand just released. Reuse
    /// fold choreography for the title, content, clipping and hit thresholds.
    pub(super) fn bud(&self, pill: Rect) -> Self {
        let mut seed = self.clone();
        seed.bounds = pill;
        seed.radius = h(pill).min(w(pill)) / 2;
        seed.grip = pill;
        seed.title = Some(pill);
        seed.content = rect(pill.left, pill.bottom, w(pill), 0);
        seed.more = None;
        seed.fold = None;
        seed.scroll = None;
        seed.slots.clear();
        seed.paint.closed = 255;
        seed.paint.bud = true;
        seed.paint.empty = 0;
        seed
    }
}

/// Geometry, not an outgoing copy of a panel or a second list of file IDs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Transfer {
    pub bounds: Rect,
    pub title: Rect,
    pub radius: i32,
    pub alpha: u8,
    pub style: Style,
    pub pill: bool,
    tab: TabId,
}

impl Transfer {
    pub(super) fn new(f: &PanelFrame, ghost: Option<(TabId, Rect)>) -> Self {
        let (bounds, title, radius) = match ghost {
            Some((_, r)) => (r, r, h(r) / 2),
            None => (
                f.bounds,
                f.indicator.or(f.title).unwrap_or(f.grip),
                f.radius,
            ),
        };
        Self {
            bounds,
            title,
            radius,
            alpha: 255,
            style: f.style,
            pill: ghost.is_some(),
            tab: ghost.map_or(f.active, |g| g.0),
        }
    }

    pub(super) fn sample(mut self, target: &PanelFrame, phase: f64) -> Option<Self> {
        if target.active != self.tab {
            return None;
        }
        let goal = target.indicator.or(target.title).unwrap_or(target.grip);
        // A quick intake, then the perimeter is drawn into the rail. Use
        // actual time rather than the already-eased page-turn spring.
        let p = phase * (1. + phase * (1. - phase));
        let mix = |a: i32, b: i32| (f64::from(a) + f64::from(b - a) * p).round() as i32;
        let close = |a: Rect| Rect {
            left: mix(a.left, goal.left),
            top: mix(a.top, goal.top),
            right: mix(a.right, goal.right),
            bottom: mix(a.bottom, goal.bottom),
        };
        self.bounds = close(self.bounds);
        self.title = close(self.title);
        self.radius = mix(self.radius, h(goal) / 2);
        if !self.pill {
            let round = f64::from(h(self.bounds).min(w(self.bounds))) * 0.45;
            self.radius += (round * (4. * p * (1. - p))).round() as i32;
        }
        self.alpha = mix(self.alpha.into(), 0) as u8;
        (self.alpha != 0).then_some(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Contact {
    pub root: Point,
    pub tip: Point,
    pub reach: i32,
    pub dpi: u32,
    pub accent: u32,
    pub departing: bool,
}

impl Board {
    /// Find a short visual neck to a grip. The insertion marker and command
    /// still come exclusively from Press::landing, not a proximity threshold.
    pub fn contact(&self) -> Option<Contact> {
        let press = self.press.as_ref()?;
        let source = &press.start;
        if !self.animate
            || !press.dragging
            || source.locked
            || source.style.duration_ms == 0
            || source.style.transparency == 100
            || !matches!(press.part, Part::Tab(_) | Part::Grip | Part::Body)
        {
            return None;
        }
        let ghost = self.hint.and_then(|h| h.ghost);
        let mut tip = self.pointer?;
        if let Some((_, r)) = ghost {
            tip = center(r);
        }
        let reach = px(source.dpi, 74);
        let mut nearest = i64::from(reach).pow(2);
        let mut result = None;
        for f in self.frames.iter().rev() {
            let departing = f.id == source.id;
            if f.locked || f.style.duration_ms == 0 || f.style.transparency == 100 {
                continue;
            }
            let rail = if departing {
                let Some((id, _)) = ghost else { continue };
                let Some(tab) = f.tabs.iter().find(|t| t.id == id) else {
                    continue;
                };
                tab.bounds
            } else {
                f.grip
            };
            let inset = (w(rail) / 2).min(h(rail) / 2);
            let root = Point {
                x: tip.x.clamp(rail.left + inset, rail.right - inset),
                y: center(rail).y,
            };
            let d2 = i64::from(root.x - tip.x).pow(2) + i64::from(root.y - tip.y).pow(2);
            if d2 < nearest {
                nearest = d2;
                result = Some(Contact {
                    root,
                    tip,
                    reach,
                    dpi: source.dpi,
                    accent: source.style.accent,
                    departing,
                });
            }
        }
        result
    }
}

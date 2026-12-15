//! One physical layout per presentation. The compositor's backing store is
//! deliberately larger than the moving face; it isn't a second button.
use super::*;
use ui_core::{
    Point, Rect,
    scene::{Node, Projection},
};

pub(super) fn native(r: Rect) -> RECT {
    rect(r.left, r.top, r.right, r.bottom)
}

pub(super) fn center(r: RECT) -> (i32, i32) {
    ((r.left + r.right) / 2, (r.top + r.bottom) / 2)
}

pub(super) fn circle(x: i32, y: i32, r: i32) -> RECT {
    rect(x - r, y - r, x + r, y + r)
}

fn key(s: Metrics, anchor: RECT, press: f64) -> (RECT, i32) {
    let (x, y) = center(anchor);
    let radius = s.px(16) - (press * s.px(2) as f64).round() as i32;
    let corner = match s.design.family() {
        Family::Island => 16,
        Family::Deck => 5,
        Family::Index => 2,
    };
    (circle(x, y, radius), s.px(corner).min(radius))
}

fn bounds(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn node(id: i32, r: RECT, radius: i32, reveal: f64) -> Node {
    Node {
        id,
        radius,
        reveal,
        bounds: bounds(r),
    }
}

pub(super) fn lerp(a: i32, b: i32, t: f64) -> i32 {
    a + ((b - a) as f64 * t).round() as i32
}

pub(super) fn phase(t: f64, start: f64, end: f64) -> f64 {
    let t = ((t - start) / (end - start)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub(super) fn caption_room(value: f64, design: Design) -> f64 {
    let stop = detent(design);
    phase(value, stop * 0.78, stop)
}

#[derive(Clone, Copy, Default)]
pub(super) struct Frame {
    pub face: Node,
    pub trigger: Node,
    pub swatches: [Node; RECIPES.len()],
    pub track: Node,
    pub rail: Option<Rail>,
    pub glyph: RECT,
    pub rise: f64,
    pub legend: f64,
    pub material: f64,
    pub tools: bool,
    threshold: f64,
}

impl Frame {
    /// Move a *presented* frame into the backing store's new coordinates.
    /// Children stay local to the face; only the sampled rail and glyph also
    /// carry host-relative pixels. Never sample the pending spring here.
    pub fn translated(mut self, dx: i32, dy: i32) -> Self {
        let shift = |r: RECT| rect(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
        self.face.bounds = bounds(shift(native(self.face.bounds)));
        self.glyph = shift(self.glyph);
        if let Some(rail) = &mut self.rail {
            rail.area = shift(rail.area);
        }
        self
    }

    pub fn layout(s: Metrics, g: Geometry, p: &Quick) -> Self {
        let m = p.motion.get();
        let px = |n| s.px(n);
        let family = s.design.family();
        let t = m.unfold.value().clamp(0., 1.);
        let stop = detent(s.design);
        let stretch = phase(t, 0., stop);
        let rise = if p.lifted() { phase(t, stop, 1.) } else { 0. };
        let material = phase(rise, 0.02, 0.64);
        let press = if p.pressed.get() == TRIGGER {
            m.press.value()
        } else {
            0.
        };
        let (glyph, radius) = key(s, g.button, press);
        let (open_radius, threshold) = match family {
            Family::Island => (22, 0.88),
            Family::Deck => (8, 0.85),
            Family::Index => (2, 0.65),
        };
        let mut pill = bounds(glyph);
        pill.left -= g.reach;
        let face = node(QUICK, glyph, radius, 1.)
            .towards(pill, radius, stretch)
            .towards(bounds(g.body), px(open_radius), rise);
        let r = native(face.bounds);
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        // The whole pill remains a button until the coloured actuator
        // separates from the growing sheet, then docks at its lower right.
        let split = phase(rise, 0.02, 0.38);
        let trigger = node(TRIGGER, rect(0, 0, w, h), face.radius, 1.).towards(
            Rect {
                left: glyph.left - r.left,
                top: glyph.top - r.top,
                right: glyph.right - r.left,
                bottom: glyph.bottom - r.top,
            },
            radius,
            split,
        );
        let edge = |i| px(4) + (w - px(8)) * i / 4;
        let swatches = std::array::from_fn(|i| {
            let start = match family {
                Family::Island if matches!(i, 0 | 3) => 0.72,
                Family::Island => 0.84,
                Family::Deck => 0.77 + 0.025 * i as f64,
                Family::Index => 0.91 - 0.09 * i as f64,
            };
            let t = phase(rise, start, 1.);
            let slot = g.swatches[i];
            let mut area = rect(
                edge(i as i32),
                slot.top - r.top,
                edge(i as i32 + 1),
                slot.bottom - r.top,
            );
            let radius = match family {
                Family::Island => {
                    let travel = lerp(px(32), 0, t).max(px(4) - area.top);
                    area.top += travel;
                    area.bottom += travel;
                    0
                }
                Family::Deck | Family::Index => {
                    let (pad, top, radius) = if family == Family::Deck {
                        (2, 2, 4)
                    } else {
                        (1, 3, 2)
                    };
                    area = theme::inset(area, px(pad));
                    area.top = lerp(area.bottom, area.top, t).max(px(top));
                    px(radius)
                }
            };
            node(SWATCH + i as i32, area, radius, t)
        });
        let track = g.rail.map_or_else(Node::default, |area| {
            let t = phase(rise, 0.965, 1.);
            // Match native trackbar metrics: translate, never stretch its thumb.
            let left = area.left - g.body.left + (w - (g.body.right - g.body.left)) / 2;
            let top = area.top - r.top + lerp(px(6), 0, t);
            node(
                RAIL,
                rect(
                    left,
                    top,
                    left + area.right - area.left,
                    top + area.bottom - area.top,
                ),
                0,
                t,
            )
        });
        Self {
            face,
            trigger,
            swatches,
            track,
            rail: None,
            glyph,
            rise,
            material,
            threshold,
            legend: m.legend.value() * caption_room(t, s.design) * (1. - phase(rise, 0., 0.16)),
            tools: p.open(),
        }
    }

    // A partly painted key isn't a radio button until its legend is readable.
    // Closing removes semantics before withdrawing the visible ink.
    pub fn target(&self, id: i32) -> Option<Node> {
        match id {
            TRIGGER => Some(self.trigger),
            _ if !self.tools => None,
            RAIL if self.track.reveal > 0.45 && self.rail.is_some() => Some(self.track),
            SWATCH..=LAST => {
                let node = self.swatches[(id - SWATCH) as usize];
                (node.reveal >= self.threshold).then_some(node)
            }
            _ => None,
        }
    }

    pub fn bounds(&self, id: i32) -> Option<RECT> {
        self.face
            .project()
            .child(self.target(id)?)
            .visible_bounds()
            .map(native)
    }

    pub fn hit(&self, at: POINT) -> i32 {
        let parent = self.face.project();
        (TRIGGER..=LAST)
            .filter_map(|id| self.target(id))
            .find(|node| contains(&parent.child(*node), at))
            .map_or(0, |node| node.id)
    }

    pub fn swatch(&self, at: POINT) -> Option<i32> {
        let id = self.hit(at);
        (SWATCH..=LAST).contains(&id).then_some(id)
    }
}

pub(super) fn contains(layer: &Projection, at: POINT) -> bool {
    layer.contains(Point { x: at.x, y: at.y })
}

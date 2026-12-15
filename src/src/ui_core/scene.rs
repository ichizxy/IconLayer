//! A frame is laid out in physical pixels. Keep IDs across frames, not old
//! positions. The host owns the clock, z-order and choice of input targets.
use crate::{Point, Rect};

/// Local geometry. Reveal is a content fraction, not a hit-test threshold:
/// for example a label may need to be legible before its button is enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Node {
    pub id: i32,
    pub bounds: Rect,
    pub radius: i32,
    pub reveal: f64,
}

/// A borrowed clip chain. Descending adds the parent's translation and
/// visibility; neither clipping nor reparenting changes a child's local size.
pub struct Projection<'a> {
    pub node: Node,
    parent: Option<&'a Projection<'a>>,
}

impl Node {
    /// Sample one leg of a shape change. Identity and content stay attached
    /// to the same node even when a spring reverses between the endpoints.
    pub fn towards(self, bounds: Rect, radius: i32, fraction: f64) -> Self {
        let t = fraction.clamp(0., 1.);
        Self {
            bounds: self.bounds.interpolate(bounds, t),
            radius: (self.radius as f64 * (1. - t) + radius as f64 * t).round() as i32,
            ..self
        }
    }

    pub fn project(self) -> Projection<'static> {
        Projection {
            node: self,
            parent: None,
        }
    }
}

impl Projection<'_> {
    pub fn child(&self, mut local: Node) -> Projection<'_> {
        let p = self.node.bounds;
        local.bounds.left += p.left;
        local.bounds.right += p.left;
        local.bounds.top += p.top;
        local.bounds.bottom += p.top;
        local.reveal *= self.node.reveal;
        Projection {
            node: local,
            parent: Some(self),
        }
    }

    /// Half-open row of visible pixel centres. Use the same spans for
    /// compositing and hit testing, including at rounded ancestor corners.
    pub fn span(&self, y: i32) -> Option<(i32, i32)> {
        let Node {
            bounds: r,
            radius,
            reveal,
            ..
        } = self.node;
        if reveal <= 0. || y < r.top || y >= r.bottom || r.left >= r.right {
            return None;
        }
        let radius = radius.clamp(0, (r.right - r.left).min(r.bottom - r.top) / 2);
        let (mut left, mut right) = r.span(radius, y);
        if let Some(parent) = self.parent {
            let (a, b) = parent.span(y)?;
            left = left.max(a);
            right = right.min(b);
        }
        (left < right).then_some((left, right))
    }

    pub fn contains(&self, at: Point) -> bool {
        self.span(at.y).is_some_and(|(l, r)| (l..r).contains(&at.x))
    }

    /// Tight bounding box of actually visible rows for native accessibility.
    pub fn visible_bounds(&self) -> Option<Rect> {
        let r = self.node.bounds;
        let mut out = Rect {
            left: r.right,
            top: r.bottom,
            right: r.left,
            bottom: r.top,
        };
        for y in r.top..r.bottom {
            if let Some((l, r)) = self.span(y) {
                out.left = out.left.min(l);
                out.right = out.right.max(r);
                out.top = out.top.min(y);
                out.bottom = y + 1;
            }
        }
        (out.left < out.right).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendants_follow_motion_and_intersect_every_clip() {
        let node = |id, x, y, width, radius, reveal| Node {
            id,
            radius,
            reveal,
            bounds: Rect {
                left: x,
                top: y,
                right: x + width,
                bottom: y + width,
            },
        };
        for x in [-12, 23, 0] {
            let panel = node(7, x, 2, 20, 10, 1.).project();
            let viewport = panel.child(node(8, 0, -1, 8, 0, 0.5));
            let label = viewport.child(node(9, -3, -1, 10, 0, 0.6));
            assert_eq!((label.node.id, label.node.reveal), (9, 0.3));
            assert!(!label.contains(Point { x, y: 2 }));
            assert!(label.contains(Point { x: x + 6, y: 3 }));
            assert_eq!(
                label.visible_bounds(),
                Some(Rect {
                    left: x + 1,
                    top: 3,
                    right: x + 7,
                    bottom: 9,
                })
            );
            assert!(
                viewport
                    .child(node(10, 0, 1, 2, 0, 1.))
                    .visible_bounds()
                    .is_none()
            );
            assert!(
                viewport
                    .child(node(11, 3, 3, 4, 0, 0.))
                    .visible_bounds()
                    .is_none()
            );
        }
    }
}

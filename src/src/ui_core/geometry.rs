//! Physical pixels. Right and bottom edges are exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn contains(self, p: Point) -> bool {
        (self.left..self.right).contains(&p.x) && (self.top..self.bottom).contains(&p.y)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.left.max(other.left) < self.right.min(other.right)
            && self.top.max(other.top) < self.bottom.min(other.bottom)
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        self.overlaps(other).then_some(Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        })
    }

    pub fn enclosing(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn between(a: Point, b: Point) -> Self {
        Self {
            left: a.x.min(b.x),
            top: a.y.min(b.y),
            right: a.x.max(b.x),
            bottom: a.y.max(b.y),
        }
    }

    pub fn middle(self) -> Point {
        Point {
            x: self.left + (self.right - self.left) / 2,
            y: self.top + (self.bottom - self.top) / 2,
        }
    }

    /// Horizontal span of pixel centres inside this rounded rectangle.
    pub fn span(self, radius: i32, y: i32) -> (i32, i32) {
        let r = self;
        if !(r.top..r.bottom).contains(&y) {
            return (0, 0);
        }
        let inset = corner_inset(radius, (y - r.top).min(r.bottom - 1 - y));
        (r.left + inset, r.right - inset)
    }

    pub fn interpolate(self, to: Self, t: f64) -> Self {
        let mix =
            |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
        Self {
            left: mix(self.left, to.left),
            top: mix(self.top, to.top),
            right: mix(self.right, to.right),
            bottom: mix(self.bottom, to.bottom),
        }
    }
}

pub fn corner_inset(radius: i32, distance: i32) -> i32 {
    let d = radius - distance;
    if d <= 0 {
        0
    } else {
        let chord = (f64::from(radius).powi(2) - (f64::from(d) - 0.5).powi(2)).sqrt();
        radius - chord.round() as i32
    }
}

/// Physical face shared by the compositor, pointer routing and focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contour {
    pub bounds: Rect,
    pub radius: i32,
}

impl Contour {
    pub fn span(self, y: i32) -> Option<(i32, i32)> {
        let r = self.bounds;
        if r.left >= r.right || !(r.top..r.bottom).contains(&y) {
            return None;
        }
        let radius = self
            .radius
            .clamp(0, (r.right - r.left).min(r.bottom - r.top) / 2);
        let (l, r) = r.span(radius, y);
        (l < r).then_some((l, r))
    }

    pub fn contains(self, p: Point) -> bool {
        self.span(p.y).is_some_and(|(l, r)| (l..r).contains(&p.x))
    }

    /// Tight envelope of a rectangular child. Rounded spans grow towards
    /// the centre; a fully contained child needs just its two outer rows.
    pub fn clip(self, child: Rect) -> Option<Rect> {
        let r = self.bounds.intersection(child)?;
        let fits = |y| {
            self.span(y)
                .is_some_and(|(l, h)| l <= r.left && h >= r.right)
        };
        if fits(r.top) && fits(r.bottom - 1) {
            return Some(r);
        }
        let row = |y| {
            let (l, h) = self.span(y)?;
            let (left, right) = (l.max(r.left), h.min(r.right));
            (left < right).then_some((left, right))
        };
        let middle = self.bounds.middle().y.clamp(r.top, r.bottom - 1);
        let (left, right) = row(middle)?;
        let top = (r.top..=middle).find(|&y| row(y).is_some())?;
        let bottom = (middle..r.bottom).rfind(|&y| row(y).is_some())? + 1;
        Some(Rect {
            left,
            top,
            right,
            bottom,
        })
    }
}

#[test]
fn clipped_envelope_matches_pixels_including_tiny_animated_faces() {
    let bounds = Rect {
        left: -9,
        top: -7,
        right: 4,
        bottom: 5,
    };
    for radius in [0, 2, 6, 64] {
        let face = Contour { bounds, radius };
        for x in -12..6 {
            for y in -10..7 {
                let child = Rect {
                    left: x,
                    top: y,
                    right: x + 4,
                    bottom: y + 6,
                };
                let mut pixels: Option<Rect> = None;
                for y in child.top..child.bottom {
                    for x in child.left..child.right {
                        if face.contains(Point { x, y }) {
                            let dot = Rect {
                                left: x,
                                top: y,
                                right: x + 1,
                                bottom: y + 1,
                            };
                            pixels = Some(pixels.map_or(dot, |r| r.enclosing(dot)));
                        }
                    }
                }
                assert_eq!(face.clip(child), pixels);
            }
        }
    }
}

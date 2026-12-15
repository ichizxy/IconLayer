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

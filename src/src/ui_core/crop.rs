//! Square crop geometry. The source selection stays in integer image pixels;
//! only the displayed frames and pointer positions use physical view pixels.
use crate::{Point, Rect};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Square {
    pub left: i32,
    pub top: i32,
    pub side: i32,
}

impl Square {
    fn centered(width: i32, height: i32, side: i32) -> Self {
        Self {
            left: (width - side) / 2,
            top: (height - side) / 2,
            side,
        }
    }

    /// Center after scaling the host, not each edge independently. Both the
    /// painted guide and the pointer scale use this exact physical square.
    pub fn stage(width: i32, height: i32) -> Self {
        let side = (i64::from(width.min(height)) * 4 / 5) as i32;
        Self::centered(width, height, side)
    }

    pub fn preview(width: i32, height: i32, preferred: i32) -> Self {
        let limit = (i64::from(width.min(height)) * 3 / 4) as i32;
        Self::centered(width, height, preferred.min(limit))
    }

    pub fn bounds(self) -> Rect {
        Rect {
            left: self.left,
            top: self.top,
            right: self.left + self.side,
            bottom: self.top + self.side,
        }
    }
}

/// A selection bound to one source. No pixel buffer is needed to edit it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crop {
    width: i32,
    height: i32,
    square: Square,
}

/// Direction of image motion under the fixed frame.
#[derive(Clone, Copy, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Crop {
    pub const SLIDER_MAX: i32 = 1000;
    pub const SLIDER_PAGE: i32 = 30;
    const STEPS_PER_OCTAVE: f64 = 6.;
    const COARSE_NUDGE: i32 = 10;

    pub fn centered(width: i32, height: i32) -> Option<Self> {
        let side = width.min(height);
        (side > 0).then(|| Self {
            width,
            height,
            square: Square::centered(width, height, side),
        })
    }

    pub fn square(self) -> Square {
        self.square
    }

    fn full(self) -> i32 {
        self.width.min(self.height)
    }

    pub fn reset(self) -> Self {
        Self {
            square: Square::centered(self.width, self.height, self.full()),
            ..self
        }
    }

    fn shifted(mut self, dx: i32, dy: i32) -> Self {
        let s = &mut self.square;
        s.left = s.left.saturating_add(dx).clamp(0, self.width - s.side);
        s.top = s.top.saturating_add(dy).clamp(0, self.height - s.side);
        self
    }

    pub fn nudge(self, direction: Direction, coarse: bool) -> Self {
        let step = if coarse { Self::COARSE_NUDGE } else { 1 };
        match direction {
            Direction::Left => self.shifted(step, 0),
            Direction::Right => self.shifted(-step, 0),
            Direction::Up => self.shifted(0, step),
            Direction::Down => self.shifted(0, -step),
        }
    }

    fn resized(mut self, side: i32) -> Self {
        let side = side.clamp(1, self.full());
        // Keep the same integer center across odd/even size changes.
        let inset = self.square.side / 2 - side / 2;
        self.square.side = side;
        self.shifted(inset, inset)
    }

    /// Keyboard and wheel steps always advance at least one source pixel
    /// until an endpoint, even when proportional scaling would round away.
    pub fn zoom(self, steps: i32) -> Self {
        let side = self.square.side;
        let factor = 2f64.powf(-f64::from(steps) / Self::STEPS_PER_OCTAVE);
        let scaled = (f64::from(side) * factor).round() as i32;
        self.resized(match steps.cmp(&0) {
            std::cmp::Ordering::Greater => scaled.min(side - 1),
            std::cmp::Ordering::Less => scaled.max(side.saturating_add(1)),
            std::cmp::Ordering::Equal => side,
        })
    }

    fn scale(self) -> f64 {
        f64::from(self.full()) / f64::from(self.square.side)
    }

    pub fn percent(self) -> i32 {
        (self.scale() * 100.).round() as i32
    }

    /// Logarithmic stops keep high zooms reachable even on a 16K source.
    /// Many ticks can select the same pixel; don't feed this value back to
    /// the thumb during a slider gesture.
    pub fn slider(self) -> i32 {
        if self.full() == 1 {
            return 0;
        }
        (f64::from(Self::SLIDER_MAX) * self.scale().log(f64::from(self.full()))).round() as i32
    }

    pub fn at_slider(self, tick: i32) -> Self {
        let t = f64::from(tick.clamp(0, Self::SLIDER_MAX)) / f64::from(Self::SLIDER_MAX);
        self.resized(f64::from(self.full()).powf(1. - t).round() as i32)
    }

    pub fn drag(self, origin: Point, frame: Square) -> Drag {
        Drag {
            origin,
            crop: self,
            frame_side: frame.side,
        }
    }
}

/// Reproject from the press on every move and release, never from a rounded
/// intermediate selection. The host ends capture before changing DPI.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    origin: Point,
    crop: Crop,
    frame_side: i32,
}

impl Drag {
    pub fn to(self, point: Point) -> Crop {
        if self.frame_side <= 0 {
            return self.crop;
        }
        let delta = |from: i32, to: i32| {
            let distance = f64::from(from) - f64::from(to);
            (distance * f64::from(self.crop.square.side) / f64::from(self.frame_side)).round()
                as i32
        };
        self.crop
            .shifted(delta(self.origin.x, point.x), delta(self.origin.y, point.y))
    }
}

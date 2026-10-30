use super::layout::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridStep {
    #[default]
    Off,
    Eight,
    Sixteen,
    ThirtyTwo,
}
impl GridStep {
    pub const ALL: [Self; 4] = [Self::Off, Self::Eight, Self::Sixteen, Self::ThirtyTwo];
    pub fn logical_pixels(self) -> i32 {
        match self {
            Self::Off => 0,
            Self::Eight => 8,
            Self::Sixteen => 16,
            Self::ThirtyTwo => 32,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "自由位置（关闭网格）",
            Self::Eight => "8 像素网格",
            Self::Sixteen => "16 像素网格",
            Self::ThirtyTwo => "32 像素网格",
        }
    }
}

/// Opt-in per box. Existing layouts keep their original behavior until enabled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapOptions {
    pub edges: bool,
    pub grid: GridStep,
}
#[derive(Clone, Copy)]
pub enum SnapMode {
    Move,
    Resize {
        left: bool,
        right: bool,
        top: bool,
        bottom: bool,
    },
}
pub struct SnapEnvironment<'a> {
    pub work: Rect,
    pub dpi: u32,
    pub neighbors: &'a [Rect],
    pub minimum: (i32, i32),
    pub maximum: (i32, i32),
}

struct Axis {
    start: Vec<i64>,
    end: Vec<i64>,
    origin: i64,
    step: i64,
    threshold: i64,
}
impl Axis {
    fn grid(&self, coordinate: i64) -> i64 {
        if self.step == 0 {
            return coordinate;
        }
        let relative = coordinate - self.origin;
        self.origin + (relative + self.step / 2).div_euclid(self.step) * self.step
    }
    fn closest(&self, position: i64, candidates: &[i64]) -> Option<i64> {
        candidates
            .iter()
            .copied()
            .min_by_key(|v| (v - position).abs())
            .filter(|v| (v - position).abs() <= self.threshold)
    }
    fn place(
        &self,
        start: i64,
        length: i64,
        resize: Option<(bool, bool)>,
        limits: (i32, i32),
    ) -> (i64, i64) {
        let end = start + length;
        let min = i64::from(limits.0.max(1));
        let max = i64::from(limits.1.max(limits.0).max(1));
        match resize {
            None => {
                let delta = [
                    self.closest(start, &self.start).map(|v| v - start),
                    self.closest(end, &self.end).map(|v| v - end),
                ]
                .into_iter()
                .flatten()
                .min_by_key(|v| v.abs());
                (
                    delta.map_or_else(|| self.grid(start), |d| start + d),
                    length,
                )
            }
            Some((true, false)) => {
                let start = self
                    .closest(start, &self.start)
                    .unwrap_or_else(|| self.grid(start))
                    .clamp(end - max, end - min);
                (start, end - start)
            }
            Some((false, true)) => {
                let end = self
                    .closest(end, &self.end)
                    .unwrap_or_else(|| self.grid(end))
                    .clamp(start + min, start + max);
                (start, end - start)
            }
            _ => (start, length),
        }
    }
}
impl SnapOptions {
    /// Called once on release. Pointer motion remains continuous and untouched.
    pub fn apply(self, rect: Rect, mode: SnapMode, env: SnapEnvironment<'_>) -> Rect {
        if !self.edges && self.grid == GridStep::Off {
            return rect;
        }
        let dpi = i64::from(if env.dpi == 0 {
            96
        } else {
            env.dpi.clamp(48, 768)
        });
        let threshold = (12 * dpi + 48) / 96;
        let axis = |origin: i32, length: i32| Axis {
            start: if self.edges {
                vec![i64::from(origin)]
            } else {
                Vec::new()
            },
            end: if self.edges {
                vec![i64::from(origin) + i64::from(length)]
            } else {
                Vec::new()
            },
            origin: i64::from(origin),
            step: (i64::from(self.grid.logical_pixels()) * dpi + 48) / 96,
            threshold,
        };
        let mut x = axis(env.work.x, env.work.width);
        let mut y = axis(env.work.y, env.work.height);
        if self.edges {
            let overlaps = |start: i32, length: i32, other: i32, other_length: i32| {
                i64::from(start) <= i64::from(other) + i64::from(other_length) + threshold
                    && i64::from(other) <= i64::from(start) + i64::from(length) + threshold
            };
            for other in env.neighbors.iter().filter(|r| r.width > 0 && r.height > 0) {
                if overlaps(rect.y, rect.height, other.y, other.height) {
                    for side in [
                        i64::from(other.x),
                        i64::from(other.x) + i64::from(other.width),
                    ] {
                        x.start.push(side);
                        x.end.push(side);
                    }
                }
                if overlaps(rect.x, rect.width, other.x, other.width) {
                    for side in [
                        i64::from(other.y),
                        i64::from(other.y) + i64::from(other.height),
                    ] {
                        y.start.push(side);
                        y.end.push(side);
                    }
                }
            }
        }
        let (rx, ry) = match mode {
            SnapMode::Move => (None, None),
            SnapMode::Resize {
                left,
                right,
                top,
                bottom,
            } => (Some((left, right)), Some((top, bottom))),
        };
        let (left, width) = x.place(
            i64::from(rect.x),
            i64::from(rect.width),
            rx,
            (env.minimum.0, env.maximum.0),
        );
        let (top, height) = y.place(
            i64::from(rect.y),
            i64::from(rect.height),
            ry,
            (env.minimum.1, env.maximum.1),
        );
        let integer = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Rect {
            x: integer(left),
            y: integer(top),
            width: integer(width),
            height: integer(height),
        }
    }
}

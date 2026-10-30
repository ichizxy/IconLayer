//! Double-click recognition on an explicitly approved surface. No platform
//! queries, input suppression or persistent pointer history lives here.
mod context;
pub use context::{ContextClick, ContextResult};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface {
    pub id: u64,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub millis: u32,
    pub double_width: i32,
    pub double_height: i32,
    pub drag_width: i32,
    pub drag_height: i32,
}
#[derive(Clone, Copy, Debug)]
pub enum Event {
    Down,
    Up,
    Move,
    Cancel,
}
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub point: Point,
    pub time: u32,
    pub surface: Option<Surface>,
}
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    pub points: [Point; 4],
    pub surface: Surface,
    pub completed_at: u32,
}
#[derive(Clone, Copy)]
struct Press {
    down: Sample,
    dragged: bool,
}
#[derive(Clone, Copy)]
struct Click {
    down: Sample,
    up: Sample,
}
#[derive(Default)]
pub struct DoubleClick {
    press: Option<Press>,
    first: Option<Click>,
}
fn near(a: Point, b: Point, x: i32, y: i32) -> bool {
    (i64::from(a.x) - i64::from(b.x)).abs() <= i64::from(x.max(0)) / 2
        && (i64::from(a.y) - i64::from(b.y)).abs() <= i64::from(y.max(0)) / 2
}
impl DoubleClick {
    pub fn tracking(&self) -> bool {
        self.press.is_some()
    }
    pub fn reset(&mut self) {
        self.press = None;
        self.first = None;
    }
    pub fn accept(&mut self, event: Event, sample: Sample, limits: Limits) -> Option<Pair> {
        if matches!(event, Event::Cancel) || sample.surface.is_none() {
            self.reset();
            return None;
        }
        match event {
            Event::Move => {
                if let Some(press) = &mut self.press {
                    if !near(
                        press.down.point,
                        sample.point,
                        limits.drag_width,
                        limits.drag_height,
                    ) {
                        press.dragged = true;
                        self.first = None;
                    }
                }
            }
            Event::Down => {
                if self.press.is_some() {
                    self.reset();
                }
                self.press = Some(Press {
                    down: sample,
                    dragged: false,
                });
            }
            Event::Up => {
                let press = self.press.take()?;
                let limit = limits.millis.clamp(1, 10000);
                if press.dragged
                    || press.down.surface != sample.surface
                    || sample.time.wrapping_sub(press.down.time) > limit
                    || !near(
                        press.down.point,
                        sample.point,
                        limits.drag_width,
                        limits.drag_height,
                    )
                {
                    self.first = None;
                    return None;
                }
                let current = Click {
                    down: press.down,
                    up: sample,
                };
                if let Some(first) = self.first.take() {
                    if first.down.surface == sample.surface
                        && sample.time.wrapping_sub(first.down.time) <= limit
                        && near(
                            first.down.point,
                            press.down.point,
                            limits.double_width,
                            limits.double_height,
                        )
                    {
                        return Some(Pair {
                            points: [
                                first.down.point,
                                first.up.point,
                                current.down.point,
                                current.up.point,
                            ],
                            surface: sample.surface.unwrap(),
                            completed_at: sample.time,
                        });
                    }
                }
                self.first = Some(current);
            }
            Event::Cancel => {}
        }
        None
    }
}

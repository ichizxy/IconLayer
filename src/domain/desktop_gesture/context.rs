//! Capture only an approved context-button pair; balance its release even if
//! the pointer leaves or the mode changes before release.
use super::*;
#[derive(Default)]
pub struct ContextClick {
    press: Option<Press>,
}
pub struct ContextResult {
    pub consume: bool,
    pub pair: Option<Pair>,
}
impl ContextClick {
    pub fn tracking(&self) -> bool {
        self.press.is_some()
    }
    pub fn cancel(&mut self) {
        if let Some(press) = &mut self.press {
            press.dragged = true;
        }
    }
    pub fn reset(&mut self) {
        self.press = None;
    }
    pub fn accept(&mut self, event: Event, sample: Sample, limits: Limits) -> ContextResult {
        let mut result = ContextResult {
            consume: false,
            pair: None,
        };
        match event {
            Event::Down => {
                self.press = sample.surface.map(|_| Press {
                    down: sample,
                    dragged: false,
                });
                result.consume = self.tracking();
            }
            Event::Up => {
                if let Some(press) = self.press.take() {
                    result.consume = true;
                    match sample.surface {
                        Some(surface)
                            if !press.dragged
                                && press.down.surface == sample.surface
                                && near(
                                    press.down.point,
                                    sample.point,
                                    limits.drag_width,
                                    limits.drag_height,
                                ) =>
                        {
                            result.pair = Some(Pair {
                                points: [
                                    press.down.point,
                                    sample.point,
                                    press.down.point,
                                    sample.point,
                                ],
                                surface,
                                completed_at: sample.time,
                            });
                        }
                        _ => {}
                    }
                }
            }
            Event::Move => {
                if let Some(press) = &mut self.press {
                    if !near(
                        press.down.point,
                        sample.point,
                        limits.drag_width,
                        limits.drag_height,
                    ) {
                        press.dragged = true;
                    }
                }
            }
            Event::Cancel => self.cancel(),
        }
        result
    }
}

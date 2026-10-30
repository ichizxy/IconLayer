//! Finite hover interpolation; the platform supplies time only while active.
use crate::application::box_session::DockHover;
use std::time::Duration;
#[derive(Default)]
pub struct DockMotion {
    animation: Option<Animation>,
}
struct Animation {
    from: DockHover,
    to: DockHover,
    elapsed: f64,
    duration: f64,
}
impl DockMotion {
    pub fn active(&self) -> bool {
        self.animation.is_some()
    }
    pub fn cancel(&mut self) {
        self.animation = None;
    }
    pub fn target(
        &mut self,
        current: DockHover,
        focus: Option<f64>,
        millis: u16,
    ) -> Option<DockHover> {
        let current = DockHover {
            focus: if current.focus.is_finite() {
                current.focus
            } else {
                0.0
            },
            strength: if current.strength.is_finite() {
                current.strength.clamp(0.0, 1.0)
            } else {
                0.0
            },
        };
        let to = DockHover {
            focus: focus.filter(|f| f.is_finite()).unwrap_or(current.focus),
            strength: if focus.is_some_and(|f| f.is_finite()) {
                1.0
            } else {
                0.0
            },
        };
        if self.animation.as_ref().is_some_and(|a| a.to == to) {
            return None;
        }
        if current == to {
            self.cancel();
            return None;
        }
        if millis == 0 {
            self.cancel();
            return Some(to);
        }
        let from = if current.strength <= 0.0 {
            DockHover {
                focus: to.focus,
                ..current
            }
        } else {
            current
        };
        self.animation = Some(Animation {
            from,
            to,
            elapsed: 0.0,
            duration: f64::from(millis.min(2000)) / 1000.0,
        });
        None
    }
    pub fn advance(&mut self, elapsed: Duration) -> Option<DockHover> {
        let a = self.animation.as_mut()?;
        a.elapsed += elapsed.as_secs_f64();
        let t = (a.elapsed / a.duration).clamp(0.0, 1.0);
        let blend = 1.0 - (1.0 - t).powi(3);
        let value = DockHover {
            focus: a.from.focus + (a.to.focus - a.from.focus) * blend,
            strength: a.from.strength + (a.to.strength - a.from.strength) * blend,
        };
        if t >= 1.0 {
            self.animation = None;
        }
        Some(value)
    }
}

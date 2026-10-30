use std::time::Duration;

/// A finite animation in row units. The UI supplies elapsed time only while active.
#[derive(Default)]
pub struct SmoothScroll {
    animation: Option<Animation>,
}
struct Animation {
    from: f64,
    target: f64,
    elapsed: f64,
}
const DURATION: f64 = 0.18;
impl SmoothScroll {
    pub fn active(&self) -> bool {
        self.animation.is_some()
    }
    pub fn cancel(&mut self) {
        self.animation = None;
    }
    pub fn wheel(&mut self, current: f64, maximum: f64, delta: i16) -> bool {
        if delta == 0 {
            return self.active();
        }
        // Repeated input extends the destination, without jumping the rendered
        // content to the old target. Fractional deltas produce fractional rows.
        let old_target = self.animation.as_ref().map_or(current, |a| a.target);
        let movement = -f64::from(delta) / 120.0;
        let base = if (old_target - current) * movement < 0.0 {
            current
        } else {
            old_target
        };
        let target = (base + movement).clamp(0.0, maximum);
        if (target - current).abs() < 0.0001 {
            self.cancel();
            return false;
        }
        self.animation = Some(Animation {
            from: current,
            target,
            elapsed: 0.0,
        });
        true
    }
    pub fn advance(&mut self, elapsed: Duration) -> Option<f64> {
        let animation = self.animation.as_mut()?;
        animation.elapsed += elapsed.as_secs_f64();
        let t = (animation.elapsed / DURATION).min(1.0);
        let position =
            animation.from + (animation.target - animation.from) * (1.0 - (1.0 - t).powi(3));
        if t >= 1.0 {
            self.animation = None;
        }
        Some(position)
    }
}

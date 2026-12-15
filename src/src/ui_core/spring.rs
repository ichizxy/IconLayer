use springs::SpringConfig;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    state: springs::Spring<f64>,
    sampled: Option<Instant>,
}

impl Spring {
    /// Both tuning parameters must be positive. Response is the undamped
    /// period, not a deadline. Damping 1 is critical; lower allows overshoot.
    pub fn new(value: f64, response_ms: u32, damping_ratio: f64) -> Self {
        let config =
            SpringConfig::from_response_damping(f64::from(response_ms) / 1000., damping_ratio);
        Self {
            state: springs::Spring::new(value).with_config(config),
            sampled: None,
        }
    }

    pub fn value(&self) -> f64 {
        self.state.value()
    }

    pub fn target(&self) -> f64 {
        self.state.target()
    }

    /// Value units per second, useful for stretch or directional feedback.
    pub fn velocity(&self) -> f64 {
        self.state.velocity()
    }

    pub fn active(&self) -> bool {
        self.sampled.is_some()
    }

    pub fn snap(&mut self, value: f64) {
        self.state.snap_to(value);
        self.sampled = None;
    }

    pub fn retarget(&mut self, target: f64, now: Instant, animate: bool) {
        if !animate {
            self.snap(target);
            return;
        }
        // Integrate up to the input event with the old target. A reversal
        // between two wakes keeps both the position and the incoming velocity.
        self.tick(now);
        self.state.set_target(target);
        if self.state.is_settled() {
            self.snap(target);
        } else {
            self.sampled.get_or_insert(now);
        }
    }

    /// Returns whether to schedule another frame, not whether to repaint.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some(last) = self.sampled
            && now > last
        {
            self.state.advance((now - last).as_secs_f64());
            self.sampled = (!self.state.is_settled()).then_some(now);
        }
        self.active()
    }
}

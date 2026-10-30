use super::*;

impl State {
    pub(super) fn stop_scroll(&mut self) {
        self.scroll_motion.cancel();
        self.dock_motion.cancel();
        self.dock_pointer = None;
        self.scroll_tick = None;
        self.scroll_clock = None;
    }
    pub(super) fn start_scroll_clock(&mut self) {
        self.scroll_clock = None;
        self.scroll_epoch = self.scroll_epoch.wrapping_add(1);
        self.scroll_tick = Some(std::time::Instant::now());
        match AnimationClock::start(
            self.front,
            self.scroll_epoch,
            self.config.preferences.animation_fps,
        ) {
            Ok(clock) => self.scroll_clock = Some(clock),
            Err(error) => {
                self.app.status = format!("动画时钟不可用：{error}");
                self.advance_scroll(std::time::Duration::from_secs(3));
            }
        }
    }
    pub(super) fn set_animation_fps(&mut self, rate: crate::domain::preferences::FrameRate) {
        if self.config.preferences.animation_fps != rate {
            self.config.preferences.animation_fps = rate;
            if self.scroll_motion.active() || self.dock_motion.active() {
                self.scroll_clock = None;
                self.start_scroll_clock();
            }
        }
    }
    pub(super) fn advance_scroll(&mut self, elapsed: std::time::Duration) {
        let mut redraw = false;
        let dock_was_active = self.dock_motion.active();
        if let Some(hover) = self.dock_motion.advance(elapsed) {
            self.app.dock_hover = hover;
            redraw = true;
        }
        if let Some(position) = self.scroll_motion.advance(elapsed) {
            self.app
                .set_scroll_position(position.min(self.view.maximum_scroll(&self.app)));
            redraw = true;
        }
        if redraw {
            self.redraw();
        }
        if dock_was_active && !self.dock_motion.active() {
            self.dock_tooltip();
        }
        if !self.scroll_motion.active() && !self.dock_motion.active() {
            self.scroll_tick = None;
            self.scroll_clock = None;
        }
    }
}

//! Editor-only geometry rides the same one-shot clock as the native controls.
//! The actual crop, selection, prompt and enabled states never await a frame.
use super::*;
use crate::animation::{Spring, motion_enabled};
use std::time::Instant;
use ui_core::Family;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    Idle,
    Reading,
    Ready,
    Error,
}

pub(super) struct Motion {
    enabled: Cell<bool>,
    pub contact: Cell<Spring>,
    pub zoom: Cell<Spring>,
    pub badge: Cell<Spring>,
    pub mark: Cell<Spring>,
    pub sheet: Cell<Spring>,
    pub status: Cell<Status>,
    pub phase: Cell<f64>,
    last: Cell<Option<Instant>>,
    #[cfg(test)]
    pub clock: Cell<Option<Instant>>,
}

impl Motion {
    pub fn new(contrast: bool, design: Design) -> Self {
        // The floating sheet flexes; the console latches and the index
        // settles without overshoot. Input always updates the crop directly.
        let (sheet, damping) = match design.family() {
            Family::Island => (245, 0.86),
            Family::Deck => (208, 0.93),
            Family::Index => (182, 1.),
        };
        Self {
            enabled: Cell::new(!contrast && motion_enabled()),
            contact: Cell::new(Spring::new(0., 160, 0.76)),
            zoom: Cell::new(Spring::new(0., 138, 0.74)),
            badge: Cell::new(Spring::new(0., 205, 0.70)),
            mark: Cell::new(Spring::new(0., 202, 0.83)),
            sheet: Cell::new(Spring::new(0., sheet, damping)),
            status: Cell::new(Status::Idle),
            phase: Cell::new(0.),
            last: Cell::default(),
            #[cfg(test)]
            clock: Cell::default(),
        }
    }

    pub fn preferences(&self, contrast: bool) {
        self.enabled.set(!contrast && motion_enabled());
    }

    pub fn enabled(&self) -> bool {
        self.enabled.get()
    }

    #[cfg(test)]
    pub fn test_clock(&self, enabled: bool) {
        self.enabled.set(enabled);
        self.clock.set(Some(Instant::now()));
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(t) = self.clock.get() {
            return t;
        }
        Instant::now()
    }

    fn axes(&self) -> [&Cell<Spring>; 5] {
        [
            &self.contact,
            &self.zoom,
            &self.badge,
            &self.mark,
            &self.sheet,
        ]
    }

    fn pending(&self) -> bool {
        self.axes().iter().any(|s| s.get().active()) || self.status.get() == Status::Reading
    }
}

impl Dialog<'_> {
    pub(super) fn moving(&self) -> bool {
        self.motion.enabled()
            && unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
    }

    pub(super) fn target(&self, axis: &Cell<Spring>, goal: f64) {
        let mut spring = axis.get();
        let now = self.motion.now();
        spring.retarget(goal, now, self.moving());
        axis.set(spring);
        self.request_animation();
    }

    pub(super) fn request_animation(&self) {
        #[cfg(test)]
        if self.motion.clock.get().is_some() {
            return;
        }
        if self.motion.pending() && self.moving() && !self.controls.request() {
            self.settle();
        }
    }

    pub fn settle(&self) {
        for axis in self.motion.axes() {
            let mut s = axis.get();
            s.snap(s.target());
            axis.set(s);
        }
        self.motion.last.set(None);
        self.end_transition();
        self.invalidate_samples();
    }

    pub fn animate(&self) {
        let m = &self.motion;
        let now = m.now();
        let stage = m.contact.get().active() || m.zoom.get().active();
        let reading = m.status.get() == Status::Reading && self.moving();
        let preview = m.badge.get().active() || m.mark.get().active() || reading;
        let sheet = m.sheet.get().active();
        let tick = |axis: &Cell<Spring>, tolerance: f64, speed: f64| {
            let mut s = axis.get();
            if s.active() {
                if s.tick(now)
                    && (s.target() - s.value()).abs() < tolerance
                    && s.velocity().abs() < speed
                {
                    s.snap(s.target());
                }
                axis.set(s);
            }
        };
        tick(&m.contact, 0.003, 0.3);
        tick(&m.zoom, 0.04, 2.);
        tick(&m.badge, 0.003, 0.3);
        tick(&m.mark, 0.003, 0.3);
        // Once the sheet is within one pixel, return live hover / focus
        // rendering to the children rather than animating a stationary image.
        tick(&m.sheet, 0.002, 0.65);
        if reading && let Some(last) = m.last.replace(Some(now)) {
            m.phase
                .set((m.phase.get() + (now - last).as_secs_f64() / 0.86).fract());
        }
        if stage {
            invalidate(self.child(STAGE));
        }
        if preview {
            self.redraw_part(PREVIEW);
        }
        if sheet {
            if m.sheet.get().active() {
                invalidate(self.child(LAYER));
            } else {
                self.end_transition();
            }
        }
        self.request_animation();
    }

    pub(super) fn contact(&self, down: bool) {
        self.target(&self.motion.contact, f64::from(down));
        invalidate(self.child(STAGE));
    }

    pub(super) fn zoom_feedback(&self) {
        let tick = self.crop.get().slider(&self.image.borrow());
        self.target(&self.motion.zoom, f64::from(tick));
    }

    pub(super) fn status(&self, status: Status) {
        let m = &self.motion;
        if status == Status::Idle
            && self.prompt.get().is_none()
            && m.sheet.get().target() == 0.
            && m.sheet.get().active()
        {
            self.end_transition();
        }
        let prior = m.status.replace(status);
        if prior == status {
            return;
        }
        if prior == Status::Error {
            unsafe {
                let _ = ShowWindow(self.child(ALERT), SW_HIDE);
            }
            invalidate(self.child(STAGE));
        }
        m.last.set((status == Status::Reading).then(|| m.now()));
        self.target(&m.badge, f64::from(status != Status::Idle));
        if status != Status::Idle {
            self.target(
                &m.mark,
                match status {
                    Status::Ready => 1.,
                    Status::Error => -1.,
                    _ => 0.,
                },
            );
        }
        self.redraw_part(PREVIEW);
    }

    pub(super) fn redraw_part(&self, id: i32) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), Some(&self.layout.get().at(id)), false);
        }
    }

    pub(super) fn invalidate_samples(&self) {
        invalidate(self.child(STAGE));
        self.redraw_part(PREVIEW);
        self.redraw_part(PERCENT);
    }
}

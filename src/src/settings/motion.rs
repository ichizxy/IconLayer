//! A dialog samples all of its moving surfaces at one instant. The native
//! controls still own the values, capture, focus, accessibility and hit boxes.
use super::{Design, theme::State};
use crate::animation::{FrameClock, Spring, motion_enabled};
use std::{
    cell::{Cell, RefCell},
    ops::RangeInclusive,
    time::Instant,
};
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::InvalidateRect,
    UI::{Controls::NMCUSTOMDRAW, Input::KeyboardAndMouse::GetCapture, WindowsAndMessaging::*},
};

const FRAME: u32 = WM_APP + 0x73;
const TIMER: usize = 0x5343;

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Heat,
    Press,
    Toggle,
    Center,
    Width,
    Thumb,
    Step(RECT),
}

impl Axis {
    fn spring(self, initial: f64, design: Design) -> Spring {
        use ui_core::Control;
        match self {
            Self::Heat => Control::Heat,
            Self::Press => Control::Press,
            Self::Toggle => Control::Toggle,
            Self::Center => Control::Center,
            Self::Width => Control::Width,
            Self::Thumb => Control::Thumb,
            Self::Step(_) => Control::Step,
        }
        .spring(initial, design)
    }
}

struct Track {
    ids: RangeInclusive<i32>,
    axis: Axis,
    spring: Spring,
}

#[derive(Clone, Copy)]
pub(crate) struct Indicator {
    pub(super) center: f64,
    pub(super) width: f64,
    pub(super) velocity: f64,
    pub(super) first: bool,
    pub(super) last: bool,
}

pub(crate) struct Controls {
    hwnd: HWND,
    clock: FrameClock,
    enabled: Cell<bool>,
    design: Cell<Design>,
    tracks: RefCell<Vec<Track>>,
    #[cfg(test)]
    instant: Cell<Option<Instant>>,
}

impl Controls {
    pub(crate) fn new(hwnd: HWND, contrast: bool) -> Self {
        Self {
            hwnd,
            clock: FrameClock::new(hwnd, FRAME, TIMER),
            enabled: Cell::new(!contrast && motion_enabled()),
            design: Cell::default(),
            tracks: RefCell::default(),
            #[cfg(test)]
            instant: Cell::default(),
        }
    }

    /// A shared motion profile keeps the indicator's position and velocity
    /// across adjacent theme buttons. A different profile starts fresh.
    pub(crate) fn set_design(&self, design: Design) {
        let previous = self.design.replace(design);
        if previous.definition().control_motion != design.definition().control_motion {
            self.tracks.borrow_mut().clear();
        }
    }

    pub(crate) fn preferences(&self, contrast: bool) {
        self.enabled.set(!contrast && motion_enabled());
        if !self.enabled.get() {
            self.settle();
        }
    }

    /// Call before unlinking the window procedure during teardown.
    pub(crate) fn stop(&self) {
        self.clock.stop();
        self.tracks.borrow_mut().clear();
    }

    /// Invoke before the host's own dispatch. No timer is left running
    /// while hidden or after the final (exact endpoint) invalidation.
    pub(crate) fn message(&self, msg: u32, w: WPARAM) -> bool {
        if self.clock.take(msg, w) {
            self.advance(Some(Instant::now()));
            return true;
        }
        match msg {
            WM_SHOWWINDOW if w.0 == 0 => self.settle(),
            WM_SIZE if w.0 == SIZE_MINIMIZED as usize => self.settle(),
            WM_MOVE | WM_SIZE | WM_DISPLAYCHANGE => self.clock.moved(msg == WM_DISPLAYCHANGE),
            WM_DPICHANGED | WM_DESTROY => self.stop(),
            _ => {}
        }
        false
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(t) = self.instant.get() {
            return t;
        }
        Instant::now()
    }

    /// Share the dialog's one-shot wake with host geometry. Advance it when
    /// message() returns true, rearm while moving and snap on failure.
    pub(crate) fn request(&self) -> bool {
        #[cfg(test)]
        if self.instant.get().is_some() {
            return true;
        }
        self.clock.request()
    }

    fn follow(&self, ids: RangeInclusive<i32>, axis: Axis, target: f64, enabled: bool) -> Spring {
        let mut tracks = self.tracks.borrow_mut();
        let index = tracks
            .iter()
            .position(|t| t.ids == ids && t.axis == axis)
            .unwrap_or_else(|| {
                let initial = if matches!(axis, Axis::Heat | Axis::Press) {
                    0.
                } else {
                    target
                };
                let spring = axis.spring(initial, self.design.get());
                tracks.push(Track { ids, axis, spring });
                tracks.len() - 1
            });
        let spring = &mut tracks[index].spring;
        if !enabled || !self.enabled.get() {
            spring.snap(target);
        } else if spring.target() != target {
            let shown =
                unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() };
            spring.retarget(target, self.now(), shown);
            if spring.active() && !self.request() {
                spring.snap(target);
            }
        }
        *spring
    }

    fn settle(&self) {
        self.advance(None);
    }

    fn advance(&self, now: Option<Instant>) {
        let mut pending = false;
        let mut dirty = Vec::new();
        for track in self.tracks.borrow_mut().iter_mut() {
            let s = &mut track.spring;
            if !s.active() {
                continue;
            }
            if let Some(t) = now {
                if s.tick(t)
                    && matches!(track.axis, Axis::Center | Axis::Width | Axis::Thumb)
                    && (s.target() - s.value()).abs() < 0.035
                    && s.velocity().abs() < 1.
                {
                    s.snap(s.target());
                }
                pending |= s.active();
            } else {
                s.snap(s.target());
            }
            if !dirty.iter().any(|(ids, _)| ids == &track.ids) {
                dirty.push((track.ids.clone(), track.axis));
            }
        }
        // take() consumed the one-shot. On natural completion leave its
        // refresh estimate intact: a moving host may rearm in this dispatch.
        if now.is_none() {
            self.clock.stop();
        } else if pending && !self.request() {
            self.settle();
        }
        for (ids, axis) in dirty {
            unsafe {
                if let Axis::Step(r) = axis {
                    let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
                } else {
                    for id in ids {
                        if let Ok(h) = GetDlgItem(Some(self.hwnd), id) {
                            let _ = InvalidateRect(Some(h), None, false);
                        }
                    }
                }
            }
        }
    }

    /// Register the checked cell at layout/selection time. The moving
    /// indicator is one object in parent pixels, not a cross-fade between
    /// independent children. Paint projects it through each child's origin.
    pub(crate) fn select(&self, ids: RangeInclusive<i32>, area: RECT, enabled: bool) {
        let width = f64::from(area.right - area.left);
        let center = f64::from(area.left) + width * 0.5;
        self.follow(ids.clone(), Axis::Center, center, enabled);
        self.follow(ids, Axis::Width, width, enabled);
    }

    pub(crate) fn indicator(&self, id: i32, area: RECT) -> Indicator {
        let tracks = self.tracks.borrow();
        let get = |axis| {
            tracks
                .iter()
                .find(|t| t.axis == axis && t.ids.contains(&id))
        };
        let width = get(Axis::Width).map_or(0., |t| t.spring.value());
        let center = get(Axis::Center);
        Indicator {
            center: center.map_or(0., |t| t.spring.value() - f64::from(area.left)),
            velocity: center.map_or(0., |t| t.spring.velocity()),
            width,
            first: center.is_none_or(|t| *t.ids.start() == id),
            last: center.is_none_or(|t| *t.ids.end() == id),
        }
    }

    /// The same shared shape, projected onto a vertical strip. Both methods
    /// take the original, untransposed child rectangle in parent pixels.
    pub(super) fn select_side(&self, ids: RangeInclusive<i32>, area: RECT, enabled: bool) {
        self.select(ids, transpose(area), enabled);
    }

    pub(super) fn side_indicator(&self, id: i32, area: RECT) -> Indicator {
        self.indicator(id, transpose(area))
    }

    pub(super) fn toggle(&self, id: i32, on: bool, enabled: bool) -> Spring {
        self.follow(id..=id, Axis::Toggle, f64::from(on), enabled)
    }

    fn contact(&self, d: &NMCUSTOMDRAW, mut state: State) -> State {
        let id = d.hdr.idFrom as i32;
        let value = |axis, goal| self.follow(id..=id, axis, f64::from(goal), state.enabled);
        state.heat = value(Axis::Heat, state.hot).value().clamp(0., 1.);
        let press = value(Axis::Press, state.pressed);
        state.press = press.value();
        state.rate = press.velocity();
        state
    }

    pub(crate) fn button(&self, d: &NMCUSTOMDRAW, checked: bool) -> State {
        self.contact(d, State::new(d, checked))
    }

    pub(super) fn scrub(&self, d: &NMCUSTOMDRAW, x: f64) -> (State, Spring) {
        let id = d.hdr.idFrom as i32;
        let mut state = State::new(d, false);
        state.pressed = state.enabled && unsafe { GetCapture() } == d.hdr.hwndFrom;
        let spring = self.follow(id..=id, Axis::Thumb, x, state.enabled && !state.pressed);
        (self.contact(d, state), spring)
    }

    pub(super) fn step(&self, id: i32, area: RECT, from: i32, to: i32) {
        if from != to {
            self.follow(id..=id, Axis::Step(area), f64::from(from), true);
            self.follow(id..=id, Axis::Step(area), f64::from(to), true);
        }
    }

    pub(super) fn impulse(&self, id: i32) -> f64 {
        self.tracks
            .borrow()
            .iter()
            .find(|t| t.ids.contains(&id) && matches!(t.axis, Axis::Step(_)))
            .map_or(0., |t| (t.spring.velocity() / 19.).clamp(-1., 1.))
    }
}

fn transpose(r: RECT) -> RECT {
    RECT {
        left: r.top,
        top: r.left,
        right: r.bottom,
        bottom: r.right,
    }
}

#[cfg(test)]
impl Controls {
    pub(crate) fn frame_message(msg: u32, w: WPARAM) -> bool {
        w.0 == TIMER && matches!(msg, FRAME | WM_TIMER)
    }

    pub(super) fn travel(&self, id: i32) -> (bool, f64) {
        let tracks = self.tracks.borrow();
        let track = tracks
            .iter()
            .find(|t| t.ids.contains(&id) && matches!(t.axis, Axis::Thumb | Axis::Center))
            .expect("painted slider or selected segment");
        (track.spring.active(), track.spring.value())
    }

    // Real child HWNDs and paint paths; only the time source is controllable.
    pub(super) fn test_clock(&self, enabled: bool, manual: bool) {
        self.settle();
        self.instant.set(manual.then(Instant::now));
        self.enabled.set(enabled);
    }

    pub(super) fn test_elapsed(&self, millis: u64) {
        let now = self.instant.get().unwrap() + std::time::Duration::from_millis(millis);
        self.instant.set(Some(now));
        self.advance(Some(now));
    }

    pub(crate) fn running(&self) -> bool {
        self.tracks.borrow().iter().any(|t| t.spring.active())
    }
}

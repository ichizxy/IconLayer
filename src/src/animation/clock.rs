//! Per-HWND, one-shot wakes. The worker only posts a message: sampling,
//! rearming and drawing stay on the owning window thread.
use std::{
    cell::{Cell, OnceCell},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, RECT, WPARAM},
        Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR},
        System::Threading::*,
        UI::WindowsAndMessaging::{
            GetWindowRect, KillTimer, PostMessageW, SetTimer, USER_TIMER_MINIMUM, WM_TIMER,
        },
    },
    core::{BOOL, Owned},
};

#[derive(Clone, Copy)]
pub(crate) struct Cadence {
    pub(crate) period: Duration,
    pub(crate) due: Instant,
    pub(crate) recheck: Instant,
}

impl Cadence {
    // Keep small dispatch/paint delays out of the next deadline. After a
    // stall, start a fresh interval rather than firing catch-up samples.
    // The animation still receives real elapsed time, never this period.
    pub(crate) fn next(last: Option<Self>, now: Instant, hz: impl FnOnce() -> u32) -> Self {
        let (period, recheck) = match last {
            Some(c) if now < c.recheck => (c.period, c.recheck),
            // Child windows can miss WM_DISPLAYCHANGE. Probe on motion
            // start and during long gestures, never on an idle timer.
            _ => (
                Duration::from_secs_f64(1. / f64::from(hz())),
                now + Duration::from_secs(1),
            ),
        };
        let anchor = last
            .filter(|c| c.period == period && now <= c.due + period / 2)
            .map_or(now, |c| c.due);
        Self {
            period,
            due: anchor + period,
            recheck,
        }
    }
}

// animation_hz follows the fastest *overlapping* display, not necessarily
// the one holding the center of the window. Cache rectangles only on drag.
#[derive(Default)]
struct Outputs(Vec<(RECT, bool)>);

impl Outputs {
    fn changed(&mut self, hwnd: HWND) -> bool {
        unsafe extern "system" fn visit(_: HMONITOR, _: HDC, r: *mut RECT, p: LPARAM) -> BOOL {
            unsafe { (*(p.0 as *mut Outputs)).0.push((*r, false)) };
            true.into()
        }
        let mut bounds = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut bounds) }.is_err() {
            self.0.clear();
            return true;
        }
        let first = self.0.is_empty();
        if first
            && !unsafe { EnumDisplayMonitors(None, None, Some(visit), LPARAM(self as *mut _ as _)) }
                .as_bool()
        {
            self.0.clear();
            return true;
        }
        self.update(bounds) || first
    }

    fn update(&mut self, bounds: RECT) -> bool {
        let mut changed = false;
        for (r, covered) in &mut self.0 {
            let overlaps = bounds.left < r.right
                && bounds.right > r.left
                && bounds.top < r.bottom
                && bounds.bottom > r.top;
            changed |= std::mem::replace(covered, overlaps) != overlaps;
        }
        changed
    }
}

/// Share one clock across a dialog's controls. Reserve a private message
/// and a nonzero WM_TIMER id on that HWND. Stop on hide or destruction.
pub(crate) struct FrameClock {
    timer: Timer,
    pending: Cell<bool>,
    moved: Cell<bool>,
    outputs: Cell<Outputs>,
}

impl FrameClock {
    pub(crate) fn new(hwnd: HWND, wake: u32, timer_id: usize) -> Self {
        Self {
            timer: Timer::new(hwnd, wake, timer_id),
            pending: Cell::new(false),
            moved: Cell::new(false),
            outputs: Cell::default(),
        }
    }

    /// Coalesce position changes until the next natural arm. Keep an
    /// outstanding wake and the phase anchor for same-rate moves.
    pub(crate) fn moved(&self, display_changed: bool) {
        if display_changed {
            self.outputs.take();
        }
        self.moved.set(true);
    }

    /// Repeated input must not postpone a frame. If both clock sources
    /// fail, the caller should snap the controls to their logical states.
    pub(crate) fn request(&self) -> bool {
        if self.pending.get() && !self.timer.missed() {
            return true;
        }
        if self.moved.replace(false)
            && let Some(mut cadence) = self.timer.cadence.get()
        {
            let mut outputs = self.outputs.take();
            if outputs.changed(self.timer.hwnd) {
                cadence.recheck = Instant::now();
                self.timer.cadence.set(Some(cadence));
            }
            self.outputs.set(outputs);
        }
        let armed = self.timer.arm(Duration::ZERO);
        self.pending.set(armed);
        armed
    }

    /// Consume only this clock's wake. Request again if any spring is active.
    pub(crate) fn take(&self, msg: u32, w: WPARAM) -> bool {
        if w.0 != self.timer.id {
            return false;
        }
        if msg == self.timer.wake {
            // Drain a stale slot even after stop() so the next wake can post.
            self.timer.posted() && self.pending.replace(false)
        } else if msg == WM_TIMER && self.timer.fallback.get() && self.pending.replace(false) {
            // Unlike the waitable timer, SetTimer repeats until killed.
            self.timer.stop();
            true
        } else {
            false
        }
    }

    pub(crate) fn stop(&self) {
        self.outputs.take();
        if self.pending.replace(false) {
            self.timer.stop();
        } else {
            self.timer.cadence.set(None);
        }
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The shelf uses the same timer for display frames and deferred folds.
/// Its logical deadlines and reentrant retries live in the shelf's Pulse.
pub(crate) struct Timer {
    hwnd: HWND,
    wake: u32,
    id: usize,
    alarm: OnceCell<Option<Alarm>>,
    fallback: Cell<bool>,
    cadence: Cell<Option<Cadence>>,
}

impl Timer {
    pub(crate) fn new(hwnd: HWND, wake: u32, id: usize) -> Self {
        Self {
            hwnd,
            wake,
            id,
            alarm: OnceCell::new(),
            fallback: Cell::new(false),
            cadence: Cell::new(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn fallback(&self) -> &Cell<bool> {
        &self.fallback
    }

    #[cfg(test)]
    pub(crate) fn cadence(&self) -> &Cell<Option<Cadence>> {
        &self.cadence
    }

    fn alarm(&self) -> Option<&Alarm> {
        self.alarm.get()?.as_ref()
    }

    pub(crate) fn on_cadence(&self) -> bool {
        self.cadence.get().is_some()
    }

    pub(crate) fn posted(&self) -> bool {
        self.alarm()
            .is_some_and(|a| a.signal.slot.swap(EMPTY, SeqCst) == READY)
    }

    pub(crate) fn missed(&self) -> bool {
        self.alarm()
            .is_some_and(|a| a.signal.slot.load(SeqCst) == FAILED)
    }

    fn wait_for(&self, delay: Duration) -> Duration {
        if !delay.is_zero() {
            self.cadence.set(None);
            return delay;
        }
        let next = Cadence::next(self.cadence.get(), Instant::now(), || {
            crate::screens::animation_hz(self.hwnd)
        });
        self.cadence.set(Some(next));
        next.due
            .saturating_duration_since(Instant::now())
            .max(Duration::from_nanos(100))
    }

    pub(crate) fn arm(&self, delay: Duration) -> bool {
        let overdue = self.missed();
        if !self.fallback.get() {
            if let Some(alarm) = self
                .alarm
                .get_or_init(|| Alarm::new(self.hwnd, self.wake, self.id).ok())
            {
                if !overdue && alarm.arm(self.wait_for(delay)).is_ok() {
                    return true;
                }
                alarm.cancel();
            }
            // Includes systems without CREATE_WAITABLE_TIMER_HIGH_RESOLUTION.
            self.cadence.set(None);
            self.fallback.set(true);
        }
        let ms = if overdue {
            USER_TIMER_MINIMUM
        } else {
            (delay.as_millis() as u32).max(USER_TIMER_MINIMUM)
        };
        unsafe { SetTimer(Some(self.hwnd), self.id, ms, None) != 0 }
    }

    pub(crate) fn stop(&self) {
        self.cadence.set(None);
        if self.fallback.get() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), self.id);
            }
        } else if let Some(alarm) = self.alarm() {
            alarm.cancel();
        }
    }
}

// A posted message cannot be recalled on cancellation. Leave its slot
// occupied but stale: dispatch will ignore it unless a new deadline has
// actually elapsed, in which case it delivers the new wake instead.
const EMPTY: u8 = 0;
const READY: u8 = 1;
const STALE: u8 = 2;
const FAILED: u8 = 3;

struct Signal {
    window: usize,
    wake: u32,
    id: usize,
    slot: AtomicU8,
}

unsafe extern "system" fn notify(
    _: PTP_CALLBACK_INSTANCE,
    context: *mut core::ffi::c_void,
    _: PTP_WAIT,
    _: u32,
) {
    // Alarm owns this allocation until all callbacks have returned. No
    // UI state pointer crosses threads, and PostMessage never waits on it.
    let signal = unsafe { &*context.cast::<Signal>() };
    if signal.slot.swap(READY, SeqCst) == EMPTY {
        let hwnd = HWND(signal.window as _);
        if unsafe { PostMessageW(Some(hwnd), signal.wake, WPARAM(signal.id), LPARAM(0)) }.is_err() {
            signal.slot.store(FAILED, SeqCst);
        }
    }
}

struct Alarm {
    wait: Owned<PTP_WAIT>,
    timer: Owned<HANDLE>,
    signal: Arc<Signal>,
}

impl Alarm {
    fn new(hwnd: HWND, wake: u32, id: usize) -> windows::core::Result<Self> {
        let signal = Arc::new(Signal {
            window: hwnd.0 as _,
            wake,
            id,
            slot: AtomicU8::new(EMPTY),
        });
        unsafe {
            let timer = Owned::new(CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                (TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE).0,
            )?);
            let context = Arc::as_ptr(&signal).cast_mut().cast();
            let wait = Owned::new(CreateThreadpoolWait(Some(notify), Some(context), None)?);
            Ok(Self {
                wait,
                timer,
                signal,
            })
        }
    }

    fn arm(&self, delay: Duration) -> windows::core::Result<()> {
        // Negative 100 ns units are relative (unaffected by wall clock changes).
        let due = -(delay.as_nanos().div_ceil(100) as i64);
        unsafe {
            SetWaitableTimer(*self.timer, &due, 0, None, None, false)?;
            SetThreadpoolWait(*self.wait, Some(*self.timer), None);
        }
        Ok(())
    }

    fn cancel(&self) {
        unsafe {
            SetThreadpoolWait(*self.wait, None, None);
            let _ = CancelWaitableTimer(*self.timer);
            WaitForThreadpoolWaitCallbacks(*self.wait, true);
        }
        let slot = &self.signal.slot;
        slot.store(
            match slot.load(SeqCst) {
                READY | STALE => STALE,
                _ => EMPTY,
            },
            SeqCst,
        );
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[test]
fn dragging_only_changes_coverage_at_output_edges() {
    let span = |left, right| RECT {
        left,
        top: 0,
        right,
        bottom: 100,
    };
    let mut outputs = Outputs(vec![(span(-100, 0), false), (span(0, 100), false)]);
    assert!(outputs.update(span(-95, -55)));
    assert!(!outputs.update(span(-40, 0)));
    assert!(outputs.update(span(-39, 1)));
    assert!(!outputs.update(span(-1, 39)));
    assert!(outputs.update(span(0, 40)));
    assert!(outputs.update(span(-80, -40)));
    assert!(!outputs.update(span(-70, -30)));
}

#[test]
fn dialog_wakes_are_single_shot_and_cancel_safe() -> crate::AppResult<()> {
    use windows::{Win32::UI::WindowsAndMessaging::*, core::w};
    crate::check::menus::process::private_test(|| {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                40,
                40,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| e.to_string())?;
        let peek = |kind| {
            let mut msg = MSG::default();
            unsafe { PeekMessageW(&mut msg, Some(hwnd), kind, kind, PM_REMOVE) }
                .as_bool()
                .then_some(msg)
        };
        for (legacy, wake, id) in [(false, WM_APP + 12, 31), (true, WM_APP + 13, 32)] {
            let clock = FrameClock::new(hwnd, wake, id);
            clock.timer.fallback.set(legacy);
            for cancel in [true, false, false] {
                assert!(clock.request());
                if let Some(mut c) = clock.timer.cadence.get() {
                    // Stand in for another monitor without requiring two.
                    assert_ne!(c.period, Duration::from_nanos(1));
                    c.period = Duration::from_nanos(1);
                    c.recheck = Instant::now() + Duration::from_secs(60);
                    clock.timer.cadence.set(Some(c));
                }
                let deadline = clock.timer.cadence.get().map(|c| c.due);
                clock.moved(false);
                clock.moved(false);
                assert!(clock.request());
                assert_eq!(deadline, clock.timer.cadence.get().map(|c| c.due));
                let kind = if clock.timer.fallback.get() {
                    WM_TIMER
                } else {
                    wake
                };
                let until = Instant::now() + Duration::from_secs(2);
                let msg = loop {
                    if let Some(msg) = peek(kind) {
                        break msg;
                    }
                    assert!(Instant::now() < until);
                    std::thread::sleep(Duration::from_millis(2));
                };
                assert_eq!(msg.wParam.0, id);
                assert!(!clock.take(kind, WPARAM(id + 1)));
                assert!(!clock.take(wake + 1, msg.wParam));
                if cancel {
                    clock.stop();
                }
                assert_eq!(clock.take(kind, msg.wParam), !cancel);
                assert!(!clock.take(kind, msg.wParam));
            }
            clock.moved(true);
            std::thread::sleep(Duration::from_millis(70));
            assert!(peek(wake).is_none() && peek(WM_TIMER).is_none());
            clock.stop();
        }
        unsafe { DestroyWindow(hwnd) }.map_err(|e| e.to_string())
    })
}

//! A single-shot alarm. Only the HWND thread samples the board and rearms;
//! a late paint or a nested pump never creates a backlog of animation work.
use super::{FRAME_TIMER, SHELF_WAKE};
use std::{
    cell::{Cell, OnceCell},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering::SeqCst},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, LPARAM, WPARAM},
        System::Threading::*,
        UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, USER_TIMER_MINIMUM},
    },
    core::Owned,
};

// Leave headroom for draw/submission jitter within a 60 Hz frame.
const FRAME: Duration = Duration::from_micros(12_500);

pub(in crate::window) struct Pulse {
    hwnd: HWND,
    timer: OnceCell<Option<Alarm>>,
    fallback: Cell<bool>,
    pub(super) delay: Cell<Duration>,
}

impl Pulse {
    pub(in crate::window) fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            timer: OnceCell::new(),
            fallback: Cell::new(false),
            delay: Cell::new(Duration::ZERO),
        }
    }

    fn alarm(&self) -> Option<&Alarm> {
        self.timer.get()?.as_ref()
    }

    pub(in crate::window) fn take(&self) -> bool {
        self.alarm()
            .is_some_and(|a| a.signal.slot.swap(EMPTY, SeqCst) == READY)
    }

    // The existing housekeeping timer can recover from a full message
    // queue. It does not drive the animation or synthesize a missed tick.
    pub(in crate::window) fn missed(&self) -> bool {
        self.alarm()
            .is_some_and(|a| a.signal.slot.load(SeqCst) == FAILED)
    }

    pub(super) fn arm(&self, delay: Duration) -> bool {
        self.delay.set(delay);
        self.arm_timer(delay)
    }

    pub(super) fn retry(&self) -> bool {
        self.arm_timer(Duration::ZERO)
    }

    fn arm_timer(&self, delay: Duration) -> bool {
        let overdue = self.missed();
        if !self.fallback.get() {
            if let Some(alarm) = self.timer.get_or_init(|| Alarm::new(self.hwnd).ok()) {
                let delay = if delay.is_zero() { FRAME } else { delay };
                if !overdue && alarm.arm(delay).is_ok() {
                    return true;
                }
                alarm.cancel();
            }
            // Includes systems without CREATE_WAITABLE_TIMER_HIGH_RESOLUTION.
            self.fallback.set(true);
        }
        let ms = if overdue {
            USER_TIMER_MINIMUM
        } else {
            (delay.as_millis() as u32).max(USER_TIMER_MINIMUM)
        };
        unsafe { SetTimer(Some(self.hwnd), FRAME_TIMER, ms, None) != 0 }
    }

    pub(super) fn stop(&self) {
        self.delay.set(Duration::ZERO);
        if self.fallback.get() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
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
    slot: AtomicU8,
}

unsafe extern "system" fn notify(
    _: PTP_CALLBACK_INSTANCE,
    context: *mut core::ffi::c_void,
    _: PTP_WAIT,
    _: u32,
) {
    // Alarm owns this allocation until all callbacks have returned. No
    // Surface pointer crosses threads, and PostMessage never waits on it.
    let signal = unsafe { &*context.cast::<Signal>() };
    if signal.slot.swap(READY, SeqCst) == EMPTY {
        let hwnd = HWND(signal.window as _);
        if unsafe { PostMessageW(Some(hwnd), SHELF_WAKE, WPARAM(FRAME_TIMER), LPARAM(0)) }.is_err()
        {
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
    fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let signal = Arc::new(Signal {
            window: hwnd.0 as _,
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

#[cfg(test)]
fn sample_window(dir: &std::path::Path) -> crate::AppResult<crate::window::Window> {
    let path = dir.join("sample.txt");
    std::fs::write(&path, b"test").map_err(|e| e.to_string())?;
    crate::window::Window::new(
        vec![crate::Item {
            name: "sample.txt".into(),
            source: path.into(),
        }],
        false,
    )
}

#[test]
fn cancelled_wake_and_legacy_fold_are_isolated() -> crate::AppResult<()> {
    use crate::{
        check, fixture,
        shelf::{Layout, Placement, Workspace},
    };
    use std::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::*;

    check::menus::process::private_test(|| {
        let dir = fixture::fresh_dir("host-alarm")?;
        let app = sample_window(&dir)?;
        let hwnd = app.hwnd;
        let pulse = &app.shelf_pulse;
        let mut msg = MSG::default();
        let until = || Instant::now() + Duration::from_secs(2);
        // Stall this private HWND past its first wake, then cancel without
        // consuming it. The queued wake must not advance the next countdown.
        assert!(pulse.arm(Duration::ZERO));
        if !pulse.fallback.get() {
            let end = until();
            while !unsafe {
                PeekMessageW(&mut msg, Some(hwnd), SHELF_WAKE, SHELF_WAKE, PM_NOREMOVE)
            }
            .as_bool()
            {
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(5));
            }
            pulse.stop();
            assert!(pulse.arm(Duration::from_secs(5)));
            assert!(
                unsafe { PeekMessageW(&mut msg, Some(hwnd), SHELF_WAKE, SHELF_WAKE, PM_REMOVE) }
                    .as_bool()
            );
            assert!(!pulse.take());
            assert!(
                !unsafe { PeekMessageW(&mut msg, Some(hwnd), SHELF_WAKE, SHELF_WAKE, PM_REMOVE) }
                    .as_bool()
            );
        }
        pulse.stop();

        // Exercise actual WM_TIMER delivery, not a direct call to tick().
        pulse.fallback.set(true);
        let mut ws = Workspace::default();
        let mut s = app.state.borrow_mut();
        let id = ws.create(
            Layout::Grid,
            "页",
            Placement {
                screen: s.layout.monitors[0].id.clone(),
                x: 60,
                y: 80,
                width: 300,
                height: 240,
            },
        )?;
        let style = &mut ws.panel_mut(id).unwrap().style;
        style.auto_collapse = true;
        style.delay_ms = 120;
        s.install_test_shelf(&dir, ws, false)?;
        drop(s);
        app.schedule_shelf();
        let start = app.shelf_frame.get().unwrap();
        assert_eq!(pulse.delay.get(), Duration::from_millis(120));
        app.schedule_shelf();
        assert_eq!(app.shelf_frame.get(), Some(start));
        let end = until();
        while app.shelf_frame.get().is_some() {
            assert!(Instant::now() < end);
            if unsafe { PeekMessageW(&mut msg, Some(hwnd), WM_TIMER, WM_TIMER, PM_REMOVE) }
                .as_bool()
                && msg.wParam.0 == FRAME_TIMER
            {
                unsafe { DispatchMessageW(&msg) };
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(start.elapsed() >= Duration::from_millis(120));
        assert!(app.state.borrow().desktop.board.frames()[0].collapsed);
        app.check_error()
    })
}

#[test]
fn fold_retry_survives_reentrant_wake_then_paint() -> crate::AppResult<()> {
    use crate::{
        check, fixture,
        shelf::{Layout, Placement, Workspace},
    };
    use std::time::Instant;
    use windows::Win32::UI::WindowsAndMessaging::*;

    check::menus::process::private_test(|| {
        for (legacy, ms) in [(false, 5000), (true, 250)] {
            let dir = fixture::fresh_dir("host-retry")?;
            let app = sample_window(&dir)?;
            let hwnd = app.hwnd;
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                if !IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
                }
            }
            let pulse = &app.shelf_pulse;
            pulse.fallback.set(legacy);
            let mut ws = Workspace::default();
            let mut state = app.state.borrow_mut();
            let panel = ws.create(
                Layout::Grid,
                "页",
                Placement {
                    screen: state.layout.monitors[0].id.clone(),
                    x: 60,
                    y: 80,
                    width: 300,
                    height: 240,
                },
            )?;
            let style = &mut ws.panel_mut(panel).unwrap().style;
            style.auto_collapse = true;
            style.delay_ms = ms;
            state.install_test_shelf(&dir, ws, false)?;
            drop(state);
            app.schedule_shelf();
            let start = app.shelf_frame.get().unwrap();
            let delay = Duration::from_millis(ms as u64);
            let next_wake = || {
                let kind = if pulse.fallback.get() {
                    WM_TIMER
                } else {
                    SHELF_WAKE
                };
                let end = Instant::now() + Duration::from_secs(2);
                let mut msg = MSG::default();
                loop {
                    assert!(Instant::now() < end, "missing wake {kind}");
                    if unsafe { PeekMessageW(&mut msg, Some(hwnd), kind, kind, PM_REMOVE) }
                        .as_bool()
                        && msg.wParam.0 == FRAME_TIMER
                    {
                        return msg;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            };

            // Dispatch the real due wake inside a nested pump, then repaint
            // before the retry can run. Neither may restart the fold clock.
            std::thread::sleep(delay);
            let wake = next_wake();
            let busy = app.state.borrow_mut();
            unsafe { DispatchMessageW(&wake) };
            drop(busy);
            let due = start.elapsed();
            app.redraw();
            let mut paint = MSG::default();
            assert!(
                unsafe { PeekMessageW(&mut paint, Some(hwnd), WM_PAINT, WM_PAINT, PM_REMOVE) }
                    .as_bool()
            );
            unsafe { DispatchMessageW(&paint) };
            assert!(!app.state.borrow().desktop.board.frames()[0].collapsed);
            assert_eq!(
                app.shelf_frame.get(),
                Some(start),
                "fold clock restarted on repaint"
            );
            assert_eq!(pulse.delay.get(), delay);
            let retry = next_wake();
            unsafe { DispatchMessageW(&retry) };
            println!(
                "wake={} delay={delay:?} due={due:?} folded={:?}",
                wake.message,
                start.elapsed()
            );
            assert!(app.state.borrow().desktop.board.frames()[0].collapsed);
            assert!(app.shelf_frame.get().is_none());
            app.check_error()?;
        }
        Ok(())
    })
}

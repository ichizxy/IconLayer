//! Shelf deadlines stay on the HWND thread. A late paint or a nested
//! pump never creates a backlog of animation work.
use super::{FRAME_TIMER, SHELF_WAKE};
use crate::animation::clock::Timer;
use std::{cell::Cell, time::Duration};
use windows::Win32::{
    Foundation::HWND, Graphics::Gdi::GetUpdateRect, UI::WindowsAndMessaging::USER_TIMER_MINIMUM,
};

pub(in crate::window) struct Pulse {
    hwnd: HWND,
    timer: Timer,
    paint_pending: Cell<bool>,
    pub(super) delay: Cell<Duration>,
}

impl Pulse {
    pub(in crate::window) fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            timer: Timer::new(hwnd, SHELF_WAKE, FRAME_TIMER),
            paint_pending: Cell::new(false),
            delay: Cell::new(Duration::ZERO),
        }
    }

    pub(in crate::window) fn take(&self) -> bool {
        if !self.timer.posted() {
            return false;
        }
        // A posted wake can overtake WM_PAINT after retargeting, advancing
        // the new motion before its takeover frame. Yield once, but do not
        // starve the clock under continuous invalidation or restart elapsed time.
        let pending =
            self.timer.on_cadence() && unsafe { GetUpdateRect(self.hwnd, None, false) }.as_bool();
        let was_pending = self.paint_pending.replace(pending);
        !(pending && !was_pending && self.retry())
    }

    // The existing housekeeping timer can recover from a full message
    // queue. It does not drive the animation or synthesize a missed tick.
    pub(in crate::window) fn missed(&self) -> bool {
        self.timer.missed()
    }

    pub(in crate::window) fn on_cadence(&self) -> bool {
        self.timer.on_cadence() && !self.missed()
    }

    pub(super) fn arm(&self, delay: Duration) -> bool {
        self.delay.set(delay);
        self.timer.arm(delay)
    }

    pub(super) fn retry(&self) -> bool {
        if self.delay.get().is_zero() {
            self.timer.arm(Duration::ZERO)
        } else {
            // Keep a pending fold independent of the display clock.
            self.timer
                .arm(Duration::from_millis(USER_TIMER_MINIMUM.into()))
        }
    }

    pub(super) fn stop(&self) {
        self.delay.set(Duration::ZERO);
        self.paint_pending.set(false);
        self.timer.stop();
    }
}

#[cfg(test)]
mod cadence_tests;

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
        if !pulse.timer.fallback().get() {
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
        pulse.timer.fallback().set(true);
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
            pulse.timer.fallback().set(legacy);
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
                let kind = if pulse.timer.fallback().get() {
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

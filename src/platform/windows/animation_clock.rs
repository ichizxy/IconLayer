//! Finite, high-resolution frame scheduling. No timer/thread exists while idle.
use crate::{application::AppResult, domain::preferences::FrameRate};
use std::{
    ptr::null,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};

pub(super) const FRAME_READY: u32 = WM_APP + 20;

struct Handle(HANDLE);
// SAFETY: these unnamed kernel event/timer handles are thread-safe. Ownership is
// shared via Arc only for the stop event; CloseHandle runs after the last owner.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub(super) struct AnimationClock {
    stop: Arc<Handle>,
    pending: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    epoch: usize,
    pub high_resolution: bool,
}
impl AnimationClock {
    /// UI owner must drop this before destroying the destination window. Drop
    /// signals and joins a worker that only waits or posts, never calls the UI.
    pub fn start(window: HWND, epoch: usize, rate: FrameRate) -> AppResult<Self> {
        unsafe {
            let mut timer = CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            let high_resolution = !timer.is_null();
            if timer.is_null() && GetLastError() == ERROR_INVALID_PARAMETER {
                // Windows 10 before 1803: retain functionality, report degraded
                // timing in diagnostics rather than promising the chosen rate.
                timer = CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS);
            }
            if timer.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let timer = Handle(timer);
            let stop = CreateEventW(null(), 1, 0, null());
            if stop.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let stop = Arc::new(Handle(stop));
            let pending = Arc::new(AtomicBool::new(false));
            let worker_stop = stop.clone();
            let worker_pending = pending.clone();
            let destination = window as usize;
            let period = Duration::from_secs_f64(1.0 / f64::from(rate.fps()));
            let worker = thread::Builder::new()
                .name("animation-clock".into())
                .spawn(move || {
                    // Access through methods/borrows keeps handles captured as their
                    // Send wrappers, not as detached raw pointer fields.
                    schedule(
                        &timer,
                        &worker_stop,
                        destination,
                        epoch,
                        period,
                        &worker_pending,
                    );
                })?;
            Ok(Self {
                stop,
                pending,
                worker: Some(worker),
                epoch,
                high_resolution,
            })
        }
    }
    pub fn accepts(&self, epoch: usize) -> bool {
        self.epoch == epoch
    }
    /// Acknowledge after rendering, keeping at most one unconsumed frame queued.
    pub fn acknowledge(&self) {
        self.pending.store(false, Ordering::Release);
    }
}
fn schedule(
    timer: &Handle,
    stop: &Handle,
    destination: usize,
    epoch: usize,
    period: Duration,
    pending: &AtomicBool,
) {
    let handles = [stop.0, timer.0];
    let mut next = Instant::now() + period;
    loop {
        // Relative 100ns ticks avoid wall-clock changes; monotonic deadlines
        // preserve 90/120Hz precision without integer-ms period rounding/drift.
        let due =
            -((next.saturating_duration_since(Instant::now()).as_nanos() / 100).max(1) as i64);
        unsafe {
            if SetWaitableTimerEx(
                timer.0,
                &due,
                0,
                None,
                std::ptr::null(),
                std::ptr::null(),
                0,
            ) == 0
            {
                PostMessageW(destination as HWND, FRAME_READY, epoch, 1);
                break;
            }
            let result = WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE);
            if result == WAIT_OBJECT_0 {
                break;
            }
            if result != WAIT_OBJECT_0 + 1 {
                PostMessageW(destination as HWND, FRAME_READY, epoch, 1);
                break;
            }
            if !pending.swap(true, Ordering::AcqRel)
                && PostMessageW(destination as HWND, FRAME_READY, epoch, 0) == 0
            {
                break;
            }
        }
        next += period;
        let now = Instant::now();
        if next <= now {
            // Missed frames are skipped; never burst old frames after a stall.
            let skipped = (now.duration_since(next).as_nanos() / period.as_nanos() + 1) as u32;
            next += period * skipped;
        }
    }
    unsafe {
        CancelWaitableTimer(timer.0);
    }
}
impl Drop for AnimationClock {
    fn drop(&mut self) {
        unsafe {
            SetEvent(self.stop.0);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

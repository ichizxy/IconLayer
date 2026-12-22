//! Bounded COM-aware joins. Cancel work and release model borrows first:
//! the waiting STA may re-enter the window even during teardown.
use crate::AppResult;
use std::{
    os::windows::io::AsRawHandle,
    sync::OnceLock,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::HANDLE, System::Com::CoWaitForMultipleHandles};

const EXIT_GRACE: Duration = Duration::from_secs(3);

// One CLI suite per process. Both the owner and its image STA emit stages.
static TRACE_AREA: OnceLock<&'static str> = OnceLock::new();

pub(crate) fn trace(area: &'static str) {
    let _ = TRACE_AREA.set(area);
}

pub(crate) fn stage(stage: &str) {
    if let Some(key) = TRACE_AREA.get() {
        println!(r#"{{"{key}":"teardown","stage":"{stage}"}}"#);
        let _ = std::io::Write::flush(&mut std::io::stdout());
    }
}

fn remaining_ms(elapsed: Duration) -> u32 {
    EXIT_GRACE.saturating_sub(elapsed).as_millis() as u32
}

pub(crate) struct Shutdown {
    wait_error: &'static str,
    panic_error: &'static str,
}

pub(crate) const IMAGES: Shutdown = Shutdown {
    wait_error: "图像线程未及时退出",
    panic_error: "图像线程异常退出",
};

pub(crate) const CATALOG: Shutdown = Shutdown {
    wait_error: "目录读取线程未及时退出",
    panic_error: "目录读取线程异常",
};

impl Shutdown {
    pub(crate) fn finish(&self, worker: JoinHandle<()>) -> AppResult<()> {
        self.join(worker, Duration::ZERO)
    }

    /// All current and superseded readers share one deadline.
    pub(crate) fn finish_all<T>(
        &self,
        workers: impl IntoIterator<Item = JoinHandle<T>>,
    ) -> AppResult<()> {
        let start = Instant::now();
        for worker in workers {
            self.join(worker, start.elapsed())?;
        }
        Ok(())
    }

    fn join<T>(&self, worker: JoinHandle<T>, elapsed: Duration) -> AppResult<()> {
        self.wait(&worker, elapsed)?;
        // Read results, including stale I/O errors, no longer belong to a window.
        worker.join().map(drop).map_err(|_| self.panic_error.into())
    }

    fn wait<T>(&self, worker: &JoinHandle<T>, elapsed: Duration) -> AppResult<()> {
        let handle = HANDLE(worker.as_raw_handle());
        // The JoinHandle keeps this handle alive through the COM wait.
        unsafe { CoWaitForMultipleHandles(0, remaining_ms(elapsed), &[handle]) }
            .map(|_| ())
            .map_err(|_| self.wait_error.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::menus::private;
    use std::{sync::mpsc, thread};

    #[test]
    fn remaining_budget_never_restarts_or_wraps() {
        assert_eq!(remaining_ms(Duration::ZERO), 3000);
        assert_eq!(remaining_ms(Duration::from_millis(1750)), 1250);
        assert_eq!(remaining_ms(Duration::from_millis(3000)), 0);
        assert_eq!(remaining_ms(Duration::MAX), 0);
    }

    #[test]
    fn expired_com_wait_reports_the_service_without_blocking_on_join() -> AppResult<()> {
        private(|| {
            let (release, held) = mpsc::channel();
            let task = thread::spawn(move || held.recv_timeout(Duration::from_secs(2)));
            let image = IMAGES.wait(&task, EXIT_GRACE);
            let scan = CATALOG.wait(&task, EXIT_GRACE);
            let _ = release.send(());
            task.join().unwrap().unwrap();
            assert_eq!(image.unwrap_err(), "图像线程未及时退出");
            assert_eq!(scan.unwrap_err(), "目录读取线程未及时退出");
            Ok(())
        })
    }

    #[test]
    fn joins_ignore_obsolete_read_errors_but_surface_worker_panics() -> AppResult<()> {
        private(|| {
            crate::shell::finish_images(thread::spawn(|| ()))?;
            CATALOG.finish_all([thread::spawn(|| Err("obsolete")), thread::spawn(|| Ok(()))])?;
            let image = crate::shell::finish_images(thread::spawn(|| panic!("image")));
            let scan =
                CATALOG.finish_all([thread::spawn(|| ()), thread::spawn(|| panic!("reader"))]);
            assert_eq!(image.unwrap_err(), "图像线程异常退出");
            assert_eq!(scan.unwrap_err(), "目录读取线程异常");
            Ok(())
        })
    }
}

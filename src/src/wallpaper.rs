//! One producer and a latest-value mailbox per consumer. The worker never
//! sends pointers to the HWND, waits for a reply, or borrows the UI model.
mod capture;
mod source;
#[cfg(test)]
pub(crate) mod tests;

use crate::{model::Rect, render::Wallpaper};
use desktop_core::supervision::Recovery;
use std::{
    io,
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};
use ui_core::delivery::{Backoff, Mailbox, Request};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::{
        HiDpi::*,
        WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub(crate) const READY: u32 = WM_APP + 0x5a7;

// Only the producer thread touches the callback. Keep the original source
// across retries, including isolated feeds that must never discover a desktop.
type Stream = Arc<Mutex<dyn Fn(&Link, Request) -> bool + Send>>;

#[derive(Default)]
struct Slot {
    mailbox: Mailbox<Arc<Wallpaper>>,
    worker: Option<thread::JoinHandle<()>>,
    stream: Option<Stream>,
    recovery: Recovery,
}

struct Link {
    hwnd: usize,
    slot: Mutex<Slot>,
}

impl Link {
    fn post(&self) -> bool {
        unsafe { PostMessageW(Some(HWND(self.hwnd as _)), READY, WPARAM(0), LPARAM(0)) }.is_ok()
    }

    fn cancelled(&self, request: Request) -> bool {
        let mut s = self.slot.lock().unwrap();
        s.mailbox.cancelled(request, Instant::now())
    }

    fn publish(&self, request: Request, frame: Option<Arc<Wallpaper>>) {
        let mut s = self.slot.lock().unwrap();
        if frame.is_some() && s.mailbox.request() == Some(request) {
            s.recovery.healthy();
        }
        s.mailbox
            .publish(request, frame, Instant::now(), || self.post());
    }

    fn spawn(link: Arc<Self>, stream: Stream) -> io::Result<thread::JoinHandle<()>> {
        thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || link.run(stream))
    }

    fn run(&self, stream: Stream) {
        let pmv2 = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        };
        if !pmv2 {
            eprintln!("service=wallpaper error=dpi-context");
            return;
        }
        let stream = stream.lock().unwrap_or_else(|err| err.into_inner());
        let mut s = self.slot.lock().unwrap();
        while let Some(request) = s.mailbox.request() {
            let mut backoff = Backoff::default();
            while s.mailbox.request() == Some(request) {
                drop(s); // never hold the mailbox across discovery, capture or convolution
                let had_frame = stream(self, request);
                if had_frame {
                    self.publish(request, None);
                }
                if !self.cancelled(request) {
                    thread::park_timeout(backoff.delay(had_frame));
                }
                s = self.slot.lock().unwrap();
            }
        }
        s.stream = None;
        s.worker = None;
    }
}

pub(crate) struct Feed(Arc<Link>);

impl Feed {
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self(Arc::new(Link {
            hwnd: hwnd.0 as usize,
            slot: Mutex::default(),
        }))
    }

    pub(crate) fn active(&self) -> bool {
        self.0.slot.lock().unwrap().mailbox.request().is_some()
    }

    /// Only pass bounds after checking user consent and the target canvas.
    /// A change of request retires the old texture, even on a rapid off/on.
    pub(crate) fn sync(&self, bounds: Option<Rect>) -> bool {
        self.configure(bounds, stream)
    }

    fn configure(
        &self,
        bounds: Option<Rect>,
        stream: impl Fn(&Link, Request) -> bool + Send + 'static,
    ) -> bool {
        self.configure_with(bounds, stream, Link::spawn)
    }

    fn configure_with(
        &self,
        bounds: Option<Rect>,
        stream: impl Fn(&Link, Request) -> bool + Send + 'static,
        spawn: impl FnOnce(Arc<Link>, Stream) -> io::Result<thread::JoinHandle<()>>,
    ) -> bool {
        let mut s = self.0.slot.lock().unwrap();
        if !s.mailbox.sync(bounds) {
            return false;
        }
        if bounds.is_none() {
            s.recovery = Recovery::default();
            if s.worker.is_none() {
                s.stream = None;
            }
        }
        if let Some(worker) = &s.worker {
            worker.thread().unpark();
        } else if bounds.is_some() {
            s.stream = Some(Arc::new(Mutex::new(stream)));
            self.start(&mut s, Instant::now(), spawn);
        }
        true
    }

    fn start(
        &self,
        s: &mut Slot,
        now: Instant,
        spawn: impl FnOnce(Arc<Link>, Stream) -> io::Result<thread::JoinHandle<()>>,
    ) {
        if s.mailbox.request().is_some()
            && s.worker.is_none()
            && s.recovery.ready(now)
            && let Some(stream) = &s.stream
        {
            match spawn(self.0.clone(), stream.clone()) {
                Ok(worker) => s.worker = Some(worker),
                Err(error) => {
                    let delay = s.recovery.failed(now);
                    eprintln!("service=wallpaper error=spawn retry={delay:?} cause={error}");
                }
            }
        }
    }

    pub(crate) fn defer(&self) -> bool {
        self.0.slot.lock().unwrap().mailbox.defer()
    }

    pub(crate) fn resume(&self) -> bool {
        self.0.slot.lock().unwrap().mailbox.resume()
    }

    pub(crate) fn take(&self, available: bool) -> Option<Option<Arc<Wallpaper>>> {
        self.0.slot.lock().unwrap().mailbox.take(available)
    }

    pub(crate) fn painted(&self) {
        let mut s = self.0.slot.lock().unwrap();
        s.mailbox.painted(|| self.0.post());
    }

    pub(crate) fn retry(&self) {
        self.retry_at(Instant::now());
    }

    fn retry_at(&self, now: Instant) {
        let mut s = self.0.slot.lock().unwrap();
        // A stalled producer can still be inside a blocking capture. Only
        // a confirmed exit permits another thread to take over the stream.
        if s.worker
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            s.worker = None;
            if s.mailbox.request().is_some() {
                s.mailbox.disconnected(|| self.0.post());
                let delay = s.recovery.failed(now);
                eprintln!("service=wallpaper error=worker-exit retry={delay:?}");
            } else {
                s.stream = None;
            }
            return;
        }
        s.mailbox.retry(now, || self.0.post());
        self.start(&mut s, now, Link::spawn);
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.sync(None);
    }
}

fn matches(bounds: Rect, r: RECT) -> bool {
    (bounds.left, bounds.top, bounds.right, bounds.bottom) == (r.left, r.top, r.right, r.bottom)
}

fn stream(link: &Link, request: Request) -> bool {
    let cancelled = || link.cancelled(request);
    if cancelled() {
        return false;
    }
    let Some(source) = source::select().filter(|source| matches(request.bounds, source.bounds()))
    else {
        return false;
    };
    let mut last = None;
    let _ = capture::stream(&source, cancelled, |frame| {
        offer(link, request, &mut last, frame)
    });
    last.is_some()
}

fn offer(link: &Link, request: Request, last: &mut Option<Vec<u32>>, frame: capture::Frame) {
    if link.cancelled(request) {
        return;
    }
    let b = request.bounds;
    if ui_core::budget::DESKTOP.capture_grid(b) != Some((frame.width, frame.height))
        || frame.pixels.len() != frame.width * frame.height
    {
        if last.take().is_some() {
            link.publish(request, None);
        }
        return;
    }
    // Compare before convolution: a paused provider can still send events.
    if last.as_ref() == Some(&frame.pixels) {
        return;
    }
    let raw = frame.pixels.clone();
    let next = Wallpaper::new(b, frame.width, frame.height, frame.pixels).map(Arc::new);
    if next.is_some() || last.is_some() {
        *last = next.as_ref().map(|_| raw);
        link.publish(request, next);
    }
}

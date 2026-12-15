//! One producer and a latest-value mailbox per consumer. The worker never
//! sends pointers to the HWND, waits for a reply, or borrows the UI model.
mod capture;
mod source;
#[cfg(test)]
pub(crate) mod tests;

use crate::{model::Rect, render::Wallpaper};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::{
        HiDpi::*,
        WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub(crate) const READY: u32 = WM_APP + 0x5a7;
const STALLED: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Request {
    generation: u64,
    bounds: Rect,
}

#[derive(Default, PartialEq)]
enum Delivery {
    #[default]
    Idle,
    Posted,
    Deferred,
    Painting,
}

#[derive(Default)]
struct Slot {
    generation: u64,
    request: Option<Request>,
    worker: Option<thread::Thread>,
    // Only arm after offering a texture. A healthy paused stream still
    // checks cancellation, while discovery and backoff have nothing to age.
    heartbeat: Option<Instant>,
    // Some(None) explicitly withdraws a previously offered texture.
    pending: Option<Option<Arc<Wallpaper>>>,
    delivery: Delivery,
}

impl Slot {
    fn retarget(&mut self, bounds: Option<Rect>) {
        self.generation = self.generation.wrapping_add(1);
        self.request = bounds.map(|bounds| Request {
            generation: self.generation,
            bounds,
        });
        self.heartbeat = None;
        self.pending = None;
    }
}

struct Link {
    hwnd: usize,
    slot: Mutex<Slot>,
}

impl Link {
    fn notify(&self, s: &mut Slot) {
        // Loss must interrupt a deferred texture, even if the clock stopped.
        if s.delivery == Delivery::Deferred && matches!(s.pending, Some(None)) {
            s.delivery = Delivery::Idle;
        }
        if s.delivery == Delivery::Idle
            && s.pending.is_some()
            && unsafe { PostMessageW(Some(HWND(self.hwnd as _)), READY, WPARAM(0), LPARAM(0)) }
                .is_ok()
        {
            s.delivery = Delivery::Posted;
        }
    }

    fn cancelled(&self, request: Request) -> bool {
        let mut s = self.slot.lock().unwrap();
        if s.request != Some(request) {
            return true;
        }
        if s.heartbeat.is_some() {
            s.heartbeat = Some(Instant::now());
        }
        false
    }

    fn publish(&self, request: Request, frame: Option<Arc<Wallpaper>>) {
        let mut s = self.slot.lock().unwrap();
        if s.request == Some(request) {
            s.heartbeat = frame.as_ref().map(|_| Instant::now());
            s.pending = Some(frame);
            self.notify(&mut s);
        }
    }

    fn run(&self, stream: impl Fn(&Self, Request) -> bool) {
        let pmv2 = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            AreDpiAwarenessContextsEqual(
                GetThreadDpiAwarenessContext(),
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            )
            .as_bool()
        };
        let mut s = self.slot.lock().unwrap();
        while let Some(request) = s.request.filter(|_| pmv2) {
            let mut delay = Duration::from_secs(1);
            while s.request == Some(request) {
                drop(s); // never hold the mailbox across discovery, capture or convolution
                if stream(self, request) {
                    self.publish(request, None);
                    delay = Duration::from_secs(1);
                }
                if !self.cancelled(request) {
                    thread::park_timeout(delay);
                }
                s = self.slot.lock().unwrap();
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        }
        s.request = None;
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
        self.0.slot.lock().unwrap().request.is_some()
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
        let mut s = self.0.slot.lock().unwrap();
        if s.request.map(|r| r.bounds) == bounds {
            return false;
        }
        s.retarget(bounds);
        // An already posted wake is only a doorbell: it may drain *current*
        // data, but can never resurrect a retired texture or stack more wakes.
        if matches!(s.delivery, Delivery::Painting | Delivery::Deferred) {
            s.delivery = Delivery::Idle;
        }
        if let Some(worker) = &s.worker {
            worker.unpark();
        } else if bounds.is_some() {
            let link = self.0.clone();
            s.worker = thread::Builder::new()
                .name("wallpaper".into())
                .spawn(move || link.run(stream))
                .ok()
                .map(|join| join.thread().clone());
            if s.worker.is_none() {
                s.request = None;
            }
        }
        true
    }

    /// Keep the latest texture in the mailbox until the next motion sample.
    /// A withdrawal is never deferred and retargeting drops the pending value.
    pub(crate) fn defer(&self) -> bool {
        let mut s = self.0.slot.lock().unwrap();
        if s.delivery == Delivery::Posted && matches!(s.pending, Some(Some(_))) {
            s.delivery = Delivery::Deferred;
            return true;
        }
        false
    }

    pub(crate) fn resume(&self) -> bool {
        let mut s = self.0.slot.lock().unwrap();
        if s.delivery != Delivery::Deferred {
            return false;
        }
        s.delivery = Delivery::Posted;
        true
    }

    /// A nested pump may encounter an already borrowed model. Keep the last
    /// value in that case; housekeeping retries if no further frames arrive.
    pub(crate) fn take(&self, available: bool) -> Option<Option<Arc<Wallpaper>>> {
        let mut s = self.0.slot.lock().unwrap();
        if s.delivery != Delivery::Posted {
            return None;
        }
        if !available || s.pending.is_none() {
            s.delivery = Delivery::Idle;
            return None;
        }
        s.delivery = Delivery::Painting;
        s.pending.take()
    }

    pub(crate) fn painted(&self) {
        let mut s = self.0.slot.lock().unwrap();
        if s.delivery == Delivery::Painting {
            s.delivery = Delivery::Idle;
            self.0.notify(&mut s);
        }
    }

    pub(crate) fn retry(&self) {
        self.retry_at(Instant::now());
    }

    fn retry_at(&self, now: Instant) {
        let mut s = self.0.slot.lock().unwrap();
        if let Some(request) = s.request
            && s.heartbeat
                .is_some_and(|last| now.duration_since(last) >= STALLED)
        {
            // A synchronous print may never return. Withdraw once, then let
            // the same worker rediscover the source only if it does return.
            s.retarget(Some(request.bounds));
            s.pending = Some(None);
        }
        self.0.notify(&mut s);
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
    let w = (i64::from(b.right) - i64::from(b.left)) / 8;
    let h = (i64::from(b.bottom) - i64::from(b.top)) / 8;
    if (w, h) != (frame.width as i64, frame.height as i64)
        || frame.pixels.len() != frame.width.saturating_mul(frame.height)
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

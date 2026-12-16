//! Latest-only texture delivery. The host authorizes bounds, serializes access
//! and supplies a nonblocking wake operation that returns true on success.
use crate::Rect;
use std::time::{Duration, Instant};

pub const STALLED: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    generation: u64,
    pub bounds: Rect,
}

#[derive(Default, PartialEq)]
enum Delivery {
    #[default]
    Idle,
    Posted,
    Deferred,
    Painting,
}

/// Frames are moved, never cloned. A pending `Some(None)` withdraws the
/// displayed frame; an empty slot alone does not invalidate it.
pub struct Mailbox<T> {
    generation: u64,
    request: Option<Request>,
    heartbeat: Option<Instant>,
    pending: Option<Option<T>>,
    delivery: Delivery,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self {
            generation: 0,
            request: None,
            heartbeat: None,
            pending: None,
            delivery: Delivery::Idle,
        }
    }
}

impl<T> Mailbox<T> {
    pub fn request(&self) -> Option<Request> {
        self.request
    }

    fn retarget(&mut self, bounds: Option<Rect>) {
        self.generation = self.generation.wrapping_add(1);
        self.request = bounds.map(|bounds| Request {
            generation: self.generation,
            bounds,
        });
        self.heartbeat = None;
        self.pending = None;
    }

    /// On change the host retires its retained frame and signals the producer.
    /// A queued wake may drain new data but cannot resurrect the old frame.
    pub fn sync(&mut self, bounds: Option<Rect>) -> bool {
        if self.request.map(|r| r.bounds) == bounds {
            return false;
        }
        self.retarget(bounds);
        if matches!(self.delivery, Delivery::Painting | Delivery::Deferred) {
            self.delivery = Delivery::Idle;
        }
        true
    }

    /// A paused producer still checks in. Discovery and backoff have no
    /// texture to age, so only publication can start the watchdog.
    pub fn cancelled(&mut self, request: Request, now: Instant) -> bool {
        if self.request != Some(request) {
            return true;
        }
        if self.heartbeat.is_some() {
            self.heartbeat = Some(now);
        }
        false
    }

    pub fn publish(
        &mut self,
        request: Request,
        frame: Option<T>,
        now: Instant,
        post: impl FnOnce() -> bool,
    ) {
        if self.request == Some(request) {
            self.heartbeat = frame.as_ref().map(|_| now);
            self.pending = Some(frame);
            self.notify(post);
        }
    }

    fn notify(&mut self, post: impl FnOnce() -> bool) {
        // Loss interrupts a deferred texture, even if the clock stopped.
        if self.delivery == Delivery::Deferred && matches!(self.pending, Some(None)) {
            self.delivery = Delivery::Idle;
        }
        if self.delivery == Delivery::Idle && self.pending.is_some() && post() {
            self.delivery = Delivery::Posted;
        }
    }

    /// Let a motion sample go first, without delaying a withdrawal.
    pub fn defer(&mut self) -> bool {
        if self.delivery == Delivery::Posted && matches!(self.pending, Some(Some(_))) {
            self.delivery = Delivery::Deferred;
            return true;
        }
        false
    }

    pub fn resume(&mut self) -> bool {
        if self.delivery != Delivery::Deferred {
            return false;
        }
        self.delivery = Delivery::Posted;
        true
    }

    /// Consume a wake. If the model is busy, keep the value for a later
    /// publication or retry rather than spinning in a nested message pump.
    pub fn take(&mut self, available: bool) -> Option<Option<T>> {
        if self.delivery != Delivery::Posted {
            return None;
        }
        if !available || self.pending.is_none() {
            self.delivery = Delivery::Idle;
            return None;
        }
        self.delivery = Delivery::Painting;
        self.pending.take()
    }

    pub fn painting(&self) -> bool {
        self.delivery == Delivery::Painting
    }

    /// Release backpressure once the host has finished with the taken frame.
    pub fn painted(&mut self, post: impl FnOnce() -> bool) {
        if self.painting() {
            self.delivery = Delivery::Idle;
            self.notify(post);
        }
    }

    pub fn retry(&mut self, now: Instant, post: impl FnOnce() -> bool) {
        if self
            .heartbeat
            .is_some_and(|last| now.duration_since(last) >= STALLED)
        {
            self.disconnected(post);
        } else {
            self.notify(post);
        }
    }

    /// Retire the producer, not the host's authorization. A replacement
    /// gets a new generation even at identical bounds. Respect a paint
    /// already in flight until the host releases it.
    pub fn disconnected(&mut self, post: impl FnOnce() -> bool) {
        if let Some(request) = self.request {
            self.retarget(Some(request.bounds));
            self.pending = Some(None);
            self.notify(post);
        }
    }
}

/// Discovery attempts for one request. Losing a working stream restarts
/// the short delay; repeated misses back off to the ceiling.
pub struct Backoff(Duration);

impl Default for Backoff {
    fn default() -> Self {
        Self(Duration::from_secs(1))
    }
}

impl Backoff {
    pub fn delay(&mut self, had_frame: bool) -> Duration {
        if had_frame {
            *self = Self::default();
        }
        let delay = self.0;
        self.0 = (delay * 2).min(Duration::from_secs(30));
        delay
    }
}

#[cfg(test)]
mod tests;

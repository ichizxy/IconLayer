//! One image queue per surface. The host owns pixels, generation checks,
//! transport and the monotonic clock. A key is (snapshot row, physical size).
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

pub type Key = (usize, i32);
pub const MAX_JOBS: usize = 256;
pub const IMAGE_BYTES: usize = 64 << 20;
pub const MAX_IMAGES: usize = 8192;
const RETRIES: [Duration; 2] = [Duration::from_millis(300), Duration::from_secs(2)];

/// Stored on the cached version, so retries follow a remap but never a
/// new file that happens to occupy the same row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reload {
    Idle,
    Now,
    Retry { at: Instant, step: usize },
}

pub enum Invalidation {
    Artwork,
    Refresh,
    Replace,
}

#[derive(Default)]
pub struct Schedule {
    pending: HashSet<Key>,
    visible: HashSet<Key>,
    queue_full: bool,
    waiting_for_slot: bool,
    next_retry: Option<Instant>,
}

pub struct Pressure {
    queue_full: bool,
    saturated: bool,
}

impl Schedule {
    pub fn invalidate(&mut self, reason: Invalidation) {
        self.pending.clear();
        // Editing artwork leaves unrelated versions and their wakeups intact.
        if !matches!(reason, Invalidation::Artwork) {
            self.queue_full = false;
            self.waiting_for_slot = false;
            self.next_retry = None;
        }
        if matches!(reason, Invalidation::Replace) {
            self.visible.clear();
        }
    }

    pub fn pending(&self) -> &HashSet<Key> {
        &self.pending
    }

    pub fn visible(&self) -> &HashSet<Key> {
        &self.visible
    }

    pub fn show(&mut self, keys: impl IntoIterator<Item = Key>) {
        // This frame will request all visible rows again.
        self.waiting_for_slot = false;
        self.visible.clear();
        self.visible.extend(keys);
    }

    pub fn at_capacity(&self, cached: usize) -> bool {
        cached + self.pending.len() >= MAX_IMAGES
    }

    /// Check before constructing a job. A cached refresh reuses its slot;
    /// even decoded results count as pending until the host accepts them.
    pub fn request(&mut self, key: Key, cached: usize, reload: Option<Reload>) -> bool {
        match reload {
            Some(Reload::Idle) => return false,
            Some(Reload::Retry { at, .. }) => {
                // The row may have become visible again after its deadline.
                if self.visible.contains(&key) && !self.pending.contains(&key) {
                    self.wake_at(at);
                }
                return false;
            }
            Some(Reload::Now) | None => {}
        }
        if self.pending.len() >= MAX_JOBS || self.pending.contains(&key) {
            return false;
        }
        if reload.is_none() && self.at_capacity(cached) {
            self.waiting_for_slot |= self.visible.contains(&key);
            return false;
        }
        true
    }

    /// Commit only successful sends, including retries from the image timer.
    pub fn submitted(&mut self, key: Key) {
        debug_assert!(self.pending.len() < MAX_JOBS && !self.pending.contains(&key));
        self.pending.insert(key);
    }

    /// Superseded jobs can still occupy the transport after invalidation.
    pub fn blocked(&mut self) {
        self.queue_full = true;
    }

    pub fn queue_full(&self) -> bool {
        self.queue_full
    }

    pub fn begin_poll(&mut self) -> Pressure {
        Pressure {
            queue_full: std::mem::take(&mut self.queue_full),
            saturated: self.pending.len() == MAX_JOBS,
        }
    }

    /// Call only after rejecting stale generations, including when discarding
    /// obsolete artwork for the current generation.
    pub fn finish(&mut self, key: Key) -> bool {
        self.pending.remove(&key)
    }

    /// A whole refresh batch may fail without changing a single pixel. Ask
    /// for another visible batch once the timer has dispatched due retries.
    pub fn needs_refill(&mut self, before: Pressure, cached: usize) -> bool {
        let room = self.pending.len() < MAX_JOBS;
        // A refresh reserves capacity while in flight but may retain the
        // same cache slot. Wake a blocked frame once, only after it can fit.
        if room && self.waiting_for_slot && !self.at_capacity(cached) {
            self.waiting_for_slot = false;
            return true;
        }
        before.queue_full || (before.saturated && room)
    }

    pub fn next_retry(&self) -> Option<Instant> {
        self.next_retry
    }

    fn wake_at(&mut self, at: Instant) {
        self.next_retry = Some(self.next_retry.map_or(at, |next| next.min(at)));
    }

    /// Only for missing pixels. The host retains successful artwork and
    /// refreshes occupancy-dependent images through their own watcher.
    pub fn missed(&mut self, now: Instant, previous: Option<Reload>) -> Reload {
        let step = match previous {
            Some(Reload::Retry { step, .. }) => step + 1,
            _ => 0,
        };
        let Some(delay) = RETRIES.get(step) else {
            return Reload::Idle;
        };
        let at = now + *delay;
        self.wake_at(at);
        Reload::Retry { at, step }
    }

    /// The caller supplies the cache lazily, once per unique key. Most
    /// timer ticks need no cache scan, and a full queue costs no deadline.
    pub fn retries(
        &mut self,
        now: Instant,
        entries: impl Iterator<Item = (Key, Reload)>,
    ) -> Vec<Key> {
        let mut due = Vec::new();
        if self.next_retry.is_none_or(|at| at > now) || self.pending.len() >= MAX_JOBS {
            return due;
        }
        self.next_retry = None;
        for (key, reload) in entries {
            if let Reload::Retry { at, .. } = reload
                && self.visible.contains(&key)
                && !self.pending.contains(&key)
            {
                if at <= now && due.len() < MAX_JOBS - self.pending.len() {
                    due.push(key);
                } else {
                    self.wake_at(at);
                }
            }
        }
        due
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Placement {
    Install { bytes: usize },
    Keep,
    Fallback,
}

/// Re-evaluate after reclaiming hidden entries if the first result isn't
/// Install. An existing fallback is a real slot even though it costs zero.
pub fn placement(used: usize, previous: Option<usize>, incoming: usize) -> Placement {
    let retained = used - previous.unwrap_or(0);
    if let Some(bytes) = retained.checked_add(incoming).filter(|&n| n <= IMAGE_BYTES) {
        Placement::Install { bytes }
    } else if previous.is_some() {
        Placement::Keep
    } else {
        Placement::Fallback
    }
}

#[cfg(test)]
mod tests;

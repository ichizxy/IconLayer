//! Directory refresh arbitration. Time is monotonic elapsed time since the
//! initial listing. The host owns workers, the watcher and all catalog data.
use core::time::Duration;

/// Per-listing bounds. The host still decides when to poll and owns every reader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub coalesce: Duration,
    /// Also bounds the fast path for recent Shell-only hints.
    pub retry: Duration,
    pub sweep: Duration,
    /// Automatic reads, including superseded workers still inside the OS.
    pub max_readers: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            coalesce: Duration::from_millis(150),
            retry: Duration::from_millis(900),
            // Start-to-start, leaving two ticks and a thumbnail update within
            // the external-link synchronization budget of 3250 ms.
            sweep: Duration::from_millis(2850),
            max_readers: 2, // One replacement while a superseded read is stuck.
        }
    }
}

/// Later notifications can strengthen a batch, never postpone or weaken it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Hint {
    Shell,
    Changed,
    Refresh,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Poll,
    /// Verify a command's disk effects without reloading appearance settings.
    Check,
    Refresh,
}

#[derive(Clone, Copy)]
pub struct Snapshot {
    pub now: Duration,
    pub revision: u64,
    pub generation: u64,
    pub blocked: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Readers {
    /// None if idle, otherwise whether the active worker can be joined.
    pub finished: Option<bool>,
    /// Superseded workers that still occupy a slot.
    pub retiring: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Wait,
    Collect,
    Start(Ticket),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Automatic { recent_hint: bool },
    Retry,
    Check,
    Refresh,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Ticket {
    pub kind: Kind,
    pub scheduled: bool,
    started: Duration,
    revision: u64,
    generation: u64,
}

impl Ticket {
    pub fn forced(&self) -> bool {
        matches!(self.kind, Kind::Refresh | Kind::Check)
    }

    fn stale(&self, current: Snapshot) -> bool {
        self.revision != current.revision || self.generation != current.generation
    }
}

#[derive(Default)]
pub struct Policy {
    limits: Limits,
    last_scan: Duration,
    queued: Option<(Duration, Hint)>,
}

impl Policy {
    /// Allow a Shell hint to mature before the full retry, and retry an
    /// unhealthy source at least as often as a healthy one. Never disable reads.
    pub fn with_limits(limits: Limits) -> Option<Self> {
        if limits.coalesce.is_zero()
            || limits.coalesce >= limits.retry
            || limits.retry > limits.sweep
            || limits.max_readers == 0
        {
            return None;
        }
        Some(Self {
            limits,
            ..Self::default()
        })
    }

    pub fn schedule(&mut self, now: Duration, hint: Hint) {
        let (_, strength) = self.queued.get_or_insert((now, hint));
        *strength = (*strength).max(hint);
    }

    pub fn queued(&self) -> bool {
        self.queued.is_some()
    }

    fn hint(&self) -> Option<Hint> {
        self.queued.map(|(_, hint)| hint)
    }

    pub fn due(&self, current: Snapshot, healthy: bool, readers: Readers) -> bool {
        if current.blocked {
            return false;
        }
        let refresh = self.hint() == Some(Hint::Refresh);
        if let Some(finished) = readers.finished {
            return refresh || finished;
        }
        let elapsed = |at| current.now.saturating_sub(at);
        let interval = if healthy {
            self.limits.sweep
        } else {
            self.limits.retry
        };
        let due = self
            .queued
            .is_some_and(|(at, _)| elapsed(at) >= self.limits.coalesce)
            || elapsed(self.last_scan) >= interval;
        due && (refresh || readers.retiring < self.limits.max_readers)
    }

    pub fn plan(
        &mut self,
        current: Snapshot,
        healthy: bool,
        readers: Readers,
        request: Request,
    ) -> Action {
        if current.blocked {
            self.defer(current.now, request == Request::Refresh);
            return Action::Wait;
        }
        if request == Request::Poll && !self.due(current, healthy, readers) {
            return Action::Wait;
        }
        let kind = if request == Request::Refresh || self.hint() == Some(Hint::Refresh) {
            Kind::Refresh
        } else if request == Request::Check {
            Kind::Check
        } else if readers.finished.is_some() {
            return Action::Collect;
        } else if healthy {
            Kind::Automatic {
                recent_hint: self.hint() == Some(Hint::Shell)
                    && current.now.saturating_sub(self.last_scan) < self.limits.retry,
            }
        } else {
            Kind::Retry
        };
        Action::Start(Ticket {
            kind,
            scheduled: self.queued(),
            started: current.now,
            revision: current.revision,
            generation: current.generation,
        })
    }

    /// Commit under the same borrow as plan, after a successful spawn or
    /// before synchronous I/O can dispatch messages. Spawn failure costs no hint.
    pub fn started(&mut self) {
        self.queued = None;
    }

    /// A newer hint queues another batch, but cannot starve this result.
    /// Call only for successful joins; errors belong to the host.
    pub fn completed(
        &mut self,
        ticket: &Ticket,
        current: Snapshot,
        healthy: bool,
        unchanged: bool,
    ) -> bool {
        // A retry is a full read precisely because the old listing or its
        // watcher is unhealthy. Only its installation can restore coverage.
        if (!healthy && ticket.kind != Kind::Retry) || ticket.stale(current) || current.blocked {
            self.schedule(current.now, Hint::Changed);
            return false;
        }
        if unchanged && matches!(ticket.kind, Kind::Automatic { recent_hint: false }) {
            self.last_scan = ticket.started;
        }
        true
    }

    /// Recheck after callbacks that can invalidate a read or acquire input.
    /// A rejected visual refresh must still reload preferences on retry.
    pub fn install(&mut self, ticket: Ticket, current: Snapshot) -> bool {
        if current.blocked || ticket.stale(current) {
            self.defer(current.now, ticket.kind == Kind::Refresh);
            return false;
        }
        self.last_scan = ticket.started;
        true
    }

    fn defer(&mut self, now: Duration, refresh: bool) {
        self.schedule(
            now,
            if refresh {
                Hint::Refresh
            } else {
                Hint::Changed
            },
        );
    }
}

#[cfg(test)]
mod tests;

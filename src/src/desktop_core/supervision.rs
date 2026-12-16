//! Restart gate for optional read-only services. The host owns demand and
//! the worker: a deadline never authorizes starting a second live session.
use std::time::{Duration, Instant};
use ui_core::delivery::Backoff;

#[derive(Default)]
pub struct Recovery {
    backoff: Backoff,
    retry_at: Option<Instant>,
}

impl Recovery {
    pub fn ready(&self, now: Instant) -> bool {
        self.retry_at.is_none_or(|at| now >= at)
    }

    /// Use the same capped delay as discovery. A successful spawn alone
    /// must not reset it: the replacement may fail before its first reply.
    pub fn failed(&mut self, now: Instant) -> Duration {
        let delay = self.backoff.delay(false);
        self.retry_at = Some(now + delay);
        delay
    }

    pub fn healthy(&mut self) {
        if self.retry_at.is_some() {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_useful_work_resets_the_restart_delay() {
        let mut now = Instant::now();
        let mut recovery = Recovery::default();
        assert!(recovery.ready(now));
        for seconds in [1, 2, 4, 8, 16, 30, 30] {
            let delay = recovery.failed(now);
            assert_eq!(delay, Duration::from_secs(seconds));
            now += delay;
            assert!(!recovery.ready(now - Duration::from_nanos(1)));
            assert!(recovery.ready(now));
        }
        recovery.healthy();
        assert_eq!(recovery.failed(now), Duration::from_secs(1));
    }
}

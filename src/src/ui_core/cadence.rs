//! Animation deadlines, independent of texture arrival or timer resolution.
use std::time::{Duration, Instant};

const RATE_RECHECK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
pub struct Cadence {
    pub period: Duration,
    pub due: Instant,
    /// A host can expire the rate cache early when display coverage changes.
    pub recheck: Instant,
}

impl Cadence {
    /// Query the host for a nonzero refresh rate on start and during long
    /// gestures. Small delays preserve phase; a stall starts a new interval
    /// without catch-up. Animations still receive real elapsed time.
    pub fn next(last: Option<Self>, now: Instant, hz: impl FnOnce() -> u32) -> Self {
        let (period, recheck) = match last {
            Some(c) if now < c.recheck => (c.period, c.recheck),
            _ => (
                Duration::from_secs_f64(1. / f64::from(hz())),
                now + RATE_RECHECK,
            ),
        };
        let anchor = last
            .filter(|c| c.period == period && now <= c.due + period / 2)
            .map_or(now, |c| c.due);
        Self {
            period,
            due: anchor + period,
            recheck,
        }
    }
}

#[test]
fn phase_tolerance_includes_exactly_half_an_interval() {
    let c = Cadence::next(None, Instant::now(), || 100);
    let edge = c.due + c.period / 2;
    let next = |now| Cadence::next(Some(c), now, || panic!("rate still cached"));
    assert_eq!(next(edge).due, c.due + c.period);
    let late = edge + Duration::from_nanos(1);
    assert_eq!(next(late).due, late + c.period);
}

#[test]
fn recheck_keeps_phase_only_for_the_same_rate() {
    let start = Instant::now();
    let mut c = Cadence::next(None, start, || 100);
    assert_eq!(c.recheck, start + Duration::from_secs(1));
    c.due = c.recheck - Duration::from_millis(1);
    let same = Cadence::next(Some(c), c.recheck, || 100);
    assert_eq!(same.due, c.due + c.period);
    let changed = Cadence::next(Some(c), c.recheck, || 200);
    assert_eq!(changed.due, c.recheck + c.period / 2);
}

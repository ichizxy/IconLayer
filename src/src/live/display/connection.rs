//! The guard has no message pump and cannot rely on the tray forwarding a
//! broadcast. Sample the calling process's own session in both observers.
use super::HANDOFF;
use std::{cell::Cell, time::Duration};
use windows::{
    Win32::{
        System::{
            RemoteDesktop::*, SystemInformation::GetTickCount64,
            WindowsProgramming::QueryUnbiasedInterruptTime,
        },
        UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS, SM_REMOTESESSION},
    },
    core::PWSTR,
};

#[derive(Clone, Copy, PartialEq)]
struct Route {
    remote: bool,
    console: bool,
    monitors: i32,
}

impl Route {
    fn current(session: Option<u32>) -> Self {
        Self {
            remote: unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0,
            // Detaching the console can precede both the RDP flag and
            // the first changed monitor. Ignore other users' switches.
            console: session == Some(unsafe { WTSGetActiveConsoleSessionId() }),
            // A dock can change the count before enumeration is coherent.
            monitors: unsafe { GetSystemMetrics(SM_CMONITORS) },
        }
    }
}

// The unbiased clock stops in sleep/hibernate. Reject a sample spanning a
// long preemption; a slow UI thread alone must never look like a wake.
pub(super) fn asleep_ms() -> Option<u64> {
    let mut awake = 0;
    unsafe {
        let before = GetTickCount64();
        if !QueryUnbiasedInterruptTime(&mut awake).as_bool() || GetTickCount64() - before > 64 {
            return None;
        }
        Some(before.saturating_sub(awake / 10_000))
    }
}

pub(super) struct Watch {
    session: Option<u32>,
    route: Cell<Route>,
    last_event: Cell<Option<i64>>,
}

impl Watch {
    pub(super) fn new() -> Self {
        let mut id = 0;
        let session = unsafe { ProcessIdToSessionId(std::process::id(), &mut id) }
            .ok()
            .map(|_| id);
        Self {
            session,
            route: Cell::new(Route::current(session)),
            last_event: Cell::new(recent_event()),
        }
    }

    pub(super) fn changed(&self, check_reconnect: bool) -> bool {
        let route = Route::current(self.session);
        let event = (check_reconnect && route == self.route.get())
            .then(recent_event)
            .flatten();
        self.observe(route, event)
    }

    fn observe(&self, route: Route, event: Option<i64>) -> bool {
        let reconnect = event.is_some_and(|t| self.last_event.replace(Some(t)) != Some(t));
        self.route.replace(route) != route || reconnect
    }
}

// A disconnect + reconnect between ticks can leave both route bits
// unchanged. Consult WTS only at setup and on an unexplained loss, never
// on every healthy heartbeat. Reject old timestamps and failed queries.
fn recent_event() -> Option<i64> {
    let (connected, disconnected, current) = session_times()?;
    recent(connected, disconnected, current)
}

fn session_times() -> Option<(i64, i64, i64)> {
    let mut ptr = PWSTR::null();
    let mut bytes = 0;
    unsafe {
        WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfo,
            &mut ptr,
            &mut bytes,
        )
        .ok()?;
        if ptr.is_null() {
            return None;
        }
        let event = (bytes as usize >= size_of::<WTSINFOW>()).then(|| {
            let info = ptr.0.cast::<WTSINFOW>().read_unaligned();
            (info.ConnectTime, info.DisconnectTime, info.CurrentTime)
        });
        WTSFreeMemory(ptr.0.cast());
        event
    }
}

fn recent(connect: i64, disconnect: i64, current: i64) -> Option<i64> {
    let event = connect.max(disconnect);
    let elapsed = u64::try_from(current.checked_sub(event)?).ok()?;
    (event > 0 && Duration::from_nanos(elapsed.saturating_mul(100)) < HANDOFF).then_some(event)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_windows_session_sample() {
        let watch = Watch::new();
        assert!(watch.session.is_some());
        println!(
            "session_id=available sleep_clock={} wts_times={}",
            asleep_ms().is_some(),
            session_times().is_some()
        );
    }

    #[test]
    fn connection_edges_not_a_permanent_remote_exemption() {
        let console = Route {
            remote: false,
            console: true,
            monitors: 1,
        };
        let detached = Route {
            remote: false,
            console: false,
            monitors: 1,
        };
        let rdp = Route {
            remote: true,
            console: false,
            monitors: 1,
        };
        let watch = Watch {
            session: None,
            route: Cell::new(console),
            last_event: Cell::new(None),
        };
        assert!(!watch.observe(console, None));
        assert!(watch.observe(
            Route {
                monitors: 2,
                ..console
            },
            None
        ));
        assert!(watch.observe(console, None));
        assert!(watch.observe(detached, None));
        assert!(watch.observe(rdp, Some(123)));
        assert!(!watch.observe(rdp, Some(123)));
        assert!(!watch.observe(rdp, None)); // WTS unavailable
        assert!(watch.observe(rdp, Some(456))); // same-protocol reconnect
        assert!(!watch.observe(rdp, Some(456)));
        assert!(watch.observe(console, None));
        assert!(!watch.observe(console, None));
        assert_eq!(recent(0, 0, 1), None);
        assert_eq!(recent(10, 20, 19), None);
        assert_eq!(recent(10, 20, 50_000_019), Some(20));
        assert_eq!(recent(20, 10, 50_000_020), None);
    }
}

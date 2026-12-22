use super::*;
use crate::session::heartbeat::{Scope::Interactive, Service, Service::*};
use core::time::Duration;

struct Fixture<'a> {
    gate: &'a Activity,
    acquired: Cell<bool>,
    paused: Cell<bool>,
    init: fn(&Self) -> Result<(), &'static str>,
    during_pause: fn(&Activity),
}

impl<'a> Fixture<'a> {
    fn new(gate: &'a Activity) -> Self {
        Self {
            gate,
            acquired: Cell::new(false),
            paused: Cell::new(false),
            init: |_| Ok(()),
            during_pause: |_| {},
        }
    }

    fn assert_stopped(&self) {
        assert!(self.gate.closed() && self.paused.get() && !self.acquired.get());
        self.gate.destroy(self);
        self.gate.resume(self, Pause::Hidden);
        assert!(!self.gate.initialize(self).unwrap());
        self.gate
            .heartbeat::<()>(Interactive, Duration::MAX, |_| panic!("late tick"))
            .unwrap();
    }
}

impl Host for Fixture<'_> {
    type Error = &'static str;

    fn initialize(&self) -> Result<(), Self::Error> {
        assert!(!self.acquired.replace(true));
        assert!(!self.gate.initialize(self)?);
        self.gate
            .heartbeat::<&str>(Interactive, Duration::MAX, |_| panic!("early tick"))?;
        (self.init)(self)
    }

    fn pause(&self) {
        assert!(!self.paused.replace(true));
        (self.during_pause)(self.gate);
    }

    fn resume(&self) {
        assert!(self.paused.replace(false));
    }

    fn destroy(&self) {
        assert!(self.gate.closed());
        assert!(self.acquired.replace(false));
        self.gate.destroy(self);
    }
}

fn assert_no_drain(gate: &Activity) {
    assert!(gate.closed());
    gate.heartbeat::<()>(Interactive, Duration::MAX, |service| {
        panic!("drain before initialization committed: {service:?}")
    })
    .unwrap();
}

#[test]
fn draining_inside_initialize_cannot_start_service_callbacks() {
    let gate = Activity::uninitialized();
    let host = Fixture {
        init: |host| {
            assert!(host.gate.ready());
            assert_eq!(
                host.gate.quiet(crate::session::Quiet::Display, || ()),
                Some(())
            );
            host.gate.drain(host);
            assert_no_drain(host.gate);
            Ok(())
        },
        ..Fixture::new(&gate)
    };
    assert_eq!(gate.initialize(&host), Ok(false));
    host.assert_stopped();
}

#[test]
fn failed_or_interrupted_start_rolls_back_once_and_never_restarts() {
    let gate = Activity::uninitialized();
    let host = Fixture {
        init: |_| Err("listener"),
        during_pause: assert_no_drain,
        ..Fixture::new(&gate)
    };
    assert_eq!(gate.initialize(&host), Err("listener"));
    host.assert_stopped();

    let gate = Activity::uninitialized();
    let host = Fixture {
        init: |host| {
            host.gate.close();
            assert_no_drain(host.gate);
            Ok(())
        },
        ..Fixture::new(&gate)
    };
    assert_eq!(gate.initialize(&host), Ok(false));
    host.assert_stopped();
}

#[test]
fn waiting_for_a_display_frame_keeps_observing_without_committing_stale_work() {
    let gate = Activity::uninitialized();
    let host = Fixture::new(&gate);
    assert!(gate.initialize(&host).unwrap());
    gate.clipboard_changed();
    let tick = |millis, expected: &[Service]| {
        let mut pending = expected.iter().copied();
        gate.heartbeat::<()>(Interactive, Duration::from_millis(millis), |service| {
            assert_eq!(pending.next(), Some(service));
            if service == Observe {
                match millis {
                    250 => gate.pause(&host, Pause::Display),
                    750 => gate.resume(&host, Pause::Display),
                    _ => {}
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(pending.next(), None);
    };
    tick(250, &[Observe]);
    tick(310, &[]);
    tick(500, &[Observe]);
    assert!(gate.display_pending() && host.paused.get());
    tick(
        750,
        &[Observe, RetryFrames, FinishPending, Clipboard, PollSources],
    );
    assert!(!gate.display_pending() && !host.paused.get());
}

#[test]
fn independent_pauses_keep_observation_and_offscreen_work_until_teardown() {
    let gate = Activity::uninitialized();
    let host = Fixture::new(&gate);
    assert!(gate.initialize(&host).unwrap());
    assert!(!gate.initialize(&host).unwrap());
    for (first, second) in [
        (Pause::Hidden, Pause::Display),
        (Pause::Display, Pause::Hidden),
    ] {
        gate.pause(&host, first);
        gate.pause(&host, first);
        gate.pause(&host, second);
        gate.resume(&host, first);
        assert!(host.paused.get() && gate.ready());
        gate.resume(&host, second);
        gate.resume(&host, second);
        assert!(!host.paused.get());
    }
    gate.pause(&host, Pause::Hidden);
    let mut expected = [Observe, RetryFrames, FinishPending, PollSources].into_iter();
    gate.heartbeat::<()>(Interactive, Duration::from_secs(1), |service| {
        assert_eq!(expected.next(), Some(service));
        Ok(())
    })
    .unwrap();
    assert!(expected.next().is_none());

    gate.drain(&host);
    gate.drain(&host);
    gate.resume(&host, Pause::Hidden);
    assert!(host.paused.get() && gate.closed());
    gate.heartbeat::<()>(Interactive, Duration::MAX, |service| {
        assert_eq!(service, RetryFrames);
        gate.destroy(&host); // PollSources is no longer allowed.
        Ok(())
    })
    .unwrap();
    host.assert_stopped();
}

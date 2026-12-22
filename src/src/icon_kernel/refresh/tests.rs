use super::*;

fn at(ms: u64) -> Snapshot {
    Snapshot {
        now: Duration::from_millis(ms),
        revision: 4,
        generation: 8,
        blocked: false,
    }
}

fn start(action: Action) -> Ticket {
    let Action::Start(ticket) = action else {
        panic!("expected a read, got {action:?}");
    };
    ticket
}

const IDLE: Readers = Readers {
    finished: None,
    retiring: 0,
};
const FULL: Kind = Kind::Automatic { recent_hint: false };

#[test]
fn custom_intervals_cover_shell_checks_retries_and_start_to_start_sweeps() {
    let mut p = Policy::with_limits(Limits {
        coalesce: Duration::from_millis(12),
        retry: Duration::from_millis(40),
        sweep: Duration::from_millis(100),
        ..Limits::default()
    })
    .unwrap();
    p.schedule(at(27).now, Hint::Shell);
    assert!(!p.due(at(38), true, IDLE));
    let fast = start(p.plan(at(39), true, IDLE, Request::Poll));
    assert_eq!(fast.kind, Kind::Automatic { recent_hint: true });
    // No spawn acknowledgement: the same batch must still be due.
    let full = start(p.plan(at(40), true, IDLE, Request::Poll));
    assert_eq!(full.kind, FULL);
    assert!(full.scheduled && !full.forced());
    p.started();
    assert!(p.completed(&full, at(55), true, false));
    assert!(p.install(full, at(60)));
    assert!(!p.due(at(79), false, IDLE));
    assert!(p.due(at(80), false, IDLE));
    assert!(!p.due(at(139), true, IDLE));
    assert!(p.due(at(140), true, IDLE));
}

#[test]
fn reader_capacity_is_local_and_never_blocks_synchronous_checks() {
    let policy = |max_readers| {
        Policy::with_limits(Limits {
            max_readers,
            ..Limits::default()
        })
        .unwrap()
    };
    let mut single = policy(1);
    let mut triple = policy(3);
    let one = Readers {
        retiring: 1,
        ..IDLE
    };
    let three = Readers {
        retiring: 3,
        ..IDLE
    };
    assert_eq!(
        single.plan(at(2850), true, one, Request::Poll),
        Action::Wait
    );
    assert_eq!(
        start(triple.plan(at(2850), true, one, Request::Poll)).kind,
        FULL
    );
    assert!(!triple.due(at(2850), true, three));
    assert_eq!(
        start(single.plan(at(2850), true, one, Request::Check)).kind,
        Kind::Check
    );
}

#[test]
fn reversed_time_does_not_expire_the_last_scan_or_a_queued_hint() {
    let mut p = Policy::default();
    let ticket = start(p.plan(at(3000), true, IDLE, Request::Poll));
    p.started();
    assert!(p.install(ticket, at(3050)));
    p.schedule(at(3100).now, Hint::Shell);
    assert!(!p.due(at(10), false, IDLE));
    assert!(!p.due(at(3050), true, IDLE));
    assert!(!p.due(at(3249), true, IDLE));
    assert!(p.due(at(3250), true, IDLE));
}

#[test]
fn invalid_limits_do_not_silently_fall_back_to_defaults() {
    let base = Limits::default();
    for limits in [
        Limits {
            coalesce: Duration::ZERO,
            ..base
        },
        Limits {
            retry: base.coalesce,
            ..base
        },
        Limits {
            sweep: base.retry - Duration::from_millis(1),
            ..base
        },
        Limits {
            max_readers: 0,
            ..base
        },
    ] {
        assert!(Policy::with_limits(limits).is_none());
    }
}

#[test]
fn healthy_sweeps_and_unhealthy_retries_count_from_start_not_completion() {
    let mut p = Policy::default();
    assert!(!p.due(at(899), false, IDLE));
    let retry = start(p.plan(at(900), false, IDLE, Request::Poll));
    assert_eq!(retry.kind, Kind::Retry);
    assert!(!retry.forced() && !retry.scheduled);
    p.started();
    assert!(p.completed(&retry, at(1099), false, false));
    assert!(p.install(retry, at(1100)));
    assert!(!p.due(at(1799), false, IDLE));
    assert!(p.due(at(1800), false, IDLE));
    assert!(!p.due(at(3749), true, IDLE));
    let auto = start(p.plan(at(3750), true, IDLE, Request::Poll));
    assert_eq!(auto.kind, FULL);
    assert!(!auto.scheduled);
    p.started();
    assert!(p.completed(&auto, at(4100), true, true));
    assert!(!p.due(at(6599), true, IDLE));
    assert!(p.due(at(6600), true, IDLE));
}

#[test]
fn coalescing_keeps_the_first_deadline_and_strongest_hint_until_spawn_succeeds() {
    let mut p = Policy::default();
    p.schedule(at(10).now, Hint::Shell);
    p.schedule(at(120).now, Hint::Changed);
    p.schedule(at(159).now, Hint::Shell);
    assert_eq!(p.plan(at(159), true, IDLE, Request::Poll), Action::Wait);
    let failed = start(p.plan(at(160), true, IDLE, Request::Poll));
    assert!(failed.scheduled);
    assert_eq!(failed.kind, FULL);
    // Failure before started() must leave the same batch due.
    let retry = start(p.plan(at(161), true, IDLE, Request::Poll));
    assert_eq!(retry.kind, FULL);
    assert!(retry.scheduled);
    p.started();
    assert!(!p.queued());
}

#[test]
fn recent_shell_only_negative_does_not_delay_the_next_full_sweep() {
    let mut p = Policy::default();
    p.schedule(at(749).now, Hint::Shell);
    let fast = start(p.plan(at(899), true, IDLE, Request::Poll));
    assert_eq!(fast.kind, Kind::Automatic { recent_hint: true });
    p.started();
    assert!(p.completed(&fast, at(935), true, true));
    assert!(p.due(at(2850), true, IDLE));

    let mut p = Policy::default();
    p.schedule(at(750).now, Hint::Shell);
    let normal = start(p.plan(at(900), true, IDLE, Request::Poll));
    assert_eq!(normal.kind, FULL);
}

#[test]
fn notifications_queue_the_next_batch_without_invalidating_a_worker() {
    let mut p = Policy::default();
    let first = start(p.plan(at(2850), true, IDLE, Request::Poll));
    p.started();
    p.schedule(at(2900).now, Hint::Changed);
    let busy = Readers {
        finished: Some(false),
        ..IDLE
    };
    let ready = Readers {
        finished: Some(true),
        ..IDLE
    };
    assert_eq!(p.plan(at(3100), true, busy, Request::Poll), Action::Wait);
    assert_eq!(
        p.plan(at(3100), true, ready, Request::Poll),
        Action::Collect
    );
    assert!(p.completed(&first, at(3100), true, false));
    assert!(p.install(first, at(3100)));
    assert!(p.due(at(3100), true, IDLE));
    assert!(start(p.plan(at(3100), true, IDLE, Request::Poll)).scheduled);
}

#[test]
fn stale_and_unhealthy_completions_queue_a_real_read_even_if_unchanged() {
    for (current, healthy) in [
        (
            Snapshot {
                generation: 9,
                ..at(200)
            },
            true,
        ),
        (
            Snapshot {
                revision: 5,
                ..at(200)
            },
            true,
        ),
        (at(200), false),
    ] {
        let mut p = Policy::default();
        p.schedule(at(0).now, Hint::Changed);
        let first = start(p.plan(at(150), true, IDLE, Request::Poll));
        p.started();
        p.schedule(at(180).now, Hint::Shell);
        assert!(!p.completed(&first, current, healthy, true));
        assert!(!p.due(at(329), healthy, IDLE));
        let next = start(p.plan(at(330), healthy, IDLE, Request::Poll));
        assert_eq!(next.kind, if healthy { FULL } else { Kind::Retry });
    }
}

#[test]
fn input_defers_f5_and_the_retry_can_preempt_a_running_worker() {
    let mut p = Policy::default();
    let busy = Readers {
        finished: Some(false),
        ..IDLE
    };
    let held = Snapshot {
        blocked: true,
        ..at(100)
    };
    assert_eq!(p.plan(held, true, busy, Request::Refresh), Action::Wait);
    assert!(!p.due(held, true, busy));
    p.schedule(at(101).now, Hint::Changed);
    assert!(p.due(at(101), true, busy));
    let refresh = start(p.plan(at(101), true, busy, Request::Poll));
    assert_eq!(refresh.kind, Kind::Refresh);
    assert!(refresh.forced() && refresh.scheduled);
}

#[test]
fn f5_and_post_command_checks_supersede_an_uncollected_result() {
    for finished in [false, true] {
        for (request, kind) in [
            (Request::Refresh, Kind::Refresh),
            (Request::Check, Kind::Check),
        ] {
            let mut p = Policy::default();
            let readers = Readers {
                finished: Some(finished),
                retiring: 1,
            };
            let ticket = start(p.plan(at(10), true, readers, request));
            assert_eq!(ticket.kind, kind);
            assert!(ticket.forced() && !ticket.scheduled);
        }
    }
}

#[test]
fn retired_workers_limit_only_background_reads() {
    let mut p = Policy::default();
    let one = Readers {
        retiring: 1,
        ..IDLE
    };
    let two = Readers {
        retiring: 2,
        ..IDLE
    };
    assert_eq!(p.plan(at(2850), true, two, Request::Poll), Action::Wait);
    assert_eq!(start(p.plan(at(2850), true, one, Request::Poll)).kind, FULL);
    assert_eq!(p.plan(at(2850), false, two, Request::Poll), Action::Wait);
    let retry = start(p.plan(at(2850), false, one, Request::Poll));
    assert_eq!(retry.kind, Kind::Retry);
    p.started();
    let mut stale = at(2870);
    stale.revision += 1;
    assert!(!p.completed(&retry, stale, false, false));
    assert!(p.queued());
    let mut p = Policy::default();
    p.schedule(at(20).now, Hint::Refresh);
    assert!(!p.due(at(169), true, two));
    assert_eq!(
        start(p.plan(at(170), true, two, Request::Poll)).kind,
        Kind::Refresh
    );
}

#[test]
fn reentrant_install_preserves_both_the_new_hint_and_the_original_f5() {
    for current in [
        Snapshot {
            blocked: true,
            ..at(100)
        },
        Snapshot {
            revision: 5,
            ..at(100)
        },
        Snapshot {
            generation: 9,
            ..at(100)
        },
    ] {
        let mut p = Policy::default();
        let ticket = start(p.plan(at(10), true, IDLE, Request::Refresh));
        p.started();
        p.schedule(at(50).now, Hint::Shell);
        assert!(!p.install(ticket, current));
        assert!(!p.due(at(199), true, IDLE));
        assert_eq!(
            start(p.plan(at(200), true, IDLE, Request::Poll)).kind,
            Kind::Refresh
        );
    }
}

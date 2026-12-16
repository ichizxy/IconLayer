use super::{Scope::*, Service::*, *};
use crate::session::Mode;

fn tick(
    activity: &Activity,
    scope: Scope,
    ms: u64,
    expected: &[Service],
    mut during: impl FnMut(Service),
) {
    let mut pending = expected.iter().copied();
    activity
        .heartbeat::<()>(scope, Duration::from_millis(ms), |service| {
            assert_eq!(pending.next(), Some(service));
            during(service);
            Ok(())
        })
        .unwrap();
    assert_eq!(pending.next(), None);
}

#[test]
fn supervised_views_throttle_observation_before_callbacks_but_not_image_delivery() {
    let activity = Activity::default();
    activity.clipboard_changed();
    tick(&activity, ObserveOnly, 249, &[], |_| {});
    tick(&activity, ObserveOnly, 250, &[Observe], |_| {
        tick(&activity, ObserveOnly, 251, &[], |_| {});
    });
    tick(&activity, ObserveAndImages, 499, &[ReviewImages], |_| {});
    tick(
        &activity,
        ObserveAndImages,
        500,
        &[Observe, ReviewImages],
        |_| {},
    );
    tick(&activity, ObserveAndImages, 750, &[Observe], |_| {
        activity.close()
    });
    tick(&activity, ObserveAndImages, 1000, &[], |_| {});
}

#[test]
fn modal_loops_service_background_work_but_display_submission_defers_even_observation() {
    for mode in [Mode::Menu, Mode::Drag, Mode::Rescan] {
        let activity = Activity::default();
        activity.perform::<()>(
            mode,
            || {
                activity.clipboard_changed();
                activity
                    .quiet(Quiet::Display, || {
                        tick(&activity, Interactive, 250, &[], |_| {});
                    })
                    .unwrap();
                tick(
                    &activity,
                    Interactive,
                    251,
                    &[Observe, RetryFrames, PollSources],
                    |_| {
                        assert!(activity.running(mode));
                    },
                );
                Ok(())
            },
            |_, _| unreachable!(),
        );
        tick(
            &activity,
            Interactive,
            300,
            &[RetryFrames, FinishPending, Clipboard, PollSources],
            |_| {},
        );
    }
}

#[test]
fn clipboard_rechecks_after_pending_work_and_preserves_reentrant_notifications() {
    let activity = Activity::default();
    let order = [RetryFrames, FinishPending, Clipboard, PollSources];
    tick(
        &activity,
        Interactive,
        60,
        &order,
        |service| match service {
            FinishPending => activity.clipboard_changed(),
            Clipboard => {
                assert!(activity.running(Mode::File));
                activity.clipboard_changed();
                activity.clipboard_changed();
                tick(
                    &activity,
                    Interactive,
                    120,
                    &[RetryFrames, PollSources],
                    |_| {},
                );
            }
            PollSources => assert!(activity.ready()),
            _ => {}
        },
    );
    tick(&activity, Interactive, 180, &order, |_| {});
    tick(
        &activity,
        Interactive,
        240,
        &[RetryFrames, FinishPending, PollSources],
        |_| {},
    );
}

#[test]
fn closing_in_the_idle_callback_skips_clipboard_but_still_polls_sources() {
    let activity = Activity::default();
    activity.clipboard_changed();
    tick(
        &activity,
        Interactive,
        60,
        &[RetryFrames, FinishPending, PollSources],
        |service| {
            if service == FinishPending {
                activity.close();
            }
        },
    );
}

#[test]
fn observation_and_save_errors_stop_the_tick_at_the_failing_callback() {
    let activity = Activity::default();
    activity.clipboard_changed();
    for failure in [Observe, FinishPending] {
        let result = activity.heartbeat(Interactive, Duration::from_millis(250), |service| {
            if service == failure {
                Err(service)
            } else {
                assert_eq!(service, RetryFrames);
                Ok(())
            }
        });
        assert_eq!(result, Err(failure));
    }
    tick(
        &activity,
        Interactive,
        300,
        &[RetryFrames, FinishPending, Clipboard, PollSources],
        |_| {},
    );
}

#[test]
fn custom_cadence_is_elapsed_time_and_reserves_the_slot_before_reentry() {
    let defaults = Policy::default();
    assert_eq!(
        (defaults.period_ms.get(), defaults.observation_ms.get()),
        (60, 250)
    );
    let policy = Policy {
        period_ms: NonZeroU32::new(25).unwrap(),
        observation_ms: NonZeroU32::new(110).unwrap(),
    };
    let activity = Activity::default();
    let observations = core::cell::Cell::new(0);
    for ms in [25, 109, 110, 219, 220, 1000] {
        let now = Duration::from_millis(ms);
        activity
            .heartbeat_with(policy, ObserveOnly, now, |service| {
                assert_eq!(service, Observe);
                observations.set(observations.get() + 1);
                activity.heartbeat_with::<()>(policy, ObserveOnly, now, |_| panic!("reentered"))
            })
            .unwrap();
    }
    assert_eq!(observations.get(), 3);
}

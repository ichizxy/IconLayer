use super::{Effect::*, Event::*, *};
use crate::{
    refresh::{Action, Kind, Limits, Policy, Readers, Request, Snapshot},
    session::{
        Mode,
        heartbeat::{Scope, Service},
    },
};
use core::time::Duration;

fn expect(activity: &Activity, event: Event<'_>, effects: &[Effect<'_>]) {
    let mut expected = effects.iter();
    event
        .dispatch::<()>(activity, |effect| {
            assert!(expected.next() == Some(&effect));
            Ok(())
        })
        .unwrap();
    assert!(expected.next().is_none());
}

#[test]
fn mixed_notifications_strengthen_one_batch_without_resetting_its_clock() {
    let activity = Activity::default();
    let mut policy = Policy::default();
    let due = Limits::default().coalesce;
    for (event, time) in [
        (ShellChanged, Duration::ZERO),
        (AppearanceChanged, due / 2),
        (DirectoryChanged, due),
    ] {
        event
            .dispatch::<()>(&activity, |effect| {
                match effect {
                    Schedule(hint) => policy.schedule(time, hint),
                    RefreshContrast | RecheckBackground => {}
                    _ => unreachable!(),
                }
                Ok(())
            })
            .unwrap();
    }
    let now = Snapshot {
        now: due,
        revision: 0,
        generation: 1,
        blocked: false,
    };
    let Action::Start(ticket) = policy.plan(now, true, Readers::default(), Request::Poll) else {
        panic!("lost the first deadline");
    };
    assert_eq!(ticket.kind, Kind::Refresh);
    policy.started();
    assert!(!policy.queued());
    expect(&activity, ShellChanged, &[Schedule(Hint::Shell)]);
    expect(&activity, DirectoryChanged, &[Schedule(Hint::Changed)]);
    expect(
        &activity,
        SettingsChanged,
        &[
            RefreshContrast,
            Schedule(Hint::Refresh),
            RecheckBackground,
            ApplySettings,
        ],
    );
}

#[test]
fn clipboard_posts_no_immediate_effect_and_reentrant_updates_wait_for_idle() {
    let activity = Activity::default();
    let notify = || expect(&activity, ClipboardChanged, &[]);
    let tick = |repeat| {
        let mut calls = 0;
        activity
            .heartbeat::<()>(Scope::Interactive, Duration::ZERO, |service| {
                if service == Service::Clipboard {
                    assert!(activity.running(Mode::File));
                    calls += 1;
                    if repeat {
                        notify();
                        notify();
                    }
                }
                Ok(())
            })
            .unwrap();
        calls
    };
    activity.perform::<()>(
        Mode::Menu,
        || {
            notify();
            assert_eq!(tick(false), 0);
            Ok(())
        },
        |_, _| unreachable!(),
    );
    assert_eq!(tick(true), 1);
    assert_eq!(tick(false), 1);
    assert_eq!(tick(false), 0);
}

#[test]
fn receipts_retain_identity_and_only_commits_retire_history() {
    let activity = Activity::default();
    let out = Outcome::done(1);
    let receipt = Some(&out);
    let finished = |rescan| FileFinished { rescan, receipt };
    expect(&activity, finished(Rescan::None), &[RefreshCut]);
    expect(
        &activity,
        FileFinished {
            rescan: Rescan::Check,
            receipt: None,
        },
        &[RefreshCut, CheckCatalog(None)],
    );
    let mut order = [ClearLayoutHistory, RefreshCut, CheckCatalog(receipt)].into_iter();
    let result = finished(Rescan::AfterChange).dispatch(&activity, |effect| {
        assert!(order.next() == Some(effect));
        if order.len() == 0 {
            Err("read")
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err("read"));
    finished(Rescan::AfterChange)
        .dispatch::<()>(&activity, |effect| {
            assert!(matches!(effect, ClearLayoutHistory | RefreshCut));
            activity.close();
            Ok(())
        })
        .unwrap();
    expect(
        &activity,
        finished(Rescan::AfterChange),
        &[ClearLayoutHistory, RefreshCut],
    );
    expect(&activity, SettingsChanged, &[]);
}

#[test]
fn remap_precedes_exposing_the_new_catalog_and_close_stops_delivery() {
    let activity = Activity::default();
    let generation = 7;
    let mapping = &[Some(1), None];
    let installed = || CatalogInstalled {
        generation,
        mapping,
    };
    expect(
        &activity,
        installed(),
        &[
            RemapAccess {
                generation,
                mapping,
            },
            ResetTyping,
            RedrawCatalog,
            SyncAccess,
        ],
    );
    installed()
        .dispatch::<()>(&activity, |effect| {
            assert!(matches!(effect, RemapAccess { .. }));
            activity.close();
            Ok(())
        })
        .unwrap();
    expect(&activity, installed(), &[]);
}

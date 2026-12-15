use super::*;
use Command::{Copy, Cut, Paste, Redo, Undo};
use ResultItem::{Aborted, Cancelled, Complete, Failed, Uncertain};

// Deliberately neither Default nor Clone. Only the host can issue a receipt.
struct Ticket {
    id: u8,
    kind: Command,
    valid: Rc<Cell<bool>>,
    vacant: Rc<Cell<bool>>,
}

impl Receipt for Ticket {
    fn kind(&self) -> Command {
        self.kind
    }
    fn valid(&self) -> bool {
        self.valid.get()
    }
    fn vacant(&self) -> bool {
        self.vacant.get()
    }
}

fn ticket(id: u8) -> Ticket {
    Ticket {
        id,
        kind: Copy,
        valid: Rc::new(Cell::new(true)),
        vacant: Rc::new(Cell::new(true)),
    }
}

fn batch(ids: &[u8]) -> Batch<Ticket> {
    let mut batch = Batch::default();
    for &id in ids {
        batch.add(Some(ticket(id)));
    }
    batch
}

fn start(batch: Batch<Ticket>) -> History<Ticket> {
    let history = History::default();
    history.remember(batch);
    history
}

type Attempt = Result<(ResultItem, Option<Ticket>), ()>;
fn commit(t: &Ticket) -> Attempt {
    assert!(
        t.valid.replace(false),
        "attempted an already consumed receipt"
    );
    Ok((
        Complete,
        Some(Ticket {
            kind: t.kind,
            ..ticket(t.id)
        }),
    ))
}

fn run(
    h: &History<Ticket>,
    cmd: Command,
    order: &[u8],
    mut apply: impl FnMut(&Ticket) -> Attempt,
) -> Outcome {
    let mut seen = Vec::new();
    let outcome = h
        .enter()
        .unwrap()
        .replay(
            cmd,
            || true,
            |t, gate| {
                assert!(gate());
                seen.push(t.id);
                apply(t)
            },
        )
        .unwrap();
    assert_eq!(seen, order);
    outcome
}

fn finish(h: &History<Ticket>, cmd: Command, order: &[u8]) {
    assert_eq!(run(h, cmd, order, commit), Outcome::done(order.len()));
}

#[test]
fn collisions_defer_only_the_blocked_items_and_turn_in_actual_commit_order() {
    let mut entries = batch(&[1]);
    entries.add(Some(Ticket {
        kind: Cut,
        ..ticket(2)
    }));
    entries.add(Some(ticket(3)));
    let history = start(entries);
    let offer = |cmd| history.enter().unwrap().offer(cmd);
    assert_eq!(offer(Copy), None);
    assert_eq!(offer(Undo), Some(Paste));
    let result = run(&history, Undo, &[1, 2, 3], |t| {
        if t.id == 2 {
            Ok((Failed, None))
        } else {
            commit(t)
        }
    });
    assert_eq!(
        result,
        Outcome {
            failed: 1,
            ..Outcome::done(2)
        }
    );
    assert_eq!(offer(Redo), None);
    assert_eq!(offer(Undo), Some(Cut));
    finish(&history, Undo, &[2]);
    assert_eq!(offer(Redo), Some(Paste));
    finish(&history, Redo, &[2, 3, 1]);
    finish(&history, Undo, &[1, 3, 2]);
}

#[test]
fn provider_error_stops_before_the_suffix_in_both_directions() {
    let forward = [1, 2, 3];
    let reverse = [3, 2, 1];
    for (cmd, other, order, opposite) in [
        (Undo, Redo, forward, reverse),
        (Redo, Undo, reverse, forward),
    ] {
        for (i, id) in order.iter().enumerate() {
            let history = start(batch(&forward));
            if cmd == Redo {
                finish(&history, Undo, &forward);
            }
            let result = run(&history, cmd, &order[..=i], |t| {
                if t.id == *id { Err(()) } else { commit(t) }
            });
            assert_eq!(
                result,
                Outcome {
                    failed: 1,
                    unattempted: order.len() - i - 1,
                    ..Outcome::done(i)
                }
            );
            assert_eq!(history.enter().unwrap().offer(other), None);
            finish(&history, cmd, &order[i..]);
            finish(&history, other, &opposite);
        }
    }
}

#[test]
fn only_a_clean_provider_interrupt_retries_the_attempted_item() {
    for status in [Cancelled, Aborted, Uncertain] {
        let history = start(batch(&[1, 2, 3]));
        let result = run(&history, Undo, &[1, 2], |t| {
            // A stray inverse cannot certify a missing commit.
            if t.id == 2 {
                Ok((status, Some(ticket(99))))
            } else {
                commit(t)
            }
        });
        assert_eq!(
            result,
            Outcome {
                interrupted: usize::from(status == Cancelled),
                uncertain: usize::from(status != Cancelled),
                cancelled: status != Uncertain,
                unattempted: 1,
                ..Outcome::done(1)
            }
        );
        if status == Cancelled {
            finish(&history, Undo, &[2, 3]);
            finish(&history, Redo, &[3, 2, 1]);
        } else {
            finish(&history, Undo, &[3]);
            finish(&history, Redo, &[3, 1]);
        }
    }
}

#[test]
fn a_commit_without_an_inverse_never_replays_in_either_direction() {
    let history = start(batch(&[1, 2]));
    let out = run(&history, Undo, &[1, 2], |t| {
        if t.id == 1 {
            Ok((Complete, None))
        } else {
            commit(t)
        }
    });
    assert_eq!(out, Outcome::done(2));
    finish(&history, Redo, &[2]);
    finish(&history, Undo, &[2]);
}

#[test]
fn missing_receipts_and_changed_sources_count_once_but_name_conflicts_can_clear() {
    let mut entries = batch(&[1]);
    entries.add(None);
    let changed = ticket(2);
    let original = changed.valid.clone();
    entries.add(Some(changed));
    let blocked = ticket(3);
    let vacant = blocked.vacant.clone();
    entries.add(Some(blocked));
    let history = start(entries);
    original.set(false);
    vacant.set(false);
    history.observe(|t| t.id != 1);
    original.set(true);
    assert_eq!(history.enter().unwrap().offer(Undo), None);
    assert_eq!(history.blocked(Undo), Blocked::Occupied);
    vacant.set(true);
    assert_eq!(
        run(&history, Undo, &[3], commit),
        Outcome {
            failed: 3,
            ..Outcome::done(1)
        }
    );
    finish(&history, Redo, &[3]);
    history.observe(|_| false);
    assert_eq!(history.enter().unwrap().offer(Undo), None);
    assert_eq!(history.blocked(Undo), Blocked::Unavailable);
    history.forget();
    assert_eq!(history.blocked(Undo), Blocked::Empty);
}

#[test]
fn retiring_the_last_blocked_step_unlocks_only_verified_inverses() {
    let history = start(batch(&[1, 2]));
    run(&history, Undo, &[1, 2], |t| {
        if t.id == 2 {
            Ok((Failed, None))
        } else {
            commit(t)
        }
    });
    history.observe(|t| t.id != 2);
    assert_eq!(history.enter().unwrap().offer(Undo), None);
    assert_eq!(
        run(&history, Redo, &[1], commit),
        Outcome {
            failed: 1,
            ..Outcome::done(1)
        }
    );
    finish(&history, Undo, &[1]);
}

#[test]
fn a_direction_change_cannot_offer_a_stale_waiting_inverse() {
    let blocked = ticket(2);
    let original = blocked.valid.clone();
    let mut entries = batch(&[1]);
    entries.add(Some(blocked));
    let history = start(entries);
    let inverse = ticket(1);
    let restored = inverse.valid.clone();
    let mut inverse = Some(inverse);
    run(&history, Undo, &[1, 2], |t| {
        if t.id == 1 {
            Ok((Complete, inverse.take()))
        } else {
            Ok((Failed, None))
        }
    });
    original.set(false);
    restored.set(false);
    assert_eq!(history.enter().unwrap().offer(Redo), None);
    assert_eq!(history.blocked(Redo), Blocked::Unavailable);
}

#[test]
fn gate_denial_latches_before_commit_and_preserves_only_the_unattempted_suffix() {
    let history = start(batch(&[1, 2, 3]));
    let allowed = Cell::new(true);
    let result = history.enter().unwrap().replay(
        Undo,
        || allowed.get(),
        |t, gate| {
            assert!(history.enter().is_none());
            if t.id == 2 {
                allowed.set(false);
                assert!(!gate());
                allowed.set(true);
                assert!(!gate());
                Err(())
            } else {
                assert!(gate());
                commit(t)
            }
        },
    );
    assert_eq!(
        result,
        Some(Outcome {
            cancelled: true,
            unattempted: 2,
            ..Outcome::done(1)
        })
    );
    finish(&history, Undo, &[2, 3]);
    finish(&history, Redo, &[3, 2, 1]);
}

#[test]
fn invalidation_revokes_the_inflight_command_and_rejects_late_publication() {
    let history = start(batch(&[1, 2]));
    let result = history.enter().unwrap().replay(
        Undo,
        || true,
        |t, gate| {
            assert_eq!(t.id, 1);
            assert!(gate());
            let applied = commit(t);
            history.invalidate();
            assert!(history.enter().is_none());
            history.remember(batch(&[3]));
            applied
        },
    );
    assert_eq!(
        result,
        Some(Outcome {
            cancelled: true,
            unattempted: 1,
            ..Outcome::done(1)
        })
    );
    assert!(history.invalidated());
    let session = history.enter().unwrap();
    assert!(!history.invalidated());
    assert_eq!(session.offer(Undo), None);
    assert_eq!(session.offer(Redo), None);
    history.remember(batch(&[4]));
    drop(session);
    finish(&history, Undo, &[4]);
}

#[test]
fn reentrant_refresh_and_replay_cannot_overwrite_a_new_batch() {
    let history = start(batch(&[1]));
    history.observe(|_| {
        history.remember(batch(&[2]));
        false
    });
    let result = history.enter().unwrap().replay(
        Undo,
        || true,
        |t, gate| {
            assert_eq!(t.id, 2);
            history.remember(batch(&[3]));
            assert!(!gate());
            Err::<_, ()>(())
        },
    );
    assert_eq!(result, Some(Outcome::cancelled(1)));
    finish(&history, Undo, &[3]);
}

#[test]
fn observing_a_consumed_prefix_during_replay_stops_the_stale_attempt() {
    let history = start(batch(&[1, 2]));
    let result = history.enter().unwrap().replay(
        Undo,
        || true,
        |t, gate| {
            if t.id == 1 {
                return commit(t);
            }
            history.observe(|_| true);
            assert!(!gate());
            Err(())
        },
    );
    assert_eq!(
        result,
        Some(Outcome {
            cancelled: true,
            unattempted: 1,
            ..Outcome::done(1)
        })
    );
    assert_eq!(
        run(&history, Undo, &[2], commit),
        Outcome {
            failed: 1,
            ..Outcome::done(1)
        }
    );
    finish(&history, Redo, &[2]);
}

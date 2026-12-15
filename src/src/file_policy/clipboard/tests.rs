use super::*;
use crate::paste::{Action, Commit, Effect, Mode, Name};
use alloc::vec;

type Board = Clipboard<u8, u8>;
type Ticket = Rc<Offer<u8, u8>>;

fn publish(board: &Board, items: &[u8], cut: bool) -> Ticket {
    board
        .publish(items.to_vec(), cut, |_| Ok::<_, ()>(1))
        .unwrap()
}

fn external(board: &Board, clock: fn() -> u32) -> Ticket {
    board
        .read_external(
            clock,
            || Ok::<_, ()>((vec![1, 2], 2)),
            |_| Ok(true),
            |_| true,
        )
        .unwrap()
}

fn moves(rows: &[(u8, bool)]) -> Batch<u8> {
    let mut batch = Batch::new(
        Mode::Cut {
            destination_volume: 1,
        },
        rows.len(),
    );
    for &(id, success) in rows {
        batch.step(
            Action {
                name: Name::Original,
                effect: Effect::Move,
            },
            || Ok(()),
            || {
                if success {
                    Ok(Commit::Done(id))
                } else {
                    Err(())
                }
            },
            || false,
            || Some(id),
        );
    }
    batch
}

#[test]
fn visibility_is_read_only_and_replacement_and_escape_invalidate_all_clones() {
    let board = Board::default();
    let mut outbound = None;
    let first = board
        .publish(vec![1], true, |flag| {
            outbound = Some(flag);
            Ok::<_, ()>(1)
        })
        .unwrap();
    let clone = first.clone();
    assert!(board.cut_items(|_| false).is_empty());
    assert_eq!(board.cut_items(|_| true), [1]);
    let copy = publish(&board, &[2], false);
    assert!(!outbound.unwrap().get() && !first.current() && !clone.current());
    board.cancel_cut();
    assert!(copy.current() && board.cut_items(|_| panic!()).is_empty());
    let cut = publish(&board, &[3], true);
    assert!(!copy.current());
    assert!(!cut.valid(|_| {
        board.cancel_cut();
        true
    }));
    assert!(!cut.current() && board.cut_items(|_| panic!()).is_empty());
}

#[test]
fn failed_or_reentrant_publication_does_not_replace_the_owner() {
    let board = Board::default();
    let original = publish(&board, &[1], true);
    let mut outbound = None;
    let failed = board.publish(vec![2], false, |flag| {
        outbound = Some(flag);
        Err("denied")
    });
    assert!(matches!(failed, Err(AccessError::Host("denied"))));
    assert!(original.current() && !outbound.unwrap().get());
    let outer = board.publish(vec![3], true, |_| {
        publish(&board, &[4], true);
        Ok::<_, ()>(3)
    });
    assert!(matches!(outer, Err(AccessError::Changed)));
    assert_eq!(board.cut_items(|_| true), [4]);
    assert!(!original.current());
}

#[test]
fn external_sequences_never_rebind_stale_or_consumed_paths() {
    let board = Board::default();
    let never = || -> Result<_, ()> { panic!("reopened the data object") };
    assert!(matches!(
        board.read_external(|| 0, never, |_| panic!(), |_| panic!()),
        Err(AccessError::Unavailable)
    ));
    let first = external(&board, || 7);
    board.cancel_cut();
    assert!(board.external(|| 8).is_none() && first.current());
    assert!(matches!(
        board.read_external(|| 7, never, |_| panic!(), |_| false),
        Err(AccessError::InvalidSource)
    ));
    let same = board
        .read_external(|| 7, never, |_| panic!(), |_| true)
        .unwrap();
    assert!(Rc::ptr_eq(&same, &first));
    same.revoke();
    assert!(matches!(
        board.read_external(|| 7, never, |_| panic!(), |_| panic!()),
        Err(AccessError::InvalidSource)
    ));
    let next = external(&board, || 8);
    assert!(next.current() && !first.current());
    let receipt = Cell::new(None);
    board.finish(
        &next,
        moves(&[(1, true), (2, true)]),
        || next.current(),
        |_| panic!(),
        |data| receipt.set(Some(*data)),
    );
    assert_eq!(receipt.get(), Some(2));
    assert!(
        board
            .read_external(|| 8, never, |_| panic!(), |_| panic!())
            .is_err()
    );
}

#[test]
fn failure_before_capture_can_retry_but_a_failed_intent_can_only_retry_the_original_object() {
    let board = Board::default();
    let unavailable = board.read_external(|| 6, || Err("data"), |_| panic!(), |_| panic!());
    assert!(matches!(unavailable, Err(AccessError::Host("data"))));
    assert!(board.external(|| 6).is_none());
    let attempt = board.read_external(
        || 6,
        || Ok((vec![1], 7)),
        |data| {
            assert_eq!(*data, 7);
            let nested = board.read_external::<()>(|| 6, || panic!(), |_| panic!(), |_| panic!());
            assert!(matches!(nested, Err(AccessError::Changed)));
            Err("intent")
        },
        |_| panic!(),
    );
    assert!(matches!(attempt, Err(AccessError::Host("intent"))));
    let pending = board.external(|| 6).unwrap();
    assert!(pending.valid(|items| items == [1]));
    assert!(!pending.current() && pending.cut().is_none());
    let retry = board
        .read_external::<()>(
            || 6,
            || panic!("recaptured the path"),
            |data| {
                assert_eq!(*data, 7);
                Ok(true)
            },
            |items| items == [1],
        )
        .unwrap();
    assert!(Rc::ptr_eq(&pending, &retry) && retry.current());
    assert_eq!(retry.cut(), Some(true));
}

#[test]
fn reentrant_owner_change_during_intent_cannot_activate_the_old_selection() {
    let board = Board::default();
    let outer = board.read_external::<()>(
        || 17,
        || Ok((vec![1], 7)),
        |_| {
            external(&board, || 18);
            Ok(false)
        },
        |_| panic!(),
    );
    assert!(matches!(outer, Err(AccessError::Changed)));
    let new = board.external(|| 18).unwrap();
    assert!(new.current() && new.cut() == Some(true));
}

#[test]
fn first_validation_cannot_rebind_paths_even_if_it_reenters_or_fails() {
    let board = Board::default();
    let never = || -> Result<_, ()> { panic!("recaptured the path") };
    let attempt = board.read_external(
        || 9,
        || Ok::<_, ()>((vec![10], 2)),
        |_| Ok(true),
        |_| {
            assert!(
                board
                    .read_external(|| 9, never, |_| panic!(), |items| items == [11])
                    .is_err()
            );
            false
        },
    );
    assert!(matches!(attempt, Err(AccessError::Changed)));
    assert!(
        board
            .read_external(|| 9, never, |_| panic!(), |items| items == [11])
            .is_err()
    );
    let original = board
        .read_external(|| 9, never, |_| panic!(), |items| items == [10])
        .unwrap();
    assert_eq!(original.items, [10]);
}

#[test]
fn sequence_must_survive_read_validation_and_execution() {
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static SEQUENCE: AtomicU32 = AtomicU32::new(1);
    let board = Board::default();
    let clock = || SEQUENCE.load(Relaxed);
    let raced = board.read_external(
        clock,
        || {
            SEQUENCE.store(2, Relaxed);
            Ok::<_, ()>((vec![1], 2))
        },
        |_| panic!(),
        |_| panic!(),
    );
    assert!(matches!(raced, Err(AccessError::Changed)));
    let raced = board.read_external(
        clock,
        || Ok::<_, ()>((vec![1], 3)),
        |_| Ok(true),
        |_| {
            SEQUENCE.store(3, Relaxed);
            true
        },
    );
    assert!(matches!(raced, Err(AccessError::Changed)));
    let offer = external(&board, clock);
    let clone = offer.clone();
    SEQUENCE.store(4, Relaxed);
    assert!(!clone.current());
    SEQUENCE.store(3, Relaxed);
    assert!(!offer.current());
    assert!(
        board
            .read_external::<()>(clock, || panic!(), |_| panic!(), |_| panic!())
            .is_err()
    );
}

#[test]
fn only_valid_uncommitted_originals_survive_and_retries_never_acknowledge() {
    let board = Board::default();
    let first = publish(&board, &[1, 2, 3], true);
    let pending = board.finish(
        &first,
        moves(&[(1, false), (2, true), (3, false)]),
        || first.current(),
        |items| items != [1],
        |_| panic!(),
    );
    assert_eq!(pending, 1);
    let retry = board.owned().unwrap();
    assert!(!first.current() && retry.current() && Rc::ptr_eq(&first.data, &retry.data));
    assert_eq!(retry.items, [3]);
    board.finish(
        &first,
        moves(&[(1, true), (2, true), (3, true)]),
        || true,
        |_| panic!(),
        |_| panic!(),
    );
    assert!(retry.current());
    board.finish(
        &retry,
        moves(&[(3, true)]),
        || retry.current(),
        |_| panic!(),
        |_| panic!(),
    );
    assert!(!retry.current());

    let fresh = publish(&board, &[4], true);
    assert_eq!(
        board.finish(
            &fresh,
            moves(&[(5, false)]),
            || true,
            |_| panic!("must not probe unbound sources"),
            |_| panic!()
        ),
        0
    );
    assert!(board.cut_items(|_| panic!()).is_empty());
}

#[test]
fn an_external_retry_remains_bound_even_when_the_first_attempt_moved_nothing() {
    let board = Board::default();
    let first = external(&board, || 12);
    assert_eq!(
        board.finish(
            &first,
            moves(&[(1, false), (2, false)]),
            || true,
            |_| true,
            |_| panic!()
        ),
        2
    );
    let retry = board
        .read_external::<()>(|| 12, || panic!(), |_| panic!(), |_| true)
        .unwrap();
    assert!(!first.current() && retry.is_external() && retry.current());
    assert_eq!(retry.items, [1, 2]);
    board.finish(
        &retry,
        moves(&[(1, true), (2, true)]),
        || true,
        |_| panic!(),
        |_| panic!(),
    );
    assert!(
        board
            .read_external::<()>(|| 12, || panic!(), |_| panic!(), |_| panic!())
            .is_err()
    );
}

#[test]
fn settlement_cannot_overwrite_or_acknowledge_a_reentrant_replacement() {
    let board = Board::default();
    let original = publish(&board, &[1], true);
    let count = board.finish(
        &original,
        moves(&[(1, false)]),
        || true,
        |_| {
            publish(&board, &[2], true);
            true
        },
        |_| panic!(),
    );
    assert_eq!(count, 0);
    let second = board.owned().unwrap();
    assert_eq!(second.items, [2]);
    let sent = Cell::new(false);
    board.finish(
        &second,
        moves(&[(2, true)]),
        || true,
        |_| panic!(),
        |_| {
            assert!(!second.current());
            sent.set(true);
            publish(&board, &[3], true);
        },
    );
    assert!(sent.get());
    assert_eq!(board.cut_items(|_| true), [3]);
    let third = board.owned().unwrap();
    board.finish(
        &third,
        moves(&[(3, true)]),
        || {
            publish(&board, &[4], true);
            true
        },
        |_| panic!(),
        |_| panic!(),
    );
    assert_eq!(board.cut_items(|_| true), [4]);
}

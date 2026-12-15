use super::*;
use Effect::{Copy, CopyInstead, CrossVolume, Link, Move};
use Name::{Conflict, Generated, Original, Skipped};
use alloc::vec;

const CUT: Mode = Mode::Cut {
    destination_volume: 1,
};
type Row = Commit<u8, &'static str>;

fn action(effect: Effect, name: Name) -> Action {
    Action { effect, name }
}

#[test]
fn only_a_real_cut_needs_volumes_and_only_cross_volume_probes_retirement() {
    for (cut, link, mode, effect) in [
        (false, false, Mode::Copy, Copy),
        (false, true, Mode::Link, Link),
        (true, true, Mode::Link, Link),
    ] {
        assert_eq!(Mode::prepare::<()>(cut, link, || panic!()), Ok(mode));
        for here in [false, true] {
            let name = if here || link { Generated } else { Original };
            assert_eq!(
                mode.plan::<()>(here, || panic!(), || panic!()),
                Ok(Some(action(effect, name)))
            );
        }
    }
    assert_eq!(Mode::prepare(true, false, || Err("target")), Err("target"));
    let mode = Mode::prepare::<()>(true, false, || Ok(1)).unwrap();
    assert_eq!(mode.plan::<()>(true, || panic!(), || panic!()), Ok(None));
    assert_eq!(
        mode.plan(false, || Err("source"), || panic!()),
        Err("source")
    );
    assert_eq!(
        mode.plan::<()>(false, || Ok(1), || panic!()),
        Ok(Some(action(Move, Original)))
    );
    for (movable, effect) in [(true, CrossVolume), (false, CopyInstead)] {
        assert_eq!(
            mode.plan::<()>(false, || Ok(2), || movable),
            Ok(Some(action(effect, Original)))
        );
    }
}

#[test]
fn review_uses_only_active_actions_and_links_never_confirm_a_borrowed_cut() {
    let local = action(Move, Original);
    let copy = action(CopyInstead, Conflict);
    let cross = action(CrossVolume, Original);
    let skip = action(CrossVolume, Skipped);
    assert_eq!(
        Mode::Link.confirmation(true, [action(Link, Generated)]),
        None
    );
    assert_eq!(
        Mode::Copy.confirmation(true, [action(Copy, Original)]),
        None
    );
    assert_eq!(CUT.confirmation(true, [skip]), None);
    assert_eq!(CUT.confirmation(false, [local, skip]), None);
    assert_eq!(
        CUT.confirmation(true, [local, skip]),
        Some(Confirmation {
            count: 1,
            cross_volume: false,
            copy_only: false
        })
    );
    for external in [false, true] {
        assert_eq!(
            CUT.confirmation(external, [skip, copy]),
            Some(Confirmation {
                count: 1,
                cross_volume: true,
                copy_only: true
            })
        );
        assert_eq!(
            CUT.confirmation(external, [cross, copy, skip]),
            Some(Confirmation {
                count: 2,
                cross_volume: true,
                copy_only: false
            })
        );
    }
}

#[test]
fn only_a_retained_original_can_make_a_cross_volume_output_recyclable() {
    for row in [Row::Done(1), Row::Renamed(1)] {
        assert_eq!(row.target(), Some(&1));
        assert_eq!(row.inverse(Move), Some(Inverse::MoveBack));
        assert_eq!(row.inverse(CrossVolume), None);
        assert_eq!(
            row.inverse(Link),
            Some(Inverse::Recycle(Command::PasteLink))
        );
        for effect in [Copy, CopyInstead] {
            assert_eq!(row.inverse(effect), Some(Inverse::Recycle(Command::Copy)));
        }
    }
    let partial = Row::CopiedOnly(2, "kept");
    assert_eq!(partial.target(), Some(&2));
    assert_eq!(
        partial.inverse(CrossVolume),
        Some(Inverse::Recycle(Command::Copy))
    );
    for row in [
        Row::Failed("failed"),
        Row::Aborted,
        Row::Uncertain("unknown"),
    ] {
        assert_eq!(row.target(), None);
        assert_eq!(row.inverse(CrossVolume), None);
    }
}

#[test]
fn whole_move_requires_every_original_to_have_moved() {
    let unstarted = Batch::<u8>::new(CUT, 1);
    assert_eq!(
        unstarted.finish(|| true, || panic!()),
        Settlement::Cut {
            pending: vec![],
            moved_all: false
        }
    );
    for (effect, moved_all) in [(Move, true), (CrossVolume, true), (CopyInstead, false)] {
        let mut batch = Batch::<u8>::new(CUT, 2);
        for (item, expected) in [
            (action(Move, Conflict), Row::Renamed(1)),
            (action(effect, Original), Row::Done(1)),
        ] {
            let row = batch.step(item, || Ok(()), || Ok(Row::Done(1)), || false, || panic!());
            assert_eq!(row, expected);
        }
        assert_eq!(
            batch.outcome(),
            Outcome {
                renamed: 1,
                ..Outcome::done(2)
            }
        );
        assert_eq!(
            batch.finish(|| true, || panic!()),
            Settlement::Cut {
                pending: vec![],
                moved_all
            }
        );
    }
}

#[test]
fn cut_keeps_only_valid_uncommitted_sources_in_order_and_never_retries_a_copy() {
    let mut batch = Batch::new(CUT, 6);
    let moving = action(Move, Original);
    for source in [Some(1), None] {
        let row: Row = batch.step(
            moving,
            || Ok(()),
            || Err("late collision"),
            || false,
            || source,
        );
        assert_eq!(row, Row::Failed("late collision"));
    }
    for row in [Row::CopiedOnly(3, "kept"), Row::Uncertain("unknown")] {
        batch.step(
            action(CrossVolume, Original),
            || Ok(()),
            || Ok(row),
            || false,
            || panic!(),
        );
    }
    // No further gates or effects; a preselected skip still gets its own row.
    for (name, id, expected) in [
        (Skipped, 5, Row::Skipped),
        (Original, 6, Row::Unattempted(Blocked::Uncertain)),
    ] {
        let row = batch.step(
            action(Move, name),
            || panic!(),
            || panic!(),
            || false,
            || Some(id),
        );
        assert_eq!(row, expected);
    }
    assert_eq!(
        batch.outcome(),
        Outcome {
            failed: 3,
            copied_only: 1,
            uncertain: 1,
            skipped: 1,
            unattempted: 1,
            ..Outcome::default()
        }
    );
    assert_eq!(
        batch.finish(|| true, || panic!()),
        Settlement::Cut {
            pending: vec![1, 5, 6],
            moved_all: false
        }
    );
}

#[test]
fn cancellation_revokes_prior_retries_and_wins_over_uncertainty() {
    for (attempt, stopped, expected) in [
        (Ok(Row::Aborted), false, Row::Aborted),
        (Err("cancel"), true, Row::Cancelled),
        (Ok(Row::Done(2)), true, Row::Done(2)),
    ] {
        let mut batch = Batch::new(CUT, 3);
        let skipped: Row = batch.step(
            action(Move, Skipped),
            || Ok(()),
            || panic!(),
            || false,
            || Some(1),
        );
        assert_eq!(skipped, Row::Skipped);
        let item = action(Move, Original);
        let row = batch.step(item, || Ok(()), || attempt, || stopped, || panic!());
        assert_eq!(row, expected);
        let suffix = batch.step(item, || panic!(), || panic!(), || false, || panic!());
        assert_eq!(suffix, Row::Unattempted(Blocked::Cancelled));
        let out = batch.outcome();
        assert!(out.cancelled);
        assert_eq!(out.interrupted, usize::from(row == Row::Cancelled));
        assert_eq!(out.uncertain, usize::from(row == Row::Aborted));
        assert_eq!(out.completed, usize::from(row == Row::Done(2)));
        assert_eq!(batch.finish(|| panic!(), || panic!()), Settlement::Revoke);
    }
}

#[test]
fn a_gate_denial_is_not_an_execution_failure_even_on_a_skipped_row() {
    for (name, expected) in [
        (Skipped, Row::Skipped),
        (Original, Row::Unattempted(Blocked::Denied("expired"))),
    ] {
        let mut batch = Batch::<u8>::new(CUT, 1);
        let row = batch.step(
            action(Move, name),
            || Err("expired"),
            || panic!(),
            || false,
            || panic!(),
        );
        assert_eq!(row, expected);
        assert!(batch.outcome().cancelled);
        assert_eq!(batch.finish(|| panic!(), || panic!()), Settlement::Revoke);
    }
}

#[test]
fn borrowed_selections_are_kept_whole_or_revoked_and_stale_cuts_never_publish() {
    for (mode, effect) in [(Mode::Copy, Copy), (Mode::Link, Link), (CUT, Move)] {
        let attempt = |row: Row| {
            let mut batch = Batch::<u8>::new(mode, 1);
            batch.step(
                action(effect, Original),
                || Ok(()),
                || Ok(row),
                || false,
                || Some(1),
            );
            batch
        };
        assert_eq!(
            attempt(Row::Failed("collision")).finish(|| false, || panic!()),
            Settlement::Revoke
        );
        if mode != CUT {
            assert_eq!(
                attempt(Row::Done(1)).finish(|| true, || false),
                Settlement::Revoke
            );
            assert_eq!(
                attempt(Row::Failed("collision")).finish(|| true, || true),
                Settlement::Keep
            );
            assert_eq!(
                attempt(Row::Uncertain("unknown")).finish(|| true, || panic!()),
                Settlement::Revoke
            );
        }
    }
}

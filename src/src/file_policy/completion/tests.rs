use super::*;
use Command::*;

#[test]
fn publication_and_deferred_reporting_never_relist() {
    for cmd in [Copy, Cut] {
        assert_eq!(Completion::command(cmd), Completion::Publish);
    }
    for kind in [Completion::Publish, Completion::ExternalReport] {
        assert_eq!(kind.rescan(Some(&Outcome::done(2))), Rescan::None);
        assert_eq!(kind.rescan(None), Rescan::None);
    }
}

#[test]
fn local_commands_check_even_on_error_but_only_mutations_retire_layout_undo() {
    for cmd in [Rename, Recycle, Permanent, Undo, Redo] {
        assert_eq!(Completion::command(cmd), Completion::Local);
    }
    for cmd in [Paste, PasteLink] {
        assert_eq!(Completion::command(cmd), Completion::Paste);
    }
    for kind in [Completion::Local, Completion::Paste] {
        assert_eq!(kind.rescan(None), Rescan::Check);
        assert_eq!(kind.rescan(Some(&Outcome::cancelled(2))), Rescan::Check);
        let failed = Outcome {
            failed: 1,
            ..Outcome::default()
        };
        assert_eq!(kind.rescan(Some(&failed)), Rescan::Check);
        for out in [
            Outcome::done(2),
            Outcome {
                completed: 1,
                ..Outcome::cancelled(1)
            },
            Outcome {
                uncertain: 1,
                ..Outcome::default()
            },
            Outcome {
                copied_only: 1,
                ..failed
            },
        ] {
            assert_eq!(kind.rescan(Some(&out)), Rescan::AfterChange);
        }
    }
}

#[test]
fn paste_drains_details_once_and_only_falls_back_if_not_handled() {
    let partial = Outcome {
        failed: 1,
        ..Outcome::done(1)
    };
    let kind = Completion::Paste;
    assert_eq!(kind.summary(partial, true, |_| Ok::<_, ()>(true)), Ok(None));
    assert_eq!(
        kind.summary(partial, true, |_| Ok::<_, ()>(false)),
        Ok(Some(partial))
    );
    assert_eq!(
        kind.summary(partial, true, |_| Err("details")),
        Err("details")
    );
    let mut drained = false;
    let success = Outcome::done(2);
    let summary = kind.summary(success, true, |out| {
        assert_eq!(*out, success);
        drained = true;
        Ok::<_, ()>(false)
    });
    assert!(drained);
    assert_eq!(summary, Ok(None));
}

#[test]
fn closing_during_rescan_or_an_unrelated_receipt_never_opens_paste_ui() {
    let partial = Outcome {
        completed: 1,
        ..Outcome::cancelled(2)
    };
    for (kind, open) in [
        (Completion::Paste, false),
        (Completion::ExternalReport, true),
        (Completion::Local, true),
        (Completion::Publish, true),
    ] {
        assert_eq!(
            kind.summary::<()>(partial, open, |_| panic!()),
            Ok(Some(partial))
        );
        assert_eq!(
            kind.summary::<()>(Outcome::cancelled(2), open, |_| panic!()),
            Ok(None)
        );
    }
}

#[test]
fn only_full_drops_acknowledge_but_partial_copies_still_have_positions() {
    use DropProgress::*;
    let progress = |out| DropProgress::from_receipt(2, Some(&out));
    assert_eq!(DropProgress::from_receipt(2, None), Unchanged);
    assert_eq!(progress(Outcome::cancelled(2)), Unchanged);
    assert_eq!(
        progress(Outcome {
            uncertain: 1,
            ..Outcome::batch(1)
        }),
        Unconfirmed
    );
    assert!(!Unchanged.has_completed() && !Unconfirmed.has_completed());
    let one = Outcome::done(1);
    for out in [
        Outcome {
            unattempted: 1,
            ..one
        },
        Outcome { failed: 1, ..one },
        Outcome {
            uncertain: 1,
            ..one
        },
        Outcome {
            cancelled: true,
            ..Outcome::done(2)
        },
    ] {
        assert_eq!(progress(out), Partial);
    }
    assert_eq!(progress(Outcome::done(2)), Complete);
    assert!(Partial.has_completed() && Complete.has_completed());
}

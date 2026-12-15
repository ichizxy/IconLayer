use super::*;
use Command::*;

#[test]
fn text_defaults_are_bound_to_the_kind_not_just_its_tag() {
    assert_eq!(CreateKind::Text("json").initial(), b"{}\r\n");
    for kind in [
        CreateKind::Folder,
        CreateKind::Office("json"),
        CreateKind::Text("unknown"),
    ] {
        assert!(kind.initial().is_empty());
    }
}

#[test]
fn binding_keeps_the_original_selection_only_when_the_intent_needs_it() {
    let selected = [7, 9];
    for action in [
        Action::Open,
        Action::Properties,
        Action::CustomizeIcon,
        Action::Shelf(ShelfAction::Collect),
        Action::File(Cut),
        Action::File(Copy),
        Action::File(Recycle),
        Action::File(Permanent),
        Action::File(Rename),
    ] {
        let request = Request::bind(action, &1, &selected, 42);
        assert_eq!(request.action, action);
        assert_eq!(request.revision, 42);
        assert!(core::ptr::eq(request.items, &selected[..]));
    }
    for action in [
        Action::File(Paste),
        Action::File(PasteLink),
        Action::File(Undo),
        Action::File(Redo),
        Action::Layout(LayoutAction::Visible),
        Action::New(CreateKind::Folder),
        Action::CancelCut,
    ] {
        assert!(Request::bind(action, &1, &selected, 43).items.is_empty());
    }
}

#[test]
fn paste_binds_the_explicit_folder_only_for_context_commands() {
    let is_dir = |id: &u8| *id == 7;
    let selected = [7, 9];
    for cmd in [Paste, PasteLink] {
        let action = Action::File(cmd);
        for invalid in [&selected[..], &selected[1..]] {
            assert!(action.menu_target(&1, invalid, false, is_dir).is_none());
        }
        let folder = &selected[..1];
        let (chosen, dir) = action.menu_target(&1, folder, false, is_dir).unwrap();
        assert_eq!(dir, &7);
        assert_eq!(
            action.menu_target(&1, &[], false, is_dir),
            Some((action, &1))
        );
        let menu = Request::bind(chosen, dir, folder, 42);
        let keyboard = Request::bind(action, &1, folder, 42);
        for (request, expected) in [(menu, &7), (keyboard, &1)] {
            assert_eq!(
                cmd.operation(request.items, request.dir),
                Some(FileOperation::Paste {
                    dir: expected,
                    link: cmd == PasteLink
                })
            );
        }
    }
}

#[test]
fn delete_samples_shift_at_invocation_and_never_upgrades_another_command() {
    let selected = [7, 9];
    for shift in [false, true] {
        let (action, dir) = Action::File(Recycle)
            .menu_target(&1, &selected, shift, |_| false)
            .unwrap();
        let request = Request::bind(action, dir, &selected, 42);
        let Action::File(cmd) = request.action else {
            panic!()
        };
        assert_eq!(cmd, if shift { Permanent } else { Recycle });
        assert_eq!(
            cmd.operation(request.items, request.dir),
            Some(FileOperation::Erase {
                items: &selected,
                permanent: shift,
            })
        );
        assert_eq!(
            Action::File(Copy).menu_target(&1, &selected, shift, |_| false),
            Some((Action::File(Copy), &1))
        );
    }
}

#[test]
fn file_eligibility_and_dispatch_share_cardinality_and_arguments() {
    for cmd in [Rename, Recycle, Permanent, Copy, Cut] {
        assert!(cmd.operation(&[], &1).is_none());
    }
    assert!(Rename.operation(&[7, 9], &1).is_none());
    assert_eq!(Rename.operation(&[7], &1), Some(FileOperation::Rename(&7)));
    for cmd in [Copy, Cut] {
        assert_eq!(
            cmd.operation(&[7, 9], &1),
            Some(FileOperation::Publish {
                items: &[7, 9],
                cut: cmd == Cut,
            })
        );
    }
}

#[test]
fn layout_has_first_refusal_only_in_the_matching_direction() {
    for (cmd, direction) in [(Undo, LayoutAction::Undo), (Redo, LayoutAction::Redo)] {
        let request = Request::bind(Action::File(cmd), &1, &[7], 42);
        assert_eq!(
            cmd.preferred_layout(|action| action == direction),
            Some(direction)
        );
        assert_eq!(cmd.preferred_layout(|action| action != direction), None);
        assert_eq!(
            cmd.operation(request.items, request.dir),
            Some(FileOperation::Replay(cmd))
        );
        assert_eq!(request.action.tag(), Action::Layout(direction).tag());
    }
    assert_eq!(
        Copy.preferred_layout(|_| panic!("unexpected history lookup")),
        None
    );
}

#[test]
fn cancellation_distinguishes_untouched_interrupted_and_uncertain() {
    let untouched = Outcome::cancelled(3);
    assert!(!untouched.changed() && !untouched.needs_report());
    assert_eq!(untouched.unattempted, 3);

    let mut interrupted = Outcome::batch(3);
    interrupted.add(ResultItem::Cancelled);
    assert_eq!(interrupted.interrupted, 1);
    assert_eq!(interrupted.unattempted, 2);
    assert!(interrupted.cancelled && !interrupted.changed() && !interrupted.needs_report());

    let mut uncertain = Outcome::batch(3);
    uncertain.add(ResultItem::Aborted);
    assert_eq!(uncertain.uncertain, 1);
    assert_eq!(uncertain.unattempted, 2);
    assert!(uncertain.cancelled && uncertain.changed() && uncertain.needs_report());
}

#[test]
fn partial_batches_count_renames_once_and_leave_the_suffix_untouched() {
    let mut out = Outcome::batch(8);
    for result in [
        ResultItem::Complete,
        ResultItem::Renamed,
        ResultItem::Skipped,
        ResultItem::Failed,
        ResultItem::Uncertain,
        ResultItem::Cancelled,
        ResultItem::Unattempted,
    ] {
        out.add(result);
    }
    assert_eq!(
        out,
        Outcome {
            completed: 2,
            renamed: 1,
            skipped: 1,
            failed: 1,
            uncertain: 1,
            interrupted: 1,
            cancelled: true,
            unattempted: 2,
            copied_only: 0,
        }
    );
    assert!(out.changed() && out.needs_report());
    let after_copy = Outcome {
        copied_only: 1,
        failed: 1,
        ..Outcome::default()
    };
    assert!(after_copy.changed() && after_copy.needs_report());
}

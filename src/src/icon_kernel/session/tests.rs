use super::*;
use crate::command::{Command, CreateKind, LayoutAction, ShelfAction};

fn assert_busy(activity: &Activity) {
    assert!(!activity.ready());
    assert_eq!(
        activity.perform::<()>(Mode::Open, || panic!("reentered"), |_, _| unreachable!()),
        Finish::None
    );
    for scope in [Quiet::Access, Quiet::Panel, Quiet::Clipboard] {
        assert_eq!(activity.quiet(scope, || ()), None);
    }
}

#[test]
fn direct_actions_choose_their_own_mode() {
    for (action, mode) in [
        (Action::Open, Mode::Open),
        (Action::Refresh, Mode::Rescan),
        (Action::Properties, Mode::File),
        (Action::CancelCut, Mode::File),
        (Action::File(Command::Rename), Mode::File),
        (Action::New(CreateKind::Folder), Mode::File),
        (Action::Layout(LayoutAction::Reset), Mode::File),
        (Action::ByName, Mode::File),
        (Action::ByType, Mode::File),
        (Action::Settings, Mode::Settings),
        (Action::CustomizeIcon, Mode::Settings),
        (Action::Shelf(ShelfAction::Collect), Mode::Shelf),
    ] {
        assert_eq!(Mode::direct(action), mode);
    }
}

#[test]
fn callbacks_and_errors_share_admission_but_only_exit_schedules_work() {
    use Finish::*;
    use Mode::*;
    let activity = Activity::default();
    for (mode, tracks, cancel, motion, warn, finish) in [
        (Drag, true, false, true, true, ScheduleAndRedraw),
        (Menu, true, true, false, true, ScheduleAndRedraw),
        (Open, false, false, false, true, ScheduleAndRedraw),
        (File, false, false, false, true, Redraw),
        (Shelf, false, true, true, true, Redraw),
        (Settings, false, true, true, true, Redraw),
        (Rescan, false, false, true, false, None),
    ] {
        for result in [Ok(()), Err("error")] {
            let mut reported = false;
            let actual = activity.perform(
                mode,
                || {
                    assert_busy(&activity);
                    assert!(activity.running(mode));
                    assert_eq!(activity.tracks_popup(), tracks);
                    assert_eq!(activity.cancel_on_screen_change(), cancel);
                    assert_eq!(activity.allows_shelf_motion(), motion);
                    result
                },
                |error, warning| {
                    assert_busy(&activity);
                    assert!(activity.running(mode));
                    assert_eq!((error, warning), ("error", warn));
                    reported = true;
                },
            );
            assert_eq!(reported, result.is_err());
            assert_eq!(actual, finish);
            assert!(activity.ready() && activity.allows_shelf_motion());
        }
    }
}

#[test]
fn silent_callbacks_return_their_own_result_and_restore_on_early_exit() {
    let activity = Activity::default();
    for (scope, mode) in [
        (Quiet::Access, Mode::Open),
        (Quiet::Panel, Mode::Shelf),
        (Quiet::Clipboard, Mode::File),
        (Quiet::Editor, Mode::Settings),
    ] {
        let result = activity.quiet(scope, || {
            assert_busy(&activity);
            assert!(activity.running(mode));
            Err("invalidated")?;
            Ok(())
        });
        assert_eq!(result, Some(Err("invalidated")));
        assert!(activity.ready());
    }
}

#[test]
fn display_interrupts_editor_and_restores_the_exact_owner() {
    let activity = Activity::default();
    for owner in [Mode::Menu, Mode::Settings, Mode::Shelf] {
        activity.perform::<()>(
            owner,
            || {
                let answer = activity.quiet(Quiet::Editor, || {
                    assert!(activity.running(Mode::Settings));
                    assert!(!activity.tracks_popup() && activity.cancel_on_screen_change());
                    assert_eq!(activity.quiet(Quiet::Editor, || ()), None);
                    let frame = activity.quiet(Quiet::Display, || {
                        assert_busy(&activity);
                        assert!(activity.displaying());
                        assert!(!activity.allows_shelf_motion());
                        assert_eq!(activity.quiet(Quiet::Display, || ()), None);
                        assert_eq!(activity.quiet(Quiet::Editor, || ()), None);
                        Err::<(), _>("stale frame")
                    });
                    assert!(activity.running(Mode::Settings));
                    frame.unwrap()
                });
                assert_eq!(answer, Some(Err("stale frame")));
                assert!(activity.running(owner));
                Ok(())
            },
            |_, _| unreachable!(),
        );
        assert!(activity.ready());
    }
}

#[test]
fn closing_during_an_operation_or_its_warning_is_irreversible() {
    for close_early in [true, false] {
        let activity = Activity::default();
        let finish = activity.perform(
            Mode::Menu,
            || {
                if close_early {
                    activity.quiet(Quiet::Editor, || activity.close()).unwrap();
                }
                Err("failure")
            },
            |_, warn| {
                assert_eq!(warn, !close_early);
                activity.close();
                // Revocation still needs the originating popup.
                assert!(activity.tracks_popup());
                assert_busy(&activity);
            },
        );
        assert_eq!(finish, Finish::None);
        assert!(activity.closed() && !activity.tracks_popup());
        assert!(!activity.allows_shelf_motion());
        assert_busy(&activity);
        assert_eq!(activity.quiet(Quiet::Editor, || ()), None);
        assert_eq!(activity.quiet(Quiet::Display, || ()), None);
    }
}

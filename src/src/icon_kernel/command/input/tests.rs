use super::*;
use Code::*;
use Route::*;

const FIRST: Context = Context {
    trial: false,
    repeated: false,
    cut_pending: false,
};

#[test]
fn press_and_repeat_precede_the_input_method() {
    for repeated in [false, true] {
        assert_eq!(Escape.before_ime(true, repeated), Gate::CancelPress);
        for code in [F2, F5, Space, Enter, Left, M, C, Tab, Other] {
            assert_eq!(code.before_ime(true, repeated), Gate::Consume);
        }
    }
    for code in [Escape, F5, Space] {
        assert_eq!(code.before_ime(false, false), Gate::ConsultIme);
        assert_eq!(code.before_ime(false, true), Gate::Consume);
    }
    for code in [Enter, Left, M, C, Tab, Other] {
        assert_eq!(code.before_ime(false, true), Gate::ConsultIme);
    }
}

fn chords() -> impl Iterator<Item = Chord> {
    [
        Home, End, Left, Right, Up, Down, Space, Escape, Enter, Tab, Apps, Del, F2, F5, F10, A, C,
        M, N, V, X, Y, Z, Other,
    ]
    .into_iter()
    .flat_map(|code| {
        (0..8).map(move |mask| {
            Chord::new(
                code,
                Mods {
                    ctrl: mask & 1 != 0,
                    shift: mask & 2 != 0,
                },
                mask & 4 != 0,
            )
        })
    })
}

#[test]
fn file_shortcuts_are_exact_and_trial_never_runs_them() {
    use Command::*;
    let ctx = Context {
        cut_pending: true,
        ..FIRST
    };
    for key in chords() {
        let action = match (key.code, key.ctrl, key.shift, key.alt) {
            (C, true, false, false) => Some(Action::File(Copy)),
            (X, true, false, false) => Some(Action::File(Cut)),
            (V, true, false, false) => Some(Action::File(Paste)),
            (V, true, false, true) => Some(Action::File(PasteLink)),
            (Z, true, false, false) => Some(Action::File(Undo)),
            (Y, true, false, false) => Some(Action::File(Redo)),
            (Del, false, false, false) => Some(Action::File(Recycle)),
            (Del, false, true, false) => Some(Action::File(Permanent)),
            (F2, false, false, false) => Some(Action::File(Rename)),
            (Escape, false, false, false) => Some(Action::CancelCut),
            (N, true, true, false) => Some(Action::New(CreateKind::Folder)),
            (Enter, false, false, true) => Some(Action::Properties),
            _ => None,
        };
        assert_eq!(key.checks_cut(), action == Some(Action::CancelCut));
        assert_eq!(key.code.cancels_capture(), key.code == Escape);
        assert_eq!(key.file(ctx), action.map_or(Pass, Run), "{key:?}");
        let repeat = Context {
            repeated: true,
            ..ctx
        };
        for context in [ctx, repeat] {
            assert_eq!(
                key.file(Context {
                    trial: true,
                    ..context
                }),
                Pass,
                "{key:?}"
            );
        }
        if let Some(action) = action {
            assert_eq!(key.desktop(ctx), Run(action));
            if action == Action::CancelCut {
                // File-only requests can cancel; desktop repeats stop earlier.
                assert_eq!(key.file(repeat), Run(action));
            } else {
                assert_eq!(key.file(repeat), Consume);
                assert_eq!(key.desktop(repeat), Consume);
            }
        }
    }
}

#[test]
fn popup_honors_system_and_shift_scope_without_reinterpreting_labels() {
    for key in chords() {
        let hint = match (key.code, key.ctrl, key.alt) {
            (M, true, true) => Some("Ctrl+Alt+M"),
            (Enter, false, true) => Some("Alt+Enter"),
            (F5, false, false) => Some("F5"),
            (Del, false, false) => Some("Del"),
            _ => match key.file(FIRST) {
                Run(Action::File(command)) => Some(hint::file(command)),
                _ => None,
            },
        };
        assert_eq!(key.popup(false), hint, "{key:?}");
        assert_eq!(key.popup(true), hint.filter(|_| key.alt), "{key:?}");
        assert_eq!(
            key.code.accepts_system(),
            matches!(key.code, F10 | M | Enter | V)
        );
        if let Some(hint) = hint {
            assert_eq!(
                forwards(hint),
                matches!(hint, "Ctrl+Alt+M" | "F5" | "Ctrl+Z" | "Ctrl+Y")
            );
        }
    }
    assert!(!forwards("伪造\tCtrl+Z"));
    assert!(!forwards("Enter"));
}

#[test]
fn navigation_keeps_modifiers_and_only_activation_swallows_repeats_after_ime() {
    let repeat = Context {
        repeated: true,
        ..FIRST
    };
    for key in chords() {
        let keys = Mods {
            ctrl: key.ctrl,
            shift: key.shift,
        };
        assert_eq!(
            key.code.clears_typing(keys),
            key.ctrl
                || matches!(
                    key.code,
                    Home | End
                        | Left
                        | Right
                        | Up
                        | Down
                        | Space
                        | Escape
                        | F5
                        | F2
                        | Apps
                        | F10
                        | Enter
                )
        );
        if key.file(FIRST) != Pass {
            continue;
        }
        let first = match key.code {
            Tab if key.ctrl && !key.alt => CycleShelf {
                backwards: key.shift,
            },
            M if key.ctrl && key.alt => Run(Action::Settings),
            Enter => Run(Action::Open),
            Apps => Popup,
            F10 if key.shift => Popup,
            F5 => Run(Action::Refresh),
            A if key.ctrl => Navigate(Key::All),
            Left => Navigate(Key::Left),
            Right => Navigate(Key::Right),
            Up => Navigate(Key::Up),
            Down => Navigate(Key::Down),
            Home => Navigate(Key::Home),
            End => Navigate(Key::End),
            Space => Navigate(Key::Space),
            Escape => Navigate(Key::Escape),
            _ => Pass,
        };
        assert_eq!(key.desktop(FIRST), first, "{key:?}");
        if key.code.before_ime(false, true) == Gate::ConsultIme {
            let next = match first {
                Popup | Run(Action::Settings | Action::Open) => Consume,
                _ => first,
            };
            assert_eq!(key.desktop(repeat), next, "{key:?}");
        }
    }
}

use super::*;
use Hit::*;
use Release::*;
use Scope::*;

const PLAIN: Pointer = Pointer {
    scope: Interactive,
    right: false,
    keys: Mods {
        ctrl: false,
        shift: false,
    },
    alt: false,
    single_click: false,
};

#[test]
fn only_activation_or_a_second_title_press_binds_an_item() {
    use Click::*;
    let single = Pointer {
        single_click: true,
        ..PLAIN
    };
    let alt = Pointer { alt: true, ..PLAIN };
    for (pointer, double, sole, editable_label, expected) in [
        (PLAIN, false, false, true, None),
        (PLAIN, true, false, true, Some(Open(7))),
        (PLAIN, false, true, true, Some(Rename(7))),
        (PLAIN, true, true, true, Some(Rename(7))),
        (PLAIN, false, true, false, None),
        (PLAIN, true, true, false, Some(Open(7))),
        (single, false, true, true, Some(Open(7))),
        (single, true, true, true, None),
        (alt, false, true, true, None),
        (alt, true, true, true, Some(Open(7))),
    ] {
        let click = pointer.down(
            double,
            sole,
            || editable_label,
            || {
                assert!(expected.is_some());
                7
            },
        );
        assert_eq!(click, expected, "{pointer:?} double={double} sole={sole}");
    }
}

#[test]
fn modifiers_and_restricted_views_keep_selection_without_file_actions() {
    for pointer in [
        Pointer {
            keys: Mods {
                ctrl: true,
                shift: false,
            },
            ..PLAIN
        },
        Pointer {
            keys: Mods {
                ctrl: false,
                shift: true,
            },
            ..PLAIN
        },
        Pointer {
            scope: LayoutOnly,
            ..PLAIN
        },
        Pointer {
            scope: SelectionOnly,
            ..PLAIN
        },
    ] {
        for double in [false, true] {
            let click = pointer.down(double, true, || panic!(), || panic!());
            assert_eq!(click, None::<Click<()>>);
        }
        for click in [Click::Open(7), Click::Rename(7)] {
            assert_eq!(pointer.up(Some(click), false, |_| panic!()), Layout);
        }
    }
}

#[test]
fn release_keeps_the_original_binding_and_never_converts_rename_to_open() {
    let open = || PLAIN.down(true, false, || panic!(), || 7);
    let rename = || PLAIN.down(true, true, || true, || 7);
    let alt = Pointer { alt: true, ..PLAIN };
    let single = Pointer {
        single_click: true,
        ..PLAIN
    };
    for (pointer, click, target, expected) in [
        (PLAIN, open(), PressedItem, Run(Action::Open, 7)),
        (PLAIN, open(), Background, Layout),
        (alt, open(), PressedItem, Run(Action::Open, 7)),
        (
            PLAIN,
            rename(),
            PressedLabel,
            Run(Action::File(Command::Rename), 7),
        ),
        (PLAIN, rename(), PressedItem, Layout),
        (alt, rename(), PressedLabel, Layout),
        (single, rename(), PressedLabel, Layout),
    ] {
        let release = pointer.up(click, false, |hit| hit == target);
        assert_eq!(release, expected);
        assert!(release.commits_layout());
    }
}

#[test]
fn context_requires_the_same_item_or_two_background_hits() {
    let right = Pointer {
        right: true,
        keys: Mods {
            ctrl: true,
            shift: true,
        },
        ..PLAIN
    };
    assert_eq!(right.down(true, true, || panic!(), || 7), None);
    for (scope, target, expected) in [
        (Interactive, Some(PressedItem), Popup { background: false }),
        (Interactive, Some(Background), Popup { background: true }),
        (Interactive, None, Cancel),
        (LayoutOnly, Some(PressedItem), Cancel),
        (SelectionOnly, Some(Background), Cancel),
    ] {
        let release = Pointer { scope, ..right }.up::<()>(None, false, |hit| Some(hit) == target);
        assert_eq!(release, expected);
        assert!(!release.commits_layout());
    }
}

#[test]
fn drag_wins_on_both_buttons_even_on_coalesced_release() {
    for right in [false, true] {
        for (scope, expected) in [
            (Interactive, Layout),
            (LayoutOnly, Layout),
            (SelectionOnly, Cancel),
        ] {
            let pointer = Pointer {
                scope,
                right,
                ..PLAIN
            };
            for click in [None, Some(Click::Open(7)), Some(Click::Rename(7))] {
                assert_eq!(pointer.up(click, true, |_| panic!()), expected);
            }
        }
    }
}

#[test]
fn selected_shelf_names_edit_on_reclick_or_double_click_but_row_space_opens() {
    use ShelfIntent::*;
    use ShelfPart::*;
    for single_click in [false, true] {
        let p = Pointer {
            single_click,
            ..PLAIN
        };
        assert_eq!(p.shelf_down(Name, false, false, false), Some(FirstName));
        assert_eq!(p.shelf_down(Name, false, true, true), Some(Rename));
        assert_eq!(p.shelf_down(Name, false, true, false), Some(Rename));
        assert_eq!(p.shelf_down(Name, true, true, false), None);
        assert_eq!(p.shelf_down(Name, true, false, true), None);
        assert_eq!(p.shelf_down(Name, true, true, true), Some(Rename));
        assert_eq!(p.shelf_down(Space, false, true, false), Some(Open));
        assert_eq!(p.shelf_down(Icon, !single_click, true, false), Some(Open));
        assert_eq!(p.shelf_down(Icon, single_click, true, false), None);
        for part in [Name, Space, Icon] {
            for ctrl in [false, true] {
                let modified = Pointer {
                    keys: Mods { ctrl, shift: !ctrl },
                    ..p
                };
                assert_eq!(modified.shelf_down(part, true, true, true), None);
            }
            assert_eq!(
                Pointer { right: true, ..p }.shelf_down(part, true, true, true),
                None
            );
        }
    }
    assert_eq!(PLAIN.shelf_down(Space, false, false, false), None);
}

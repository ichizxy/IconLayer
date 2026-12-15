use super::*;
use Provider::*;

#[test]
fn provider_tags_do_not_grant_file_history_or_permanent_delete() {
    for strict in [false, true] {
        for background in [false, true] {
            let route = |verb| provider(Some(verb), strict, background);
            for cmd in [Cut, Copy, Rename, Recycle, Paste, PasteLink] {
                assert_eq!(command(cmd.tag()), Some(cmd));
                assert_eq!(route(cmd.tag()), Redirect(cmd));
                assert!(!prohibited(Some(cmd.tag()), strict));
            }
            for cmd in [Undo, Redo] {
                assert_eq!(command(cmd.tag()), Some(cmd));
                assert_eq!(route(cmd.tag()), GlobalHistory);
                assert!(prohibited(Some(cmd.tag()), strict));
            }
            for verb in ["empty", "emptyrecyclebin", "deletepermanently"] {
                assert_eq!(route(verb), Blocked);
                assert!(prohibited(Some(verb), strict));
            }
            assert_eq!(route("copyaspath"), if strict { Blocked } else { Native });
            assert_eq!(prohibited(Some("copyaspath"), strict), strict);
            for verb in [
                Permanent.tag(),
                "Shift+Del",
                "Copy",
                "vendor.paste",
                "vendor.search",
            ] {
                assert_eq!(command(verb), None);
                assert_eq!(route(verb), Native);
            }
            assert_eq!(
                provider(None, strict, background),
                if background { Blocked } else { Native }
            );
            assert!(!prohibited(None, strict));
        }
    }
}

#[test]
fn selection_destination_and_provider_ownership_control_insertion() {
    let selected = choices(false, |cmd| cmd != Rename, |_| None);
    assert_eq!(
        selected,
        [(Cut, true), (Copy, true), (Recycle, true), (Rename, false)]
    );
    let background = choices(true, |_| panic!("no selection"), |cmd| Some(cmd == Paste));
    assert_eq!(background, [(Paste, true), (PasteLink, false)]);
    let folder = choices(false, |cmd| cmd == Copy, |cmd| Some(cmd == PasteLink));
    // Even a hidden or disabled provider slot reserves its command.
    let missing = |show_disabled| {
        additions(&folder, show_disabled, |cmd| matches!(cmd, Copy | Paste)).collect::<Vec<_>>()
    };
    assert_eq!(missing(false), [(5, PasteLink, true)]);
    assert_eq!(
        missing(true),
        [
            (0, Cut, false),
            (2, Recycle, false),
            (3, Rename, false),
            (5, PasteLink, true)
        ]
    );
}

#[test]
fn only_paste_can_override_the_provider_and_only_when_locally_available() {
    for allowed in [false, true] {
        for source in [false, true] {
            for cmd in [Copy, Cut, Rename, Recycle, Paste, PasteLink, Undo, Redo] {
                let rows = [(cmd, allowed)];
                let expected = match cmd {
                    Undo | Redo => None,
                    Paste | PasteLink => Some(allowed),
                    _ => Some(source && allowed),
                };
                assert_eq!(replacement_enabled(&rows, cmd, source), expected);
                assert_eq!(replacement_enabled(&[], cmd, source), None);
            }
        }
    }
}

#[test]
fn history_probes_each_unclaimed_direction_once_and_binds_the_first_offer() {
    for (layout, expected, probes) in [
        (None, Undo, &[Undo][..]),
        (Some(LayoutAction::Undo), Redo, &[Redo][..]),
        (Some(LayoutAction::Redo), Undo, &[Undo][..]),
    ] {
        let mut calls = Vec::new();
        let mut rows = Vec::new();
        let offer = offer_history(
            &mut rows,
            true,
            |a| Some(a) == layout,
            |cmd| {
                calls.push(cmd);
                Some(Cut)
            },
        );
        assert_eq!(calls, probes);
        assert_eq!(offer, Some((expected, Change::Move)));
        assert_eq!(history(&rows), Some(expected));
        assert_eq!(
            offer_history(&mut rows, true, |_| false, |_| panic!("repeated")),
            None
        );
        assert_eq!(rows, [(expected, true)]);
    }
    let mut rows = Vec::new();
    let offer = offer_history(
        &mut rows,
        true,
        |_| false,
        |cmd| (cmd == Redo).then_some(Paste),
    );
    assert_eq!(offer, Some((Redo, Change::Paste)));
}

#[test]
fn unavailable_history_does_not_create_a_command() {
    let mut rows = Vec::new();
    for (blank, layout) in [(false, false), (true, true)] {
        assert_eq!(
            offer_history(&mut rows, blank, |_| layout, |_| panic!("not offered")),
            None
        );
    }
    for invalid in [None, Some(Permanent), Some(Undo), Some(Redo)] {
        assert_eq!(offer_history(&mut rows, true, |_| false, |_| invalid), None);
    }
    assert!(rows.is_empty());
}

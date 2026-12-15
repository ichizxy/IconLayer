//! Decode file shortcuts without choosing or invoking a menu provider.
use crate::{model::Mods, operations::Command};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

fn binding(key: VIRTUAL_KEY, keys: Mods, alt: bool) -> Option<(Command, &'static str)> {
    use Command::*;
    Some(match (key, keys.ctrl, keys.shift, alt) {
        (VK_F2, false, false, false) => (Rename, "F2"),
        (VK_C, true, false, false) => (Copy, "Ctrl+C"),
        (VK_X, true, false, false) => (Cut, "Ctrl+X"),
        (VK_V, true, false, false) => (Paste, "Ctrl+V"),
        (VK_V, true, false, true) => (PasteLink, "Ctrl+Alt+V"),
        (VK_Z, true, false, false) => (Undo, "Ctrl+Z"),
        (VK_Y, true, false, false) => (Redo, "Ctrl+Y"),
        (VK_DELETE, false, false, false) => (Recycle, "Del"),
        // The popup resolves the same enabled row, then checks Shift at invocation.
        (VK_DELETE, false, true, false) => (Permanent, "Del"),
        _ => return None,
    })
}

pub(crate) fn file(key: VIRTUAL_KEY, keys: Mods, alt: bool) -> Option<Command> {
    binding(key, keys, alt).map(|(command, _)| command)
}

pub(super) fn popup(key: VIRTUAL_KEY, keys: Mods, alt: bool, system: bool) -> Option<&'static str> {
    if system && !alt {
        return None;
    }
    match (key, keys.ctrl, alt) {
        (VK_M, true, true) => Some("Ctrl+Alt+M"),
        (VK_RETURN, false, true) => Some("Alt+Enter"),
        (VK_F5, false, false) => Some("F5"),
        _ => binding(key, keys, alt).map(|(_, shortcut)| shortcut),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Command::*;

    #[test]
    fn file_and_popup_require_exact_modifiers() {
        let ctrl = Mods {
            ctrl: true,
            shift: false,
        };
        for (key, alt, command, shortcut) in [
            (VK_C, false, Copy, "Ctrl+C"),
            (VK_X, false, Cut, "Ctrl+X"),
            (VK_V, false, Paste, "Ctrl+V"),
            (VK_V, true, PasteLink, "Ctrl+Alt+V"),
            (VK_Z, false, Undo, "Ctrl+Z"),
            (VK_Y, false, Redo, "Ctrl+Y"),
        ] {
            assert_eq!(file(key, ctrl, alt), Some(command));
            assert_eq!(popup(key, ctrl, alt, false), Some(shortcut));
            assert_eq!(popup(key, ctrl, alt, true), alt.then_some(shortcut));
            let shifted = Mods {
                shift: true,
                ..ctrl
            };
            assert_eq!(file(key, shifted, alt), None);
            assert_eq!(popup(key, shifted, alt, false), None);
            assert_eq!(popup(key, shifted, alt, true), None);
        }
    }

    #[test]
    fn delete_and_menu_specific_bindings_keep_their_scope() {
        for shift in [false, true] {
            let keys = Mods { ctrl: false, shift };
            assert_eq!(
                file(VK_DELETE, keys, false),
                Some(if shift { Permanent } else { Recycle })
            );
            assert_eq!(popup(VK_DELETE, keys, false, false), Some("Del"));
            assert_eq!(popup(VK_DELETE, keys, false, true), None);
            assert_eq!(file(VK_F2, keys, false), (!shift).then_some(Rename));
            assert_eq!(popup(VK_F2, keys, false, false), (!shift).then_some("F2"));
            assert_eq!(popup(VK_F5, keys, false, false), Some("F5"));
            assert_eq!(popup(VK_RETURN, keys, true, true), Some("Alt+Enter"));
            let ctrl = Mods { ctrl: true, shift };
            assert_eq!(popup(VK_M, ctrl, true, true), Some("Ctrl+Alt+M"));
            assert_eq!(popup(VK_N, ctrl, false, false), None);
        }
    }
}

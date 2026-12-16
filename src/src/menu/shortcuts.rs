//! USER32 needs a single caption; the projected menu binds the key separately.
pub(super) use crate::command::input::{
    forwards,
    hint::{OPEN, PROPERTIES},
};
use crate::{
    command::{
        input::{Chord, hint},
        key_code,
    },
    model::Mods,
    operations::Command,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

pub(super) struct Binding {
    pub title: &'static str,
    pub key: &'static str,
}

// Join the localized mnemonic and the core shortcut at compile time.
macro_rules! binding {
    ($title:literal, $key:expr) => {{
        const PREFIX: &str = concat!($title, "\t");
        const KEY: &str = $key;
        const TITLE: [u8; PREFIX.len() + KEY.len()] = {
            let mut bytes = [0; PREFIX.len() + KEY.len()];
            let (title, key) = bytes.split_at_mut(PREFIX.len());
            title.copy_from_slice(PREFIX.as_bytes());
            key.copy_from_slice(KEY.as_bytes());
            bytes
        };
        Binding {
            title: const {
                match str::from_utf8(&TITLE) {
                    Ok(text) => text,
                    Err(_) => panic!("invalid shortcut caption"),
                }
            },
            key: KEY,
        }
    }};
}

pub(super) const SETTINGS: Binding = binding!("设置(&S)", hint::SETTINGS);
pub(super) const REFRESH: Binding = binding!("刷新(&F)", hint::REFRESH);

// File and layout history have different captions but always share a key.
pub(super) struct HistoryBinding {
    file: Binding,
    pub layout: Binding,
}

macro_rules! history {
    ($file:literal, $layout:literal, $key:expr) => {
        HistoryBinding {
            file: binding!($file, $key),
            layout: binding!($layout, $key),
        }
    };
}

pub(super) const UNDO: HistoryBinding = history!("撤销(&U)", "撤销布局(&U)", hint::UNDO);
pub(super) const REDO: HistoryBinding = history!("重做(&D)", "重做布局(&D)", hint::REDO);

pub(super) fn file_binding(cmd: Command) -> Binding {
    use Command::*;
    match cmd {
        Copy => binding!("复制(&C)", hint::file(Copy)),
        Cut => binding!("剪切(&T)", hint::file(Cut)),
        Paste => binding!("粘贴(&P)", hint::file(Paste)),
        PasteLink => binding!("粘贴快捷方式(&L)", hint::file(PasteLink)),
        Rename => binding!("重命名(&A)", hint::file(Rename)),
        Recycle => binding!("删除(&D)", hint::file(Recycle)),
        Permanent => binding!("永久删除", hint::file(Permanent)),
        Undo => UNDO.file,
        Redo => REDO.file,
    }
}

pub(super) fn popup(key: VIRTUAL_KEY, keys: Mods, alt: bool, system: bool) -> Option<&'static str> {
    Chord::new(key_code(key), keys, alt).popup(system)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{
        Action,
        input::{Context, Route},
    };
    use crate::operations::create;
    use Command::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    fn file_action(key: VIRTUAL_KEY, keys: Mods, alt: bool) -> Option<Action> {
        let ctx = Context {
            trial: false,
            repeated: false,
            cut_pending: true,
        };
        match Chord::new(key_code(key), keys, alt).file(ctx) {
            Route::Pass => None,
            Route::Run(action) => Some(action),
            other => panic!("unexpected file route {other:?}"),
        }
    }

    #[test]
    fn only_management_bindings_forward_from_the_root() {
        for (binding, title, key) in [
            (SETTINGS, "设置(&S)\tCtrl+Alt+M", "Ctrl+Alt+M"),
            (REFRESH, "刷新(&F)\tF5", "F5"),
            (UNDO.layout, "撤销布局(&U)\tCtrl+Z", "Ctrl+Z"),
            (REDO.layout, "重做布局(&D)\tCtrl+Y", "Ctrl+Y"),
        ] {
            assert_eq!(binding.title, title);
            assert_eq!(binding.key, key);
            assert!(forwards(binding.key));
        }
        for cmd in [Copy, Cut, Paste, PasteLink, Rename, Recycle, Permanent] {
            assert!(!forwards(file_binding(cmd).key));
        }
        for key in [OPEN, PROPERTIES, "", "伪造\tF5"] {
            assert!(!forwards(key));
        }
    }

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
            assert_eq!(file_action(key, ctrl, alt), Some(Action::File(command)));
            assert_eq!(file_binding(command).key, shortcut);
            assert_eq!(popup(key, ctrl, alt, false), Some(shortcut));
            assert_eq!(popup(key, ctrl, alt, true), alt.then_some(shortcut));
            let shifted = Mods {
                shift: true,
                ..ctrl
            };
            assert_eq!(file_action(key, shifted, alt), None);
            assert_eq!(popup(key, shifted, alt, false), None);
            assert_eq!(popup(key, shifted, alt, true), None);
        }
    }

    #[test]
    fn delete_and_menu_specific_bindings_keep_their_scope() {
        for shift in [false, true] {
            let keys = Mods { ctrl: false, shift };
            assert_eq!(
                file_action(VK_DELETE, keys, false),
                Some(Action::File(if shift { Permanent } else { Recycle }))
            );
            assert_eq!(popup(VK_DELETE, keys, false, false), Some("Del"));
            assert_eq!(popup(VK_DELETE, keys, false, true), None);
            assert_eq!(
                file_action(VK_F2, keys, false),
                (!shift).then_some(Action::File(Rename))
            );
            assert_eq!(popup(VK_F2, keys, false, false), (!shift).then_some("F2"));
            assert_eq!(popup(VK_F5, keys, false, false), Some("F5"));
            assert_eq!(popup(VK_RETURN, keys, true, true), Some("Alt+Enter"));
            assert_eq!(
                file_action(VK_RETURN, keys, true),
                (!shift).then_some(Action::Properties)
            );
            assert_eq!(
                file_action(VK_ESCAPE, keys, false),
                (!shift).then_some(Action::CancelCut)
            );
            let ctrl = Mods { ctrl: true, shift };
            assert_eq!(popup(VK_M, ctrl, true, true), Some("Ctrl+Alt+M"));
            assert_eq!(popup(VK_N, ctrl, false, false), None);
            assert_eq!(
                file_action(VK_N, ctrl, false),
                shift.then_some(Action::New(create::Kind::Folder))
            );
        }
    }
}

//! These HWNDs belong to the settings Window and are used only before it drops.
use super::*;
use crate::domain::shortcuts::{Chord, ShortcutAction, Shortcuts};
use windows_sys::Win32::UI::Controls::{
    HKM_GETHOTKEY, HKM_SETHOTKEY, HOTKEYF_ALT, HOTKEYF_CONTROL, HOTKEYF_EXT, HOTKEYF_SHIFT,
};

pub(super) const RESTORE: usize = 80;
pub(super) const CLEAR: usize = 1200;
pub(super) struct Rows {
    keys: [HWND; 4],
    win: [HWND; 4],
    clear: [HWND; 4],
}
impl Rows {
    pub fn create(
        window: &Window<'_>,
        bindings: &Shortcuts,
        handles: &mut Vec<HWND>,
    ) -> AppResult<Self> {
        let mut rows = Self {
            keys: [null_mut(); 4],
            win: [null_mut(); 4],
            clear: [null_mut(); 4],
        };
        for (index, action) in ShortcutAction::ALL.into_iter().enumerate() {
            let y = 106 + index as i32 * 48;
            handles.push(window.control("STATIC", action.label(), 0, 0, [194, y + 4, 152, 26])?);
            rows.keys[index] = window.control(
                "msctls_hotkey32",
                "",
                WS_BORDER | WS_TABSTOP,
                1000 + index,
                [350, y, 228, 30],
            )?;
            rows.win[index] = window.control(
                "BUTTON",
                "Win",
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                1100 + index,
                [584, y, 52, 30],
            )?;
            rows.clear[index] = window.control(
                "BUTTON",
                "清除",
                BS_PUSHBUTTON as u32 | WS_TABSTOP,
                CLEAR + index,
                [640, y, 52, 30],
            )?;
            handles.extend([rows.keys[index], rows.win[index], rows.clear[index]]);
        }
        handles.push(window.control(
            "BUTTON",
            "恢复默认快捷键",
            BS_PUSHBUTTON as u32 | WS_TABSTOP,
            RESTORE,
            [506, 304, 186, 30],
        )?);
        rows.write(bindings);
        Ok(rows)
    }
    pub fn write(&self, bindings: &Shortcuts) {
        for (index, action) in ShortcutAction::ALL.into_iter().enumerate() {
            let chord = bindings.get(action);
            let code = chord.map_or(0, |chord| {
                let flags = (if chord.control { HOTKEYF_CONTROL } else { 0 })
                    | (if chord.alt { HOTKEYF_ALT } else { 0 })
                    | (if chord.shift { HOTKEYF_SHIFT } else { 0 })
                    | (if crate::platform::windows::hotkey::is_extended(chord.key) {
                        HOTKEYF_EXT
                    } else {
                        0
                    });
                crate::platform::windows::hotkey::to_virtual_key(chord.key) as usize
                    | ((flags as usize) << 8)
            });
            unsafe {
                SendMessageW(self.keys[index], HKM_SETHOTKEY, code, 0);
            }
            set_checked(self.win[index], chord.is_some_and(|c| c.win));
        }
    }
    pub fn read(&self) -> Result<Shortcuts, String> {
        let mut bindings = Shortcuts::default();
        for (index, action) in ShortcutAction::ALL.into_iter().enumerate() {
            let value = unsafe { SendMessageW(self.keys[index], HKM_GETHOTKEY, 0, 0) } as u16;
            let key = value & 0xff;
            let chord = if key == 0 {
                None
            } else {
                let flags = (value >> 8) as u32;
                Some(Chord {
                    key: crate::platform::windows::hotkey::from_virtual_key(key)?,
                    control: flags & HOTKEYF_CONTROL != 0,
                    alt: flags & HOTKEYF_ALT != 0,
                    shift: flags & HOTKEYF_SHIFT != 0,
                    win: checked(self.win[index]),
                })
            };
            bindings.set(action, chord);
        }
        bindings.validate()?;
        Ok(bindings)
    }
    pub fn enable(&self, enabled: bool) {
        for control in self.keys.into_iter().chain(self.win).chain(self.clear) {
            unsafe {
                EnableWindow(control, enabled as i32);
            }
        }
    }
    pub fn clear(&self, index: usize) {
        if index < 4 {
            unsafe {
                SendMessageW(self.keys[index], HKM_SETHOTKEY, 0, 0);
            }
            set_checked(self.win[index], false);
        }
    }
}

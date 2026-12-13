//! The application contributes exactly one root group. Its IDs are outside
//! the range handed to QueryContextMenu and are checked against the live tree.
use super::*;
use windows::core::w;

const SETTINGS: u32 = 0x8500;
const SYSTEM: u32 = 0x8501;

#[derive(Clone, Copy)]
pub(super) struct Group {
    pub menu: HMENU,
    pub selector: HMENU,
    complete: bool,
}

impl Group {
    pub fn attach(native: &Native, mode: Mode, complete: bool) -> AppResult<Self> {
        let root = native.popup.0;
        let popup = if let Some(layout) = &native.layout {
            layout.management.take().ok_or("菜单组已使用")?
        } else {
            Popup(unsafe { CreatePopupMenu() }.map_err(error)?)
        };
        let menu = popup.0;
        let selector = mode::attach(menu, mode, native.layout.is_none())?;
        unsafe {
            AppendMenuW(menu, MF_STRING, SETTINGS as _, w!("设置(&S)")).map_err(error)?;
            if !complete {
                AppendMenuW(menu, MF_SEPARATOR, 0, None).map_err(error)?;
                AppendMenuW(menu, MF_STRING, SYSTEM as _, w!("完整原生菜单(&Y)")).map_err(error)?;
            }
            let count = GetMenuItemCount(Some(root));
            if count > 0 && !layout::plain_separator(root, count - 1) {
                AppendMenuW(root, MF_SEPARATOR, 0, None).map_err(error)?;
            }
            AppendMenuW(root, MF_POPUP, menu.0 as _, w!("桌面管理(&M)")).map_err(error)?;
        }
        std::mem::forget(popup);
        Ok(Self {
            menu,
            selector,
            complete,
        })
    }

    pub fn resolve(self, root: HMENU, id: u32) -> AppResult<Option<Choice>> {
        let (parent, choice) = if let Some(mode) = Mode::from_id(id) {
            (self.selector, Choice::Switch(mode))
        } else if id == SETTINGS {
            (self.menu, Choice::Application(Action::Settings))
        } else if id == SYSTEM && !self.complete {
            (self.menu, Choice::System)
        } else {
            return Ok(None);
        };
        layout::checked_branch(root, id, parent, self.menu)?;
        Ok(Some(choice))
    }
}

// No provider is present when the desktop directory is offline. Use the
// same closed list of display-only actions for all three menu styles.
pub(super) fn local(rows: &[presenter::Row]) -> AppResult<Popup> {
    let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    for row in rows {
        let text = windows::core::HSTRING::from(&row.label);
        let mut flags = if row.enabled { MF_ENABLED } else { MF_GRAYED };
        if row.checked {
            flags |= MF_CHECKED;
        }
        unsafe {
            if !row.children.is_empty() {
                let sub = local(&row.children)?;
                AppendMenuW(popup.0, MF_POPUP | flags, sub.0.0 as _, &text).map_err(error)?;
                std::mem::forget(sub);
            } else if let Some(cmd) = row.command {
                AppendMenuW(popup.0, MF_STRING | flags, cmd + 1, &text).map_err(error)?;
            } else {
                AppendMenuW(popup.0, MF_SEPARATOR, 0, None).map_err(error)?;
            }
        }
    }
    Ok(popup)
}

pub(super) fn enabled(rows: &[presenter::Row], cmd: usize) -> bool {
    rows.iter()
        .any(|r| r.enabled && (r.command == Some(cmd) || enabled(&r.children, cmd)))
}

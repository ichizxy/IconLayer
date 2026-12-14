//! The application contributes exactly one root group. Its IDs are outside
//! the range handed to QueryContextMenu and are checked against the live tree.
use super::*;
use crate::model::LayoutAction;
use windows::core::{HSTRING, w};

const SETTINGS: u32 = 0x8500;
const SYSTEM: u32 = 0x8501;
const ICON: u32 = 0x8502;

pub(super) fn offers_icon(req: &Request<'_>) -> bool {
    req.layer && matches!(req.items, [item] if crate::icon::supported(item))
}

#[derive(Clone, Copy)]
pub(super) struct History {
    id: u32,
    pub title: &'static str,
    pub choice: Choice,
}

// Only layout history lives under Desktop Management. Visibility is
// independent of the file history even when the shortcut is shared.
pub(super) fn history(view: Option<&Arrangement>, complete: bool) -> [Option<History>; 2] {
    let Some(view) = view else { return [None; 2] };
    [
        (
            view.undo,
            0x8503,
            "撤销布局(&U)\tCtrl+Z",
            LayoutAction::Undo,
        ),
        (
            view.redo,
            0x8504,
            "重做布局(&D)\tCtrl+Y",
            LayoutAction::Redo,
        ),
    ]
    .map(|(available, id, title, action)| {
        let choice = Choice::Application(Action::Layout(action));
        (available && (complete || catalog::observe_layout(choice.tag(), title)))
            .then_some(History { id, title, choice })
    })
}

#[derive(Clone, Copy)]
pub(super) struct Group {
    pub menu: HMENU,
    pub selector: HMENU,
    complete: bool,
    icon: bool,
    history: [Option<History>; 2],
}

impl Group {
    pub fn attach(
        native: &Native,
        req: &Request<'_>,
        view: Option<&Arrangement>,
        complete: bool,
    ) -> AppResult<Self> {
        let root = native.popup.0;
        let popup = if let Some(layout) = &native.layout {
            layout.management.take().ok_or("菜单组已使用")?
        } else {
            Popup(unsafe { CreatePopupMenu() }.map_err(error)?)
        };
        let menu = popup.0;
        let history = history(view.filter(|_| native.layout.is_some()), complete);
        for row in history.iter().flatten() {
            unsafe { AppendMenuW(menu, MF_STRING, row.id as _, &HSTRING::from(row.title)) }
                .map_err(error)?;
        }
        let icon = offers_icon(req);
        if icon {
            unsafe { AppendMenuW(menu, MF_STRING, ICON as _, w!("更改图标(&I)…")) }
                .map_err(error)?;
        }
        let selector = mode::attach(menu, req.mode, native.layout.is_none() && !icon)?;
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
            icon,
            history,
        })
    }

    pub fn resolve(self, root: HMENU, id: u32) -> AppResult<Option<Choice>> {
        let (parent, choice) = if let Some(mode) = Mode::from_id(id) {
            (self.selector, Choice::Switch(mode))
        } else if let Some(row) = self.history.iter().flatten().find(|row| row.id == id) {
            (self.menu, row.choice)
        } else if id == ICON && self.icon {
            (self.menu, Choice::Application(Action::CustomizeIcon))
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

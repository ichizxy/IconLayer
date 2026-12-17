//! The application contributes at most one management group. Its IDs are outside
//! the range handed to QueryContextMenu and are checked against the live tree.
use super::*;
use crate::model::LayoutAction;
use windows::core::{HSTRING, w};

const SETTINGS: u32 = 0x8500;
const SYSTEM: u32 = 0x8501;
const ICON: u32 = 0x8502;

pub(super) const SHELF_TITLE: &str = "收纳盒与 Dock(&B)";

pub(super) struct ShelfItem {
    id: u32,
    pub title: &'static str,
    pub icon: &'static str,
    pub action: ShelfAction,
}

// Background clicks can leave the old selection highlighted. Only the
// bindings carried by this request belong in a newly created container.
pub(super) fn shelf_items(req: &Request<'_>, live: bool) -> &'static [ShelfItem] {
    use ShelfAction::*;
    const BOX: ShelfItem = ShelfItem {
        id: 0x8510,
        title: "新建收纳盒(&B)",
        icon: "\u{e710}",
        action: CreateBox,
    };
    const DOCK: ShelfItem = ShelfItem {
        id: 0x8511,
        title: "新建 Dock(&D)",
        icon: "\u{e710}",
        action: CreateDock,
    };
    if !req.layer || !live {
        &[]
    } else if req.items.is_empty() {
        &[
            BOX,
            DOCK,
            ShelfItem {
                id: 0x8512,
                title: "管理收纳盒(&M)…",
                icon: "\u{e713}",
                action: Manage,
            },
        ]
    } else {
        &[
            ShelfItem {
                id: 0x8513,
                title: "收纳到(&C)…",
                icon: "\u{e8de}",
                action: Collect,
            },
            ShelfItem {
                title: "新建收纳盒并放入(&B)",
                ..BOX
            },
            ShelfItem {
                title: "新建 Dock 并放入(&D)",
                ..DOCK
            },
        ]
    }
}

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
            shortcuts::UNDO.layout.title,
            LayoutAction::Undo,
        ),
        (
            view.redo,
            0x8504,
            shortcuts::REDO.layout.title,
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
    pub shelf: Option<(HMENU, &'static [ShelfItem])>,
    complete: bool,
    inline: bool,
    icon: bool,
    history: [Option<History>; 2],
}

impl Group {
    pub fn attach(
        native: &Native,
        req: &Request<'_>,
        policy: Option<&files::Policy>,
        complete: bool,
    ) -> AppResult<Self> {
        let root = native.popup.0;
        let popup = if let Some(layout) = &native.layout {
            layout.management.take().ok_or("菜单组已使用")?
        } else {
            Popup(unsafe { CreatePopupMenu() }.map_err(error)?)
        };
        let inline = desktop_submenu::preference(req, policy.is_some_and(|p| p.live)).is_some();
        let view = policy.map(|p| &p.view);
        let history = history(view.filter(|_| native.layout.is_some()), complete);
        if inline {
            let layout = native.layout.as_ref().ok_or("缺少桌面布局菜单")?;
            layout.expose_layout(popup)?;
            unsafe {
                for row in history.iter().flatten() {
                    AppendMenuW(root, MF_STRING, row.id as _, &HSTRING::from(row.title))
                        .map_err(error)?;
                }
                if !complete {
                    AppendMenuW(root, MF_STRING, SYSTEM as _, w!("完整原生菜单(&Y)"))
                        .map_err(error)?;
                }
            }
            return Ok(Self {
                menu: layout.arrange,
                shelf: None,
                complete,
                inline,
                icon: false,
                history,
            });
        }
        let menu = popup.0;
        for row in history.iter().flatten() {
            unsafe { AppendMenuW(menu, MF_STRING, row.id as _, &HSTRING::from(row.title)) }
                .map_err(error)?;
        }
        let icon = offers_icon(req);
        if icon {
            unsafe { AppendMenuW(menu, MF_STRING, ICON as _, w!("更改图标(&I)…")) }
                .map_err(error)?;
        }
        let items = shelf_items(req, policy.is_some_and(|p| p.live));
        let shelf = if items.is_empty() {
            None
        } else {
            let child = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
            unsafe {
                for row in items {
                    AppendMenuW(child.0, MF_STRING, row.id as _, &HSTRING::from(row.title))
                        .map_err(error)?;
                }
                AppendMenuW(menu, MF_POPUP, child.0.0 as _, &HSTRING::from(SHELF_TITLE))
                    .map_err(error)?;
            }
            let handle = child.0;
            std::mem::forget(child);
            Some((handle, items))
        };
        unsafe {
            if GetMenuItemCount(Some(menu)) > 0 {
                AppendMenuW(menu, MF_SEPARATOR, 0, None).map_err(error)?;
            }
            AppendMenuW(
                menu,
                MF_STRING,
                SETTINGS as _,
                &HSTRING::from(shortcuts::SETTINGS.title),
            )
            .map_err(error)?;
            if !complete {
                AppendMenuW(menu, MF_SEPARATOR, 0, None).map_err(error)?;
                AppendMenuW(menu, MF_STRING, SYSTEM as _, w!("完整原生菜单(&Y)")).map_err(error)?;
            }
            let count = GetMenuItemCount(Some(root));
            if count > 0 && !layout::plain_separator(root, count - 1) {
                AppendMenuW(root, MF_SEPARATOR, 0, None).map_err(error)?;
            }
            AppendMenuW(
                root,
                MF_POPUP,
                menu.0 as _,
                &HSTRING::from(desktop_submenu::TITLE),
            )
            .map_err(error)?;
        }
        std::mem::forget(popup);
        Ok(Self {
            menu,
            shelf,
            complete,
            inline,
            icon,
            history,
        })
    }

    pub fn resolve(self, root: HMENU, id: u32) -> AppResult<Option<Choice>> {
        let (parent, choice) =
            if let Some(row) = self.history.iter().flatten().find(|row| row.id == id) {
                (self.menu, row.choice)
            } else if let Some((menu, items)) = self.shelf
                && let Some(row) = items.iter().find(|row| row.id == id)
            {
                (menu, Choice::Application(Action::Shelf(row.action)))
            } else if id == ICON && self.icon {
                (self.menu, Choice::Application(Action::CustomizeIcon))
            } else if id == SETTINGS && !self.inline {
                (self.menu, Choice::Application(Action::Settings))
            } else if id == SYSTEM && !self.complete {
                (self.menu, Choice::System)
            } else {
                return Ok(None);
            };
        if self.inline {
            layout::checked_branch(root, id, root, HMENU::default())?;
        } else {
            layout::checked_branch(root, id, parent, self.menu)?;
        }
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

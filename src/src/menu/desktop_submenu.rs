//! Register only on the live popup. Windows destroys the branch with its
//! parent, so neither a normal exit nor a crash leaves a launch command.
use super::*;
use windows::core::HSTRING;

pub(super) const TITLE: &str = "桌面管理(&M)";
const BASE: u32 = 0x8600;
pub(super) const COMMANDS: &[(&str, Choice)] = &[
    ("桌面设置(&S)…", Choice::Application(Action::Settings)),
    (
        "新建收纳盒(&B)",
        Choice::Application(Action::Shelf(ShelfAction::CreateBox)),
    ),
    (
        "新建 Dock(&D)",
        Choice::Application(Action::Shelf(ShelfAction::CreateDock)),
    ),
    (
        "管理收纳盒(&M)…",
        Choice::Application(Action::Shelf(ShelfAction::Manage)),
    ),
    ("退出并恢复桌面(&X)", Choice::ExitDesktop),
];

// Only an active desktop background visit has this preference. Previews,
// selection menus and standalone catalog queries retain their own controls.
pub(super) fn preference(req: &Request<'_>, live: bool) -> Option<bool> {
    if live && req.layer && req.items.is_empty() {
        crate::settings::desktop_submenu()
    } else {
        None
    }
}

pub(super) fn enabled(req: &Request<'_>, live: bool) -> bool {
    !crate::session::isolated() && preference(req, live) == Some(true)
}

#[derive(Clone, Copy)]
pub(super) struct Submenu(HMENU);

impl Submenu {
    pub(super) fn owns(self, handle: usize) -> bool {
        self.0.0 as usize == handle
    }

    pub(super) fn attach_if_enabled(
        root: HMENU,
        req: &Request<'_>,
        live: bool,
    ) -> AppResult<Option<Self>> {
        enabled(req, live).then(|| Self::attach(root)).transpose()
    }

    pub(super) fn attach(root: HMENU) -> AppResult<Self> {
        let child = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        unsafe {
            for (index, &(label, choice)) in COMMANDS.iter().enumerate() {
                if choice == Choice::ExitDesktop {
                    AppendMenuW(child.0, MF_SEPARATOR, 0, None).map_err(error)?;
                }
                let mut text: Vec<_> = label.encode_utf16().chain([0]).collect();
                let item = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as _,
                    fMask: MIIM_ID | MIIM_STRING | MIIM_DATA,
                    wID: BASE + index as u32,
                    dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
                    dwItemData: next_menu_stamp(),
                    ..Default::default()
                };
                InsertMenuItemW(child.0, u32::MAX, true, &item).map_err(error)?;
            }
            let count = GetMenuItemCount(Some(root));
            if count > 0 && !layout::plain_separator(root, count - 1) {
                AppendMenuW(root, MF_SEPARATOR, 0, None).map_err(error)?;
            }
            AppendMenuW(root, MF_POPUP, child.0.0 as usize, &HSTRING::from(TITLE))
                .map_err(error)?;
        }
        let menu = Self(child.0);
        std::mem::forget(child);
        Ok(menu)
    }
}

// Lineage has already proved this ID is a unique enabled direct leaf.
pub(super) fn verify_stamp(menu: HMENU, id: u32, stamp: usize) -> AppResult<()> {
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as _,
        fMask: MIIM_DATA,
        ..Default::default()
    };
    unsafe { GetMenuItemInfoW(menu, id, false, &mut item) }.map_err(error)?;
    if item.dwItemData != stamp {
        return Err("菜单命令绑定已改变".into());
    }
    Ok(())
}

pub(super) fn resolve(branch: Option<Submenu>, root: HMENU, id: u32) -> AppResult<Option<Choice>> {
    let Some(branch) = branch else {
        return Ok(None);
    };
    let Some(&(_, choice)) = id.checked_sub(BASE).and_then(|i| COMMANDS.get(i as usize)) else {
        return Ok(None);
    };
    layout::checked_branch(root, id, branch.0, branch.0)?;
    Ok(Some(choice))
}

pub(super) fn exit(req: &Request<'_>, live: bool) -> AppResult<()> {
    if !enabled(req, live) {
        return Err("当前桌面不能退出".into());
    }
    // Same shutdown and restoration path as the tray. Never quit inside
    // TrackPopupMenuEx or while a Shell provider owns the popup.
    unsafe { PostMessageW(Some(req.owner), WM_CLOSE, WPARAM(0), LPARAM(0)) }.map_err(error)
}

#[test]
fn submenu_ids_are_bound_to_the_live_branch_only() -> AppResult<()> {
    let root = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
    let branch = Some(Submenu::attach(root.0)?);
    for (i, &(_, choice)) in COMMANDS.iter().enumerate() {
        let id = BASE + i as u32;
        assert_eq!(resolve(branch, root.0, id)?, Some(choice));
        assert_eq!(resolve(None, root.0, id)?, None);
    }
    assert_eq!(resolve(branch, root.0, FIRST)?, None);
    unsafe {
        AppendMenuW(
            root.0,
            MF_STRING,
            BASE as usize,
            &HSTRING::from("duplicate"),
        )
    }
    .map_err(error)?;
    assert!(resolve(branch, root.0, BASE).is_err());
    Ok(())
}

//! Desktop namespace commands stay with the Shell. Refresh belongs to the live
//! drawing session, which must reread every monitor even if the roster matches.
use crate::Result;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Shell::{GCS_VERBA, GCS_VERBW, IContextMenu, REST_NOVIEWCONTEXTMENU, SHRestricted},
            WindowsAndMessaging::{
                AppendMenuW, GetMenuItemCount, GetMenuItemID, GetWindowThreadProcessId, HMENU,
                MF_STRING, PostMessageW, WM_APP,
            },
        },
    },
    core::{PSTR, w},
};

pub(crate) mod explorer;

pub(crate) const REFRESH_MESSAGE: u32 = WM_APP + 75;

pub(crate) fn menu_allowed() -> bool {
    unsafe { SHRestricted(REST_NOVIEWCONTEXTMENU) == 0 }
}

pub(crate) fn request_refresh(controller: HWND) -> Result<()> {
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(controller, Some(&mut pid)) } == 0
        || pid != std::process::id()
    {
        return Err("找不到本次自绘桌面的刷新入口".into());
    }
    unsafe { PostMessageW(Some(controller), REFRESH_MESSAGE, WPARAM(0), LPARAM(0))? };
    Ok(())
}

pub(super) fn install_refresh(
    menu: HMENU,
    context: &IContextMenu,
    first: u32,
    count: u32,
) -> Result<u32> {
    install(menu, first, count, |offset| shell_refresh(context, offset))
}

fn install(menu: HMENU, first: u32, count: u32, is_refresh: impl Fn(usize) -> bool) -> Result<u32> {
    // Respect a Shell-supplied refresh row, including the provider's disabled
    // state. Inspect IDs and canonical verbs, never localized menu text.
    for pos in 0..unsafe { GetMenuItemCount(Some(menu)) } {
        let id = unsafe { GetMenuItemID(menu, pos) };
        if let Some(offset) = id.checked_sub(first).filter(|offset| *offset < count)
            && is_refresh(offset as usize)
        {
            return Ok(id);
        }
    }
    // This ID is outside the range supplied to QueryContextMenu. It is never
    // converted to a Shell verb offset or sent to Explorer.
    let id = super::LAST_COMMAND + 1;
    unsafe { AppendMenuW(menu, MF_STRING, id as usize, w!("刷新"))? };
    Ok(id)
}

fn shell_refresh(context: &IContextMenu, offset: usize) -> bool {
    let mut wide = [0u16; 128];
    if unsafe {
        context.GetCommandString(
            offset,
            GCS_VERBW,
            None,
            PSTR(wide.as_mut_ptr().cast()),
            wide.len() as u32,
        )
    }
    .is_ok()
        && wide[0] != 0
    {
        let end = wide
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(wide.len());
        return String::from_utf16_lossy(&wide[..end]).eq_ignore_ascii_case("refresh");
    }
    let mut narrow = [0u8; 128];
    if unsafe {
        context.GetCommandString(
            offset,
            GCS_VERBA,
            None,
            PSTR(narrow.as_mut_ptr()),
            narrow.len() as u32,
        )
    }
    .is_err()
    {
        return false;
    }
    let end = narrow
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(narrow.len());
    narrow[..end].eq_ignore_ascii_case(b"refresh")
}

#[cfg(test)]
#[path = "background/tests.rs"]
mod tests;

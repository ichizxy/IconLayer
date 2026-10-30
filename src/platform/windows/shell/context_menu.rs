//! UI-thread Shell menus. COM interfaces never cross the worker boundary.
use super::{native_path, wide};
use crate::{application::AppResult, domain::catalog::ItemTarget};
use std::{mem::size_of, ptr::null};
use windows::{
    Win32::{
        Foundation::{HWND as Window, LPARAM as Long, LRESULT as ResultValue, WPARAM as Word},
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::{Interface, PCSTR, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::Com::CoTaskMemFree,
    UI::{
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const FIRST: u32 = 1;
const LAST: u32 = 0x6fff;
const MANAGE: u32 = 0x7000;
#[cfg(test)]
mod checks;

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(self.0.cast()) }
    }
}
struct Menu(windows_sys::Win32::UI::WindowsAndMessaging::HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            DestroyMenu(self.0);
        }
    }
}

pub(in crate::platform::windows) fn bind(targets: &[ItemTarget]) -> AppResult<IContextMenu> {
    if targets.is_empty() || targets.len() > 8192 {
        return Err("Shell 菜单项目数量无效".into());
    }
    let mut items: Vec<IShellItem> = Vec::new();
    for target in targets {
        let name = match target {
            ItemTarget::FileSystem(path) if path.is_absolute() => native_path(path),
            ItemTarget::Shell(id) if id.starts_with("::{") && !id.contains('\0') => wide(id),
            _ => return Err("Shell 菜单项目身份无效".into()),
        };
        if name[..name.len() - 1].contains(&0) {
            return Err("Shell 路径包含空字符".into());
        }
        items.push(unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)? });
    }
    if items.len() == 1 {
        return Ok(unsafe { items[0].BindToHandler(None, &BHID_SFUIObject)? });
    }
    // BHID_SFUIObject only supports a flat array. Refuse the complete mixed
    // selection rather than silently presenting commands for a subset.
    let parent = unsafe { items[0].GetParent()? };
    for item in &items[1..] {
        if unsafe { parent.Compare(&item.GetParent()?, SICHINT_CANONICAL.0 as u32)? } != 0 {
            return Err("跨目录选择暂不支持统一 Shell 菜单；请按原目录分别选择".into());
        }
    }
    let pidls: Vec<_> = items
        .iter()
        .map(|item| unsafe { SHGetIDListFromObject(item).map(Pidl) })
        .collect::<Result<_, _>>()?;
    let pointers: Vec<_> = pidls.iter().map(|p| p.0 as *const ITEMIDLIST).collect();
    let array = unsafe { SHCreateShellItemArrayFromIDLists(&pointers)? };
    Ok(unsafe { array.BindToHandler(None, &BHID_SFUIObject)? })
}

struct Forwarder {
    menu3: Option<IContextMenu3>,
    menu2: Option<IContextMenu2>,
}
struct Subclass {
    window: HWND,
    forwarder: Box<Forwarder>,
}
impl Subclass {
    fn new(window: HWND, menu: &IContextMenu) -> AppResult<Self> {
        let result = Self {
            window,
            forwarder: Box::new(Forwarder {
                menu3: menu.cast().ok(),
                menu2: menu.cast().ok(),
            }),
        };
        let pointer = &*result.forwarder as *const Forwarder as usize;
        if unsafe { SetWindowSubclass(window, Some(forward), pointer, pointer) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(result)
    }
}
impl Drop for Subclass {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(
                self.window,
                Some(forward),
                &*self.forwarder as *const Forwarder as usize,
            );
        }
    }
}
unsafe extern "system" fn forward(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(forward), id);
            return DefSubclassProc(window, message, w, l);
        }
        if matches!(
            message,
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
        ) {
            // The scoped Box outlives TrackPopupMenu and InvokeCommand. Destroy
            // notifications detach the callback; this pointer is never retained.
            let forwarder = &*(data as *const Forwarder);
            if let Some(menu) = &forwarder.menu3 {
                let mut result = ResultValue(0);
                if menu
                    .HandleMenuMsg2(message, Word(w), Long(l), Some(&mut result))
                    .is_ok()
                {
                    return result.0;
                }
            } else if let Some(menu) = &forwarder.menu2 {
                if message != WM_MENUCHAR && menu.HandleMenuMsg(message, Word(w), Long(l)).is_ok() {
                    return if matches!(message, WM_DRAWITEM | WM_MEASUREITEM) {
                        1
                    } else {
                        0
                    };
                }
            }
        }
        DefSubclassProc(window, message, w, l)
    }
}

pub(in crate::platform::windows) enum Outcome {
    Cancelled,
    Invoked,
    Manage,
}

/// The caller holds no application RefCell borrow during the native menu loop.
pub(in crate::platform::windows) fn show(
    window: HWND,
    targets: &[ItemTarget],
    anchor: Option<POINT>,
) -> AppResult<Outcome> {
    let context = bind(targets)?;
    let menu = Menu(unsafe { CreatePopupMenu() });
    if menu.0.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let _subclass = Subclass::new(window, &context)?;
    let extended = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
    unsafe {
        context
            .QueryContextMenu(
                windows::Win32::UI::WindowsAndMessaging::HMENU(menu.0),
                0,
                FIRST,
                LAST,
                if extended {
                    CMF_EXTENDEDVERBS
                } else {
                    CMF_NORMAL
                },
            )
            .ok()?;
        if AppendMenuW(menu.0, MF_SEPARATOR, 0, null()) == 0
            || AppendMenuW(
                menu.0,
                MF_STRING,
                MANAGE as usize,
                wide("整理与布局…").as_ptr(),
            ) == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut point = anchor.unwrap_or_default();
        if anchor.is_none() && GetCursorPos(&mut point) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let choice = TrackPopupMenu(
            menu.0,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            window,
            null(),
        ) as u32;
        if choice == MANAGE {
            return Ok(Outcome::Manage);
        }
        if choice == 0 {
            return Ok(Outcome::Cancelled);
        }
        if !(FIRST..=LAST).contains(&choice) || IsWindow(window) == 0 {
            return Err("Shell 菜单宿主或命令已失效".into());
        }
        let offset = (choice - FIRST) as usize;
        let mut command = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            // SDK CMIC_MASK_UNICODE is an alias of SEE_MASK_UNICODE.
            fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
            hwnd: Window(window),
            lpVerb: PCSTR(offset as *const u8),
            lpVerbW: PCWSTR(offset as *const u16),
            nShow: SW_SHOWNORMAL,
            ptInvoke: windows::Win32::Foundation::POINT {
                x: point.x,
                y: point.y,
            },
            ..Default::default()
        };
        if GetKeyState(VK_CONTROL as i32) < 0 {
            command.fMask |= CMIC_MASK_CONTROL_DOWN;
        }
        if GetKeyState(VK_SHIFT as i32) < 0 {
            command.fMask |= CMIC_MASK_SHIFT_DOWN;
        }
        context.InvokeCommand((&command as *const CMINVOKECOMMANDINFOEX).cast())?;
    }
    Ok(Outcome::Invoked)
}

use crate::application::AppResult;
use std::{cell::Cell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

pub const HOST_CHANGED: u32 = WM_APP + 1;
pub const FOREGROUND_CHANGED: u32 = WM_APP + 7;
// WinEvent has no user-data argument. The registration thread alone owns this
// routing cell, and the RAII registration clears it before the controller dies.
thread_local! { static TARGET: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) }; }

pub struct HostEvents([HWINEVENTHOOK; 2]);
impl HostEvents {
    pub fn register(controller: HWND) -> AppResult<Self> {
        TARGET.with(|target| target.set(controller));
        // SAFETY: out-of-context events are dispatched on this message-loop thread.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_HIDE,
                null_mut(),
                Some(event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_null() {
            TARGET.with(|t| t.set(null_mut()));
            return Err(std::io::Error::last_os_error().into());
        }
        let foreground = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if foreground.is_null() {
            unsafe {
                UnhookWinEvent(hook);
            }
            TARGET.with(|t| t.set(null_mut()));
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self([hook, foreground]))
    }
}
impl Drop for HostEvents {
    fn drop(&mut self) {
        // SAFETY: this object owns the hook, called on the registration thread.
        unsafe {
            for hook in self.0 {
                UnhookWinEvent(hook);
            }
        }
        TARGET.with(|t| t.set(null_mut()));
    }
}

unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        TARGET.with(|target| unsafe {
            if !target.get().is_null() {
                PostMessageW(target.get(), FOREGROUND_CHANGED, 0, 0);
            }
        });
        return;
    }
    if object != OBJID_WINDOW || child != 0 || window.is_null() {
        return;
    }
    let mut name = [0u16; 64];
    // SAFETY: bounded stack buffer; stale windows yield zero without dereferencing HWND.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    let class = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    if matches!(class.as_str(), "WorkerW" | "Progman" | "SHELLDLL_DefView") {
        TARGET.with(|target| {
            let controller = target.get();
            if !controller.is_null() {
                // SAFETY: posts only a notification to the live private controller.
                unsafe {
                    PostMessageW(controller, HOST_CHANGED, 0, 0);
                }
            }
        });
    }
}

//! Notification ownership is confined to the controller's message thread.
use crate::application::AppResult;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::WM_APP},
};
pub(super) const MESSAGE: u32 = WM_APP + 10;
pub(super) struct ShellChanges(u32);
impl ShellChanges {
    pub fn register(controller: HWND) -> AppResult<Self> {
        let entry = SHChangeNotifyEntry {
            pidl: null_mut(),
            fRecursive: 0,
        };
        let events = SHCNE_CREATE
            | SHCNE_DELETE
            | SHCNE_MKDIR
            | SHCNE_RMDIR
            | SHCNE_RENAMEITEM
            | SHCNE_RENAMEFOLDER
            | SHCNE_UPDATEDIR
            | SHCNE_UPDATEITEM
            | SHCNE_ASSOCCHANGED;
        let id = unsafe {
            SHChangeNotifyRegister(
                controller,
                SHCNRF_ShellLevel | SHCNRF_NewDelivery,
                events as i32,
                MESSAGE,
                1,
                &entry,
            )
        };
        if id == 0 {
            return Err("系统项目变化监听不可用，可从盒子菜单刷新".into());
        }
        Ok(Self(id))
    }
    pub fn acknowledge(w: WPARAM, l: LPARAM) {
        unsafe {
            let mut items = null_mut();
            let mut event = 0;
            let lock = SHChangeNotification_Lock(w as HANDLE, l as u32, &mut items, &mut event);
            // Only invalidate the snapshot; no shared-memory pointers escape.
            if !lock.is_null() {
                SHChangeNotification_Unlock(lock);
            }
        }
    }
}
impl Drop for ShellChanges {
    fn drop(&mut self) {
        unsafe {
            SHChangeNotifyDeregister(self.0);
        }
    }
}

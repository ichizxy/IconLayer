use super::wide;
use crate::application::AppResult;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
    UI::WindowsAndMessaging::*,
};

pub const CLASS: &str = "DesktopOrganizer.Prototype.v1";
pub const CONTROLLER: &str = "Desktop Organizer controller";
const MUTEX: &str = "Local\\DesktopOrganizer.Instance.v1";

pub struct Instance(HANDLE);
impl Instance {
    pub fn acquire() -> AppResult<Self> {
        // SAFETY: Windows copies the terminated name; handle ownership is local.
        unsafe {
            let handle = CreateMutexW(null(), 0, wide(MUTEX).as_ptr());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                return Err(
                    "桌面整理工具正在运行或恢复图标；请从菜单退出或使用 --quit，恢复期间请稍后重试"
                        .into(),
                );
            }
            Ok(Self(handle))
        }
    }

    /// The recovery process keeps the same kernel object alive after its parent
    /// exits, preventing a new instance from racing the old interval's restore.
    pub(super) fn retain() -> AppResult<Self> {
        // SAFETY: opens only our existing session-local mutex; owns this handle.
        let handle = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(MUTEX).as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(handle))
    }
}
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: releases the uniquely owned kernel handle, not any other process.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub fn quit() -> AppResult<()> {
    // SAFETY: exact private controller class/title; no Explorer messages are sent.
    unsafe {
        let mut window = FindWindowW(wide(CLASS).as_ptr(), wide(CONTROLLER).as_ptr());
        if window.is_null() {
            window = FindWindowW(
                wide("DesktopOrganizer.Workspace.Controller.v1").as_ptr(),
                wide(CONTROLLER).as_ptr(),
            );
        }
        if window.is_null() {
            window = FindWindowW(
                wide("DesktopOrganizer.NativeFilterPreview.v1").as_ptr(),
                wide("原生集合预览（只读，× 退出）").as_ptr(),
            );
        }
        if window.is_null() {
            return Err("没有运行中的桌面整理工具".into());
        }
        if PostMessageW(window, WM_CLOSE, 0, 0) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(())
}

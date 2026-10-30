use super::wide;
use crate::application::AppResult;
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

pub(super) const MESSAGE: u32 = WM_APP + 8;
#[derive(Clone, Copy)]
pub(super) enum Command {
    Settings,
    NewClassification,
    NewDirectory,
    NewDock,
    ToggleBoxes,
    ToggleEnabled,
    Rules,
    Exit,
}

pub(super) struct Tray {
    data: NOTIFYICONDATAW,
}
impl Tray {
    pub fn new(controller: HWND) -> AppResult<Self> {
        let mut data: NOTIFYICONDATAW = unsafe { zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = controller;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = MESSAGE;
        // Shared system icon: do not DestroyIcon it.
        data.hIcon = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
        for (to, from) in data.szTip.iter_mut().zip(wide("桌面整理 · 右键打开菜单")) {
            *to = from;
        }
        let mut tray = Self { data };
        tray.reinstall()?;
        Ok(tray)
    }
    pub fn reinstall(&mut self) -> AppResult<()> {
        unsafe {
            // Explorer owns the visible entry. TaskbarCreated requires adding it again.
            Shell_NotifyIconW(NIM_DELETE, &self.data);
            if Shell_NotifyIconW(NIM_ADD, &self.data) == 0 {
                return Err("无法创建系统托盘入口".into());
            }
            self.data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if Shell_NotifyIconW(NIM_SETVERSION, &self.data) == 0 {
                return Err("无法设置托盘通知版本".into());
            }
        }
        Ok(())
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.data);
        }
    }
}

pub(super) fn command(
    controller: HWND,
    event: LPARAM,
    enabled: bool,
    shown: bool,
) -> Option<Command> {
    let event = event as u32 & 0xffff;
    if event == NIN_SELECT || event == NIN_SELECT | NINF_KEY {
        return Some(Command::Settings);
    }
    if event != WM_CONTEXTMENU {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        for (id, text, flags) in [
            (1, "设置…", MF_STRING),
            (6, "新建分类盒子…", MF_STRING),
            (7, "映射目录…", MF_STRING),
            (8, "新建 Dock…", MF_STRING),
            (
                2,
                if shown {
                    "隐藏盒子"
                } else {
                    "显示盒子"
                },
                MF_STRING | if enabled { 0 } else { MF_GRAYED },
            ),
            (
                3,
                if enabled {
                    "停用整理（恢复系统图标）"
                } else {
                    "启用整理"
                },
                MF_STRING,
            ),
            (4, "分类规则…", MF_STRING),
            (5, "退出", MF_STRING),
        ] {
            AppendMenuW(menu, flags, id, wide(text).as_ptr());
        }
        let mut point: POINT = zeroed();
        GetCursorPos(&mut point);
        SetForegroundWindow(controller);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            controller,
            null(),
        );
        DestroyMenu(menu);
        PostMessageW(controller, WM_NULL, 0, 0);
        match choice {
            1 => Some(Command::Settings),
            6 => Some(Command::NewClassification),
            7 => Some(Command::NewDirectory),
            8 => Some(Command::NewDock),
            2 => Some(Command::ToggleBoxes),
            3 => Some(Command::ToggleEnabled),
            4 => Some(Command::Rules),
            5 => Some(Command::Exit),
            _ => None,
        }
    }
}

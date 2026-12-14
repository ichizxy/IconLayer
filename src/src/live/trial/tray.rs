//! Both desktop modes own this hidden popup on their UI thread. Shell callbacks never
//! enter the desktop surface's input filter or perform recovery themselves.
use super::error;
use crate::{AppResult, pixels::Dib};
use std::{cell::Cell, io::Write};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::CreateBitmap,
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{Owned, PCWSTR, w},
};

const REVIEW: PCWSTR = w!("RustIconLayer.TestDesktop.Tray");
const DAILY: PCWSTR = w!("RustIconLayer.Desktop.Tray");
const TARGET: PCWSTR = w!("RustIconLayer.Tray.Target");
const MENU: PCWSTR = w!("RustIconLayer.Tray.Menu");
const CALLBACK: u32 = WM_APP + 1;
const ICON: u32 = 1;
const EXIT: u32 = 1;
const SETTINGS: u32 = 2;
pub(crate) const OPEN_SETTINGS: u32 = WM_APP + 0x5a4;
pub(crate) const SYSTEM_CHANGE: u32 = WM_APP + 0x5a5;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

// TrackPopupMenu runs a nested pump. The surface timer continues polling
// its session there and can cancel this menu before posting WM_QUIT.
thread_local! { static TRACKING: Cell<Option<HWND>> = const { Cell::new(None) }; }

pub(crate) fn tracking(surface: HWND) -> bool {
    TRACKING.get() == Some(surface)
}

#[cfg(test)]
pub(crate) fn highlighted(owner: HWND, settings: bool) -> bool {
    unsafe {
        let menu = HMENU(GetPropW(owner, MENU).0);
        let state = GetMenuState(menu, if settings { SETTINGS } else { EXIT }, MF_BYCOMMAND);
        state != u32::MAX && state & MF_HILITE.0 != 0
    }
}

// Neither a native callback nor a destructor may panic over a closed pipe.
fn event(hwnd: HWND, name: &str) {
    let scope = if super::is_class(hwnd, DAILY) {
        "desktop"
    } else {
        "trial"
    };
    let _ = writeln!(
        std::io::stdout(),
        r#"{{"{scope}":"tray","event":"{name}"}}"#
    );
}

#[derive(Clone, Copy)]
pub(crate) enum Purpose {
    Daily,
    Review,
}

pub(crate) struct Tray {
    hwnd: HWND,
    menu: Owned<HMENU>,
    purpose: Purpose,
    added: Cell<bool>,
}

fn identity(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON,
        ..Default::default()
    }
}

impl Tray {
    pub(crate) fn new(surface: HWND, purpose: Purpose) -> AppResult<Self> {
        unsafe {
            let menu = tray_menu(purpose).map_err(error)?;
            let instance = GetModuleHandleW(None).map_err(error)?.into();
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(callback),
                lpszClassName: match purpose {
                    Purpose::Daily => DAILY,
                    Purpose::Review => REVIEW,
                },
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("无法注册托盘窗口".into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.lpszClassName,
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(error)?;
            let tray = Self {
                hwnd,
                menu,
                purpose,
                added: Cell::new(false),
            };
            SetPropW(hwnd, TARGET, Some(HANDLE(surface.0))).map_err(error)?;
            SetPropW(hwnd, MENU, Some(HANDLE(tray.menu.0))).map_err(error)?;
            Ok(tray)
        }
    }

    // Disabling this top-level window for a Shell dialog leaves both the
    // mounted child and Explorer's host enabled for the recovery guard.
    pub(crate) fn owner(&self) -> HWND {
        self.hwnd
    }

    #[cfg(test)]
    pub(crate) fn test_context(&self) {
        // Deliver the v4 right-click notification to this unpublished
        // private-desktop tray only. Do not register a taskbar icon.
        assert!(crate::check::isolated() && !self.added.get());
        unsafe {
            SendMessageW(
                self.hwnd,
                CALLBACK,
                Some(WPARAM(80 | 160 << 16)),
                Some(LPARAM(((ICON << 16) | WM_CONTEXTMENU) as isize)),
            );
        }
    }

    pub(crate) fn publish(&self) -> AppResult<()> {
        unsafe {
            let icon = desktop_icon(GetSystemMetrics(SM_CXSMICON).clamp(16, 128))?;
            let mut data = identity(self.hwnd);
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = *icon;
            let mut tip = [0; 128];
            let label = match self.purpose {
                Purpose::Daily => "桌面图标 · 真实操作",
                Purpose::Review => "桌面图标测试",
            };
            for (slot, c) in tip.iter_mut().zip(label.encode_utf16()) {
                *slot = c;
            }
            data.szTip = tip;
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
                return Err("无法添加托盘图标，请检查 Windows 任务栏后重试".into());
            }
            self.added.set(true);
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
                return Err("无法启用托盘菜单".into());
            }
            event(self.hwnd, "ready");
            Ok(())
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = RemovePropW(self.hwnd, TARGET);
            let _ = RemovePropW(self.hwnd, MENU);
            if self.added.get() {
                let removed = Shell_NotifyIconW(NIM_DELETE, &identity(self.hwnd)).as_bool();
                event(self.hwnd, if removed { "removed" } else { "remove_failed" });
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn tray_menu(purpose: Purpose) -> windows::core::Result<Owned<HMENU>> {
    unsafe {
        let menu = Owned::new(CreatePopupMenu()?);
        if matches!(purpose, Purpose::Daily) {
            AppendMenuW(*menu, MF_STRING, SETTINGS as usize, w!("设置…"))?;
            AppendMenuW(*menu, MF_SEPARATOR, 0, None)?;
        }
        AppendMenuW(*menu, MF_STRING, EXIT as usize, w!("退出并恢复桌面"))?;
        SetMenuDefaultItem(*menu, EXIT, 0)?;
        Ok(menu)
    }
}

// Version 4 packs the icon ID and event in LPARAM and signed screen
// coordinates in WPARAM. Do not handle the duplicate raw mouse messages.
fn activation(w: WPARAM, l: LPARAM) -> Option<POINT> {
    let event = l.0 as u32;
    (event >> 16 == ICON && matches!(event & 0xffff, NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU))
        .then_some(POINT {
            x: w.0 as i16 as i32,
            y: (w.0 >> 16) as i16 as i32,
        })
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // Broadcasts target top-level windows. WM_SETTINGCHANGE is a
        // synchronous message even with a null string. Post a pointer-free
        // private notification to the child, not the broadcast itself.
        WM_SETTINGCHANGE | WM_FONTCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED
        | WM_DISPLAYCHANGE
            if super::is_class(hwnd, DAILY) =>
        unsafe {
            let surface = HWND(GetPropW(hwnd, TARGET).0);
            if GetWindowThreadProcessId(surface, None) == GetCurrentThreadId() {
                let _ = if msg == WM_DISPLAYCHANGE {
                    PostMessageW(Some(surface), msg, w, l)
                } else {
                    PostMessageW(Some(surface), SYSTEM_CHANGE, WPARAM(msg as _), LPARAM(0))
                };
            }
            LRESULT(0)
        },
        CALLBACK => {
            if let Some(at) = activation(w, l) {
                popup(hwnd, at);
            }
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

fn popup(hwnd: HWND, mut at: POINT) {
    unsafe {
        let menu = HMENU(GetPropW(hwnd, MENU).0);
        let surface = HWND(GetPropW(hwnd, TARGET).0);
        if menu.is_invalid()
            || TRACKING.get().is_some()
            || GetWindowThreadProcessId(surface, None) != GetCurrentThreadId()
        {
            return;
        }
        if (at.x, at.y) == (-1, -1) {
            let id = NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: hwnd,
                uID: ICON,
                ..Default::default()
            };
            if let Ok(rect) = Shell_NotifyIconGetRect(&id) {
                at = POINT {
                    x: (rect.left + rect.right) / 2,
                    y: rect.top,
                };
            } else {
                let _ = GetCursorPos(&mut at);
            }
        }
        let _ = SetForegroundWindow(hwnd);
        let command = track(hwnd, menu, surface, at);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        if command == SETTINGS && super::is_class(hwnd, DAILY) {
            // Finish native menu tracking before entering the editor. The
            // child keeps ownership of session checks, apply and shutdown.
            if GetWindowThreadProcessId(surface, None) == GetCurrentThreadId() {
                let _ = PostMessageW(Some(surface), OPEN_SETTINGS, WPARAM(0), LPARAM(0));
            }
        } else if command == EXIT {
            event(hwnd, "exit");
            if GetWindowThreadProcessId(surface, None) == GetCurrentThreadId()
                && PostMessageW(Some(surface), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err()
            {
                PostQuitMessage(1);
            }
        } else if GetForegroundWindow() == hwnd {
            let _ = Shell_NotifyIconW(NIM_SETFOCUS, &identity(hwnd));
        }
    }
}

fn track(hwnd: HWND, menu: HMENU, surface: HWND, at: POINT) -> u32 {
    TRACKING.set(Some(surface));
    let command = unsafe {
        TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        )
    };
    TRACKING.set(None);
    command.0 as u32
}

fn sample(u: i32, v: i32) -> u32 {
    let dx = u - u.clamp(32, 96);
    let dy = v - v.clamp(32, 96);
    match (u / 8, v / 8) {
        (4..=11, 5..=8) => 0xff10316c,
        (2..=13, 3..=10) | (7..=8, 11) | (5..=10, 12) => 0xffffffff,
        _ if dx * dx + dy * dy <= 32 * 32 => 0xff2162da,
        _ => 0,
    }
}

// Pixel-aligned at 16 px; supersample the tile at the system tray's scale.
fn desktop_icon(size: i32) -> AppResult<Owned<HICON>> {
    let mut dib = Dib::new(size, size)?;
    for (i, p) in dib.pixels().iter_mut().enumerate() {
        let x = i as i32 % size;
        let y = i as i32 / size;
        let mut channels = [0u32; 4];
        for dy in 0..4 {
            for dx in 0..4 {
                let u = (x * 8 + dx * 2 + 1) * 128 / (size * 8);
                let v = (y * 8 + dy * 2 + 1) * 128 / (size * 8);
                for (sum, c) in channels.iter_mut().zip(sample(u, v).to_le_bytes()) {
                    *sum += c as u32;
                }
            }
        }
        *p = u32::from_le_bytes(channels.map(|c| ((c + 8) / 16) as u8));
    }
    unsafe {
        let mask = Owned::new(CreateBitmap(size, size, 1, 1, None));
        if mask.is_invalid() {
            return Err("无法创建托盘图标遮罩".into());
        }
        let icon = CreateIconIndirect(&ICONINFO {
            fIcon: true.into(),
            hbmMask: *mask,
            hbmColor: dib.unselect(),
            ..Default::default()
        })
        .map_err(error)?;
        Ok(Owned::new(icon))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_surface_while_tray_expanded() -> AppResult<()> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
        thread_local! { static OPEN: Cell<bool> = const { Cell::new(false) }; }
        unsafe extern "system" fn close(owner: HWND, _: u32, _: usize, _: u32) {
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                let surface = HWND(GetPropW(owner, TARGET).0);
                if GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
                    && gui.flags.contains(GUI_INMENUMODE)
                    && gui.hwndMenuOwner == owner
                    && tracking(surface)
                    && !tracking(owner)
                    && !OPEN.replace(true)
                {
                    SendMessageW(surface, WM_CLOSE, None, None);
                } else {
                    let _ = EndMenu();
                }
            }
        }
        crate::check::menus::private(|| {
            // No Shell_NotifyIcon or foreground changes. The timer closes
            // only this STA's own preview while its tray popup is tracking.
            let item = crate::Item {
                source: std::env::current_exe().unwrap().into_os_string(),
                name: "sample".into(),
            };
            let app = crate::window::Window::new(vec![item], false)?;
            let tray = Tray::new(app.hwnd, Purpose::Daily)?;
            let hwnd = tray.owner();
            unsafe {
                let _ = EnableWindow(hwnd, false);
                assert!(!IsWindowEnabled(hwnd).as_bool() && IsWindowEnabled(app.hwnd).as_bool());
                let _ = EnableWindow(hwnd, true);
                assert_ne!(SetTimer(Some(hwnd), 1, 40, Some(close)), 0);
                let command = track(hwnd, *tray.menu, app.hwnd, POINT { x: 80, y: 160 });
                KillTimer(Some(hwnd), 1).map_err(error)?;
                assert_eq!(command, 0);
                assert!(OPEN.get() && !tracking(app.hwnd));
                let mut quit = MSG::default();
                assert!(PeekMessageW(&mut quit, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
                assert_eq!(quit.wParam.0, 0);
            }
            app.check_error()
        })
    }

    #[test]
    fn mouse_and_keyboard_activate_only_our_icon() {
        let w = WPARAM(0xffec_ff70);
        let event = |msg| LPARAM(((ICON << 16) | msg) as isize);
        for msg in [NIN_SELECT, NIN_KEYSELECT, WM_CONTEXTMENU] {
            let at = activation(w, event(msg)).unwrap();
            assert_eq!((at.x, at.y), (-144, -20));
        }
        assert!(activation(w, LPARAM(NIN_SELECT as isize)).is_none());
        assert!(activation(w, event(WM_MOUSEMOVE)).is_none());
        assert!(activation(w, event(WM_LBUTTONUP)).is_none());
    }

    #[test]
    fn settings_are_daily_only_and_recovery_stays_default() {
        let review = tray_menu(Purpose::Review).unwrap();
        let menu = tray_menu(Purpose::Daily).unwrap();
        unsafe {
            assert_eq!(GetMenuItemCount(Some(*review)), 1);
            assert_eq!(GetMenuDefaultItem(*review, 0, Default::default()), EXIT);
            assert_eq!(GetMenuItemCount(Some(*menu)), 3);
            assert_eq!(GetMenuDefaultItem(*menu, 0, Default::default()), EXIT);
            let mut label = [0; 32];
            let n = GetMenuStringW(*menu, SETTINGS, Some(&mut label), MF_BYCOMMAND);
            assert_eq!(String::from_utf16_lossy(&label[..n as usize]), "设置…");
            let n = GetMenuStringW(*menu, EXIT, Some(&mut label), MF_BYCOMMAND);
            assert_eq!(
                String::from_utf16_lossy(&label[..n as usize]),
                "退出并恢复桌面"
            );
        }
    }
}

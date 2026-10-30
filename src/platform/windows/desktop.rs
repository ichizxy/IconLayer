use super::wide;
use crate::{
    application::AppResult,
    domain::layout::{Monitor, Rect},
};
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use windows_sys::Win32::UI::Shell::GetScaleFactorForMonitor;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
use windows_sys::core::BOOL;

#[derive(Clone, Copy)]
pub struct DesktopHost {
    pub parent: HWND,
    pub icons: HWND,
}

pub fn find_host() -> Option<DesktopHost> {
    // SAFETY: EnumWindows invokes the callback synchronously; result outlives it.
    unsafe {
        let mut result = None;
        EnumWindows(Some(find_callback), &mut result as *mut _ as isize);
        result
    }
}

unsafe extern "system" fn find_callback(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: data points to the live Option supplied by find_host. HWNDs are borrowed.
    unsafe {
        // A file manager or our own hosted Shell view can also create DefView.
        // Only the existing desktop host and Explorer-owned controls qualify.
        let mut class = [0u16; 32];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
        if class != "Progman" && class != "WorkerW" {
            return 1;
        }
        let mut view = null_mut();
        loop {
            view = FindWindowExW(
                window,
                view,
                wide("SHELLDLL_DefView").as_ptr(),
                std::ptr::null(),
            );
            if view.is_null() {
                break;
            }
            let icons = FindWindowExW(
                view,
                null_mut(),
                wide("SysListView32").as_ptr(),
                std::ptr::null(),
            );
            let mut shell_pid = 0;
            let mut view_pid = 0;
            let mut icons_pid = 0;
            GetWindowThreadProcessId(GetShellWindow(), &mut shell_pid);
            GetWindowThreadProcessId(view, &mut view_pid);
            GetWindowThreadProcessId(icons, &mut icons_pid);
            if shell_pid == 0 || view_pid != shell_pid || icons_pid != shell_pid {
                continue;
            }
            *(data as *mut Option<DesktopHost>) = Some(DesktopHost {
                parent: window,
                icons,
            });
            return 0;
        }
        1
    }
}

pub fn monitors() -> Vec<Monitor> {
    let mut result = Vec::new();
    // SAFETY: callback is synchronous and data is a valid exclusive Vec pointer.
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(monitor_callback),
            &mut result as *mut _ as isize,
        );
    }
    result
}

unsafe extern "system" fn monitor_callback(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: Windows supplies a valid monitor; MONITORINFOEXW starts with MONITORINFO.
    unsafe {
        let mut info: MONITORINFOEXW = zeroed();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(monitor, &mut info as *mut _ as *mut MONITORINFO) != 0 {
            let mut dpi_x = 96;
            let mut dpi_y = 96;
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let mut scale = 100;
            if GetScaleFactorForMonitor(monitor, &mut scale) >= 0 {
                dpi_x = scale as u32 * 96 / 100;
            }
            let length = info
                .szDevice
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.szDevice.len());
            (*(data as *mut Vec<Monitor>)).push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice[..length]),
                bounds: rect(info.monitorInfo.rcMonitor),
                work: rect(info.monitorInfo.rcWork),
                dpi: dpi_x,
                primary: info.monitorInfo.dwFlags & 1 != 0,
            });
        }
        1
    }
}

fn rect(r: RECT) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

pub fn diagnose() -> AppResult<()> {
    let host = find_host();
    let display_modes: Vec<_> = monitors().into_iter().map(|monitor| {
        let mut mode: DEVMODEW = unsafe { zeroed() };
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        let found = unsafe { EnumDisplaySettingsW(super::wide(&monitor.name).as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 };
        serde_json::json!({"name": monitor.name, "refresh_hz": if found && mode.dmDisplayFrequency > 1 { Some(mode.dmDisplayFrequency) } else { None }})
    }).collect();
    let values = serde_json::json!({
        "monitors": monitors(),
        "display_modes": display_modes,
        "desktop_host": host.map(|h| h.parent as usize),
        "desktop_icons": host.map(|h| h.icons as usize),
        // SAFETY: IsWindowVisible tolerates a stale HWND and does not mutate it.
        "icons_visible": host.map(|h| unsafe { IsWindowVisible(h.icons) != 0 }),
        "mode": "read-only; no compatibility claim"
    });
    println!("{}", serde_json::to_string_pretty(&values)?);
    Ok(())
}

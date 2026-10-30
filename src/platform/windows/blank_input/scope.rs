use crate::{application::AppResult, domain::desktop_gesture::Point};
use std::path::Path;
use windows_sys::Win32::{Foundation::*, System::Threading::*, UI::WindowsAndMessaging::*};
mod hidden;
pub(super) use hidden::HiddenScope;
/// User32 metadata only. No foreign messages, Shell calls, waits or I/O.
pub(super) fn basic(point: Point) -> Option<(usize, usize, u32)> {
    unsafe {
        let leaf = WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        });
        if leaf.is_null() {
            return None;
        }
        let mut leaf_pid = 0;
        GetWindowThreadProcessId(leaf, &mut leaf_pid);
        if leaf_pid == std::process::id() {
            return None;
        }
        let root = GetAncestor(leaf, GA_ROOT);
        let mut name = [0u16; 16];
        let n = GetClassNameW(root, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
        if name[..n] != [87, 111, 114, 107, 101, 114, 87]
            && name[..n] != [80, 114, 111, 103, 109, 97, 110]
        {
            return None;
        }
        let mut pid = 0;
        let mut explorer = 0;
        GetWindowThreadProcessId(root, &mut pid);
        GetWindowThreadProcessId(GetShellWindow(), &mut explorer);
        (pid != 0 && pid == explorer).then_some((root as usize, leaf as usize, pid))
    }
}
fn wallpaper_process(window: HWND) -> bool {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        let read = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        if read == 0 {
            return false;
        }
        let path = String::from_utf16_lossy(&path[..length as usize]);
        Path::new(&path)
            .file_name()
            .and_then(|p| p.to_str())
            .is_some_and(|n| {
                n.eq_ignore_ascii_case("wallpaper32.exe")
                    || n.eq_ignore_ascii_case("wallpaper64.exe")
            })
    }
}
pub(in crate::platform::windows) fn validate(
    gesture: &super::Gesture,
    reader: &super::super::native_desktop::regions::Reader,
) -> AppResult<bool> {
    unsafe {
        if windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .is_null()
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    let host = super::super::desktop::find_host().ok_or("桌面宿主暂不可用")?;
    if host.icons as usize != gesture.icons {
        return Ok(false);
    }
    let points = gesture.pair.points;
    for (point, leaf) in points.iter().zip(gesture.windows) {
        let Some((root, current, pid)) = basic(*point) else {
            return Ok(false);
        };
        if root as u64 != gesture.pair.surface.id || current != leaf || pid != gesture.explorer {
            return Ok(false);
        }
        let native = unsafe {
            leaf == host.icons as usize
                || leaf == GetParent(host.icons) as usize
                || leaf == host.parent as usize
        };
        if !native && !wallpaper_process(leaf as HWND) {
            return Ok(false);
        }
    }
    let icons_visible = unsafe { IsWindowVisible(host.icons) != 0 };
    let regions = if icons_visible {
        reader.read()?
    } else {
        Vec::new()
    };
    if points
        .iter()
        .any(|point| regions.iter().any(|rect| rect.contains(point.x, point.y)))
    {
        return Ok(false);
    }
    // Revalidate after the accessibility call rather than trusting old HWNDs.
    Ok(unsafe { IsWindowVisible(host.icons) != 0 } == icons_visible
        && points.iter().zip(gesture.windows).all(|(point, leaf)| {
            basic(*point).is_some_and(|(root, current, pid)| {
                root as u64 == gesture.pair.surface.id && current == leaf && pid == gesture.explorer
            })
        }))
}

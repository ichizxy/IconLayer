use crate::application::AppResult;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

#[derive(Debug, serde::Serialize)]
pub struct IconProbe {
    pub size: u32,
    pub nonempty: bool,
    pub gdi_before: u32,
    pub gdi_after: u32,
    pub user_before: u32,
    pub user_after: u32,
}

/// Read-only namespace enumeration and native icon lifetime check; never opens
/// an item and never changes visibility, registry values or user files.
pub fn probe_desktop_items() -> AppResult<serde_json::Value> {
    std::thread::spawn(|| -> AppResult<serde_json::Value> {
        use windows_sys::Win32::System::Threading::{GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources};
        let mut shell = super::shell::WindowsShell::create()?;
        let items = shell.desktop_items()?;
        for item in &items { shell.icon(&item.target, 48)?; }
        let resources = || unsafe { (GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS), GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS)) };
        let before = resources();
        for _ in 0..6 {
            for item in shell.desktop_items()? {
                if item.target.file_path().is_some() { return Err("系统项目枚举混入磁盘文件".into()); }
                let icon = shell.icon(&item.target, 48)?;
                if icon.pixels.len() != 48 * 48 || !icon.pixels.iter().any(|pixel| pixel >> 24 != 0) { return Err("系统项目图标为空".into()); }
            }
        }
        let after = resources();
        if after.0 > before.0 || after.1 > before.1 { return Err(format!("系统项目图标资源增长：{before:?} → {after:?}").into()); }
        Ok(serde_json::json!({"namespace_probe":"passed", "items":items, "gdi_before":before.0,"gdi_after":after.0,"user_before":before.1,"user_after":after.1,"opened_items":false,"files_changed":false}))
    }).join().map_err(|_| "系统项目验证线程异常退出")?
}

/// Isolated worker-side icon check. Never opens the fixture or launches another app.
pub fn probe_file_icon(path: &std::path::Path) -> AppResult<IconProbe> {
    let path = crate::domain::catalog::ItemTarget::FileSystem(path.to_owned());
    std::thread::spawn(move || -> AppResult<IconProbe> {
        use windows_sys::Win32::System::Threading::{
            GR_GDIOBJECTS, GR_USEROBJECTS, GetGuiResources,
        };
        let mut shell = super::shell::WindowsShell::create()?;
        let sizes = [16, 24, 32, 48, 72, 96, 144, 192, 256];
        for size in sizes {
            shell.icon(&path, size)?;
        }
        // SAFETY: read-only current-process resource counters.
        let (gdi_before, user_before) = unsafe {
            (
                GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
                GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
            )
        };
        let mut nonempty = true;
        for size in sizes.into_iter().cycle().take(54) {
            let icon = shell.icon(&path, size)?;
            nonempty &= icon.size == size
                && icon.pixels.len() == (size * size) as usize
                && icon.pixels.iter().any(|pixel| pixel >> 24 != 0);
            nonempty &= icon.pixels.iter().all(|pixel| {
                let alpha = pixel >> 24;
                (pixel & 255) <= alpha
                    && ((pixel >> 8) & 255) <= alpha
                    && ((pixel >> 16) & 255) <= alpha
            });
        }
        let (gdi_after, user_after) = unsafe {
            (
                GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
                GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
            )
        };
        Ok(IconProbe {
            size: 48,
            nonempty,
            gdi_before,
            gdi_after,
            user_before,
            user_after,
        })
    })
    .join()
    .map_err(|_| "图标验证线程异常退出")?
}

/// Read-only process resource probe used by the watcher regression test.
pub fn process_handle_count() -> AppResult<u32> {
    let mut count = 0;
    // SAFETY: pseudo-handle is valid for this process; count is a live out parameter.
    if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(count)
}

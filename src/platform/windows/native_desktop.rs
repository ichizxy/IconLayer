//! The existing Explorer view stays responsible for icon drawing and input.
//! COM calls run on a Shell STA worker; PIDLs never outlive the call/apartment.
use crate::{application::AppResult, domain::catalog::ItemTarget};
pub(super) mod filtered_probe;
mod input_site;
pub(super) mod regions;
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Variant::VARIANT},
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::{Interface, PWSTR},
};

pub(super) fn view() -> AppResult<IShellView> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let dispatch =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        Ok(browser.QueryActiveShellView()?)
    }
}
struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}
struct Text(PWSTR);
impl Drop for Text {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.0.cast())) }
    }
}
fn name(item: &IShellItem) -> AppResult<String> {
    let value = Text(unsafe { item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)? });
    Ok(unsafe { value.0.to_string()? })
}
pub(super) fn layout_snapshot() -> AppResult<std::collections::BTreeMap<String, (i32, i32)>> {
    let folder: IFolderView = view()?.cast()?;
    let desktop: IShellFolder = unsafe { folder.GetFolder()? };
    unsafe {
        (0..folder.ItemCount(SVGIO_ALLVIEW)?)
            .map(|index| {
                let pidl = Pidl(folder.Item(index)?);
                let item: IShellItem = SHCreateItemWithParent(None, &desktop, pidl.0)?;
                let point = folder.GetItemPosition(pidl.0)?;
                Ok((name(&item)?, (point.x, point.y)))
            })
            .collect()
    }
}
fn matches(target: &ItemTarget, name: &str) -> bool {
    match target {
        ItemTarget::FileSystem(path) => path
            .to_string_lossy()
            .replace('/', "\\")
            .eq_ignore_ascii_case(name),
        ItemTarget::Shell(id) => id.eq_ignore_ascii_case(name),
    }
}

/// Only repositions identities that are already members of the real desktop.
/// No file-operation API, synthetic desktop entries or hidden file attributes.
pub(super) fn position(targets: &[ItemTarget], point: (i32, i32)) -> AppResult<()> {
    if targets.is_empty() || targets.len() > 8192 {
        return Err("桌面定位项目数量无效".into());
    }
    let shell_view = view()?;
    let folder: IFolderView = shell_view.cast()?;
    let desktop: IShellFolder = unsafe { folder.GetFolder()? };
    let mut pidls = Vec::new();
    let mut wanted = vec![None; targets.len()];
    unsafe {
        for index in 0..folder.ItemCount(SVGIO_ALLVIEW)? {
            let pidl = Pidl(folder.Item(index)?);
            let item: IShellItem = SHCreateItemWithParent(None, &desktop, pidl.0)?;
            let parsing_name = name(&item)?;
            for (slot, target) in targets.iter().enumerate() {
                if matches(target, &parsing_name) {
                    wanted[slot] = Some(pidls.len());
                }
            }
            pidls.push(pidl);
        }
        let selected = wanted
            .into_iter()
            .map(|index| index.map(|i| pidls[i].0.cast_const()))
            .collect::<Option<Vec<_>>>()
            .ok_or("部分项目不在原生桌面，未更改图标位置")?;
        let host = super::desktop::find_host().ok_or("原生桌面暂不可用")?;
        let mut origin = windows_sys::Win32::Foundation::POINT {
            x: point.0,
            y: point.1,
        };
        if windows_sys::Win32::Graphics::Gdi::ScreenToClient(host.icons, &mut origin) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut spacing = POINT::default();
        folder.GetSpacing(&mut spacing)?;
        let work = super::desktop::monitors()
            .into_iter()
            .find(|m| m.work.contains(point.0, point.1))
            .ok_or("桌面定位不在显示器工作区")?;
        let spacing = (spacing.x.max(32), spacing.y.max(32));
        let rows = ((work.work.y + work.work.height - point.1) / spacing.1).max(1);
        let points: Vec<_> = (0..selected.len() as i32)
            .map(|i| POINT {
                x: origin.x
                    + (i / rows * spacing.0)
                        .min((work.work.x + work.work.width - point.0 - spacing.0).max(0)),
                y: origin.y + i % rows * spacing.1,
            })
            .collect();
        folder.SelectAndPositionItems(
            selected.len() as u32,
            selected.as_ptr(),
            Some(points.as_ptr()),
            SVSI_POSITIONITEM.0 as u32,
        )?;
    }
    Ok(())
}

/// Explicit native roundtrip keeps the exact existing coordinate and selection;
/// this validates the API without moving, deleting or creating desktop files.
pub(super) fn probe_position() -> AppResult<serde_json::Value> {
    std::thread::spawn(|| -> AppResult<serde_json::Value> {
        let _sta = super::shell::WindowsShell::create()?;
        let before = appearance()?;
        let folder: IFolderView = view()?.cast()?;
        if unsafe { folder.ItemCount(SVGIO_ALLVIEW)? } == 0 {
            return Err("没有原生图标可验证定位".into());
        }
        let pidl = Pidl(unsafe { folder.Item(0)? });
        let point = unsafe { folder.GetItemPosition(pidl.0)? };
        unsafe {
            folder.SelectAndPositionItems(
                1,
                &pidl.0.cast_const(),
                Some(&point),
                SVSI_POSITIONITEM.0 as u32,
            )?;
        }
        let after = unsafe { folder.GetItemPosition(pidl.0)? };
        if point != after || appearance()? != before {
            return Err("原生位置往返改变了桌面状态".into());
        }
        Ok(
            serde_json::json!({"native_position_roundtrip":"passed", "same_position":true,
            "appearance_and_selection_unchanged":true,"file_operations":false}),
        )
    })
    .join()
    .map_err(|_| "原生定位检查线程异常")?
}

/// Scalar ListView messages contain no cross-process pointers. The diagnostic
/// never changes colors, styles, selection, visibility, positions or user files.
pub(super) fn appearance() -> AppResult<serde_json::Value> {
    use windows_sys::Win32::UI::{Controls::*, WindowsAndMessaging::*};
    let host = super::desktop::find_host().ok_or("原生桌面暂不可用")?;
    let read = |message| -> AppResult<usize> {
        let mut result = 0;
        if unsafe {
            SendMessageTimeoutW(
                host.icons,
                message,
                0,
                0,
                SMTO_ABORTIFHUNG,
                500,
                &mut result,
            )
        } == 0
        {
            return Err("原生桌面只读消息超时".into());
        }
        Ok(result)
    };
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(host.icons, &mut process) };
    Ok(serde_json::json!({
        "window": host.icons as usize, "process": process,
        "style": unsafe { GetWindowLongPtrW(host.icons, GWL_STYLE) },
        "extended_style": unsafe { GetWindowLongPtrW(host.icons, GWL_EXSTYLE) },
        "list_style": read(LVM_GETEXTENDEDLISTVIEWSTYLE)?,
        "text_color": read(LVM_GETTEXTCOLOR)?, "text_background": read(LVM_GETTEXTBKCOLOR)?,
        "background": read(LVM_GETBKCOLOR)?, "font": read(WM_GETFONT)?,
        "count": read(LVM_GETITEMCOUNT)?, "selected": read(LVM_GETSELECTEDCOUNT)?
    }))
}

/// Import only: unlike position(), this never changes the Explorer view.
pub(super) fn screen_layout_snapshot()
-> AppResult<Vec<crate::domain::desktop_surface::NativeDesktopPosition>> {
    let host = super::desktop::find_host().ok_or("原生桌面暂不可用")?;
    let positions = layout_snapshot()?;
    let mut result = Vec::with_capacity(positions.len());
    for (name, (x, y)) in positions {
        let mut point = windows_sys::Win32::Foundation::POINT { x, y };
        if unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(host.icons, &mut point) } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let path = std::path::PathBuf::from(&name);
        let target = if path.is_absolute() {
            ItemTarget::FileSystem(path)
        } else {
            ItemTarget::Shell(name)
        };
        result.push(crate::domain::desktop_surface::NativeDesktopPosition {
            target,
            x: point.x,
            y: point.y,
        });
    }
    if super::desktop::find_host().is_none_or(|current| current.icons != host.icons) {
        return Err("读取桌面布局期间宿主已变化".into());
    }
    Ok(result)
}

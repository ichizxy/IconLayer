//! Namespace objects remain opaque identities outside the STA Shell adapter.
//! PIDLs/strings allocated by Shell are freed before each worker job returns.
use super::{icons, wide};
use crate::{
    application::{AppResult, ports::IconImage},
    domain::catalog::{Availability, Item, ItemKind, ItemTarget},
};
use std::ptr::{null, null_mut};
use windows::{
    Win32::{
        Foundation::S_FALSE,
        System::{
            Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance, IServiceProvider},
            SystemServices::{SFGAO_FILESYSTEM, SFGAO_HIDDEN},
            Variant::VARIANT,
        },
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::{Interface, PWSTR},
};
use windows_sys::Win32::{
    System::Com::CoTaskMemFree,
    UI::{
        Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
            ShellExecuteExW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(self.0.cast());
        }
    }
}
struct Text(PWSTR);
impl Text {
    fn string(&self) -> AppResult<String> {
        Ok(unsafe { self.0.to_string()? })
    }
}
impl Drop for Text {
    fn drop(&mut self) {
        unsafe {
            CoTaskMemFree(self.0.0.cast());
        }
    }
}
fn parse(id: &str) -> AppResult<Pidl> {
    if !id.starts_with("::{") || id.contains('\0') || id.len() > 32768 {
        return Err("无效的系统项目标识".into());
    }
    let id = wide(id);
    let mut pidl = Pidl(null_mut());
    unsafe {
        SHParseDisplayName(
            windows::core::PCWSTR(id.as_ptr()),
            None,
            &mut pidl.0,
            0,
            None,
        )?;
    }
    if pidl.0.is_null() {
        return Err("系统项目解析返回空标识".into());
    }
    Ok(pidl)
}
pub(super) fn desktop_items() -> AppResult<Vec<Item>> {
    unsafe {
        if crate::platform::windows::desktop::find_host().is_none() {
            return Err("Explorer 桌面暂不可用".into());
        }
        // Enumerate the actual desktop view, not the entire Shell namespace root.
        // The root includes hidden Libraries/Control Panel entries that were never
        // desktop icons. This read-only COM path honors the user's visible set.
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let dispatch =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
        let desktop: IShellFolder = view.GetFolder()?;
        let enumeration: IEnumIDList = view.Items(SVGIO_ALLVIEW)?;
        let mut items = Vec::new();
        loop {
            let mut entry = [null_mut()];
            let mut fetched = 0;
            let result = enumeration.Next(&mut entry, Some(&mut fetched));
            let pidl = Pidl(entry[0]);
            result.ok()?;
            if result == S_FALSE || fetched == 0 {
                break;
            }
            if pidl.0.is_null() {
                return Err("系统桌面枚举返回空项目".into());
            }
            let mut attributes = SFGAO_FILESYSTEM.0 | SFGAO_HIDDEN.0;
            desktop.GetAttributesOf(&[pidl.0.cast_const()], &mut attributes)?;
            if attributes & (SFGAO_FILESYSTEM.0 | SFGAO_HIDDEN.0) != 0 {
                continue;
            }
            let item: IShellItem = SHCreateItemWithParent(None, &desktop, pidl.0)?;
            let id = Text(item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?).string()?;
            // Only namespace identifiers enter this model, never filesystem paths.
            if !id.starts_with("::{") {
                return Err("桌面包含尚不支持的系统项目标识".into());
            }
            let name = Text(item.GetDisplayName(SIGDN_NORMALDISPLAY)?).string()?;
            items.push(Item {
                target: ItemTarget::Shell(id),
                name,
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            });
        }
        items.sort_by_cached_key(|item| (item.name.to_lowercase(), item.target.clone()));
        items.dedup_by(|a, b| a.target == b.target);
        Ok(items)
    }
}
/// Read-only interface discovery; does not change the Explorer desktop view.
pub(super) fn capabilities() -> AppResult<serde_json::Value> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let dispatch =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let report = |result: windows::core::Result<()>| match result {
            Ok(()) => "available".to_owned(),
            Err(error) => format!("{} ({:#x})", error.message(), error.code().0),
        };
        let folder: IFolderView = view.cast()?;
        Ok(serde_json::json!({
            "read_only": true,
            "items": folder.ItemCount(SVGIO_ALLVIEW)?,
            "IFolderView2": report(view.cast::<IFolderView2>().map(|_| ())),
            "IShellFolderView": report(view.cast::<IShellFolderView>().map(|_| ())),
            "IFolderFilterSite": report(view.cast::<IFolderFilterSite>().map(|_| ())),
            "IShellFolderViewDual3": report(view.cast::<IShellFolderViewDual3>().map(|_| ())),
            "background_IShellFolderViewDual3": report(
                view.GetItemObject::<windows::Win32::System::Com::IDispatch>(SVGIO_BACKGROUND)
                    .and_then(|background| background.cast::<IShellFolderViewDual3>())
                    .map(|_| ())
            )
        }))
    }
}
pub(super) fn icon(id: &str, size: u32) -> AppResult<IconImage> {
    let pidl = parse(id)?;
    icons::load_pidl(pidl.0.cast(), size)
}
pub(super) fn open(id: &str) -> AppResult<()> {
    let pidl = parse(id)?;
    let verb = wide("open");
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_IDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb.as_ptr();
    info.lpIDList = pidl.0.cast();
    info.lpFile = null();
    info.nShow = SW_SHOWNORMAL;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

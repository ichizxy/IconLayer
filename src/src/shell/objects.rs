//! Bind every operation to a fresh Shell identity. Absolute PIDLs own their
//! storage; relative children returned by SHBindToParent borrow those PIDLs.
use crate::AppResult;
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::OsStringExt,
    path::Path,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::{Com::*, Ole::IDropTarget, SystemServices::SFGAO_LINK, Variant::VARIANT},
        UI::{
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface},
};

pub fn error(e: windows::core::Error) -> String {
    e.to_string()
}

pub struct Pidl(pub(super) *mut ITEMIDLIST);
impl Pidl {
    pub fn desktop() -> AppResult<Self> {
        unsafe { SHGetSpecialFolderLocation(None, CSIDL_DESKTOP as i32) }
            .map(Self)
            .map_err(error)
    }
    pub fn new(name: &OsStr) -> AppResult<Self> {
        let mut pidl = ptr::null_mut();
        unsafe { SHParseDisplayName(&HSTRING::from(name), None, &mut pidl, 0, None) }
            .map_err(|e| format!("{}: {e}", name.to_string_lossy()))?;
        Ok(Self(pidl))
    }
    pub fn ptr(&self) -> *const ITEMIDLIST {
        self.0
    }
}
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

pub fn desktop_directory(public: bool) -> AppResult<OsString> {
    unsafe {
        let folder = if public {
            FOLDERID_PublicDesktop
        } else {
            FOLDERID_Desktop
        };
        let path = SHGetKnownFolderPath(&folder, KF_FLAG_DONT_VERIFY, None).map_err(error)?;
        let dir = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(dir)
    }
}

pub fn folder(path: &OsStr) -> AppResult<IShellFolder> {
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).map_err(error)?;
        item.BindToHandler(None, &BHID_SFObject).map_err(error)
    }
}

fn selection<T: Interface>(items: &[OsString], owner: HWND) -> AppResult<T> {
    let ids = items
        .iter()
        .map(|p| Pidl::new(p))
        .collect::<AppResult<Vec<_>>>()?;
    let first = ids.first().ok_or("未选择项目")?;
    unsafe {
        let parent = Pidl(ILClone(first.ptr()));
        if parent.0.is_null() || !ILRemoveLastID(Some(parent.0)).as_bool() {
            return Err("无法取得父级 Shell 文件夹".into());
        }
        if ids
            .iter()
            .all(|id| ILIsParent(parent.ptr(), id.ptr(), true).as_bool())
        {
            let folder: IShellFolder = SHBindToParent(first.ptr(), None).map_err(error)?;
            let children: Vec<_> = ids
                .iter()
                .map(|id| ILFindLastID(id.ptr()).cast_const())
                .collect();
            return folder.GetUIObjectOf(owner, &children, None).map_err(error);
        }
        // Desktop selections can span Public, user and virtual folders. Never
        // hand children from another parent to the first IShellFolder.
        let absolute: Vec<_> = ids.iter().map(Pidl::ptr).collect();
        let array = SHCreateShellItemArrayFromIDLists(&absolute).map_err(error)?;
        let handler = if T::IID == IDataObject::IID {
            &BHID_DataObject
        } else {
            &BHID_SFUIObject
        };
        array.BindToHandler(None, handler).map_err(error)
    }
}

pub fn data_object(items: &[OsString], owner: HWND) -> AppResult<IDataObject> {
    selection(items, owner)
}

pub fn drop_target(target: &OsStr, owner: HWND) -> AppResult<IDropTarget> {
    let id = Pidl::new(target)?;
    unsafe {
        let mut child = ptr::null_mut();
        let parent: IShellFolder = SHBindToParent(id.ptr(), Some(&mut child)).map_err(error)?;
        match parent.GetUIObjectOf(owner, &[child], None) {
            Ok(target) => Ok(target),
            Err(e) => {
                // Only a real folder may fall back to its view drop target.
                if !Path::new(target).is_dir() {
                    return Err(error(e));
                }
                folder(target)?.CreateViewObject(owner).map_err(error)
            }
        }
    }
}

pub fn context(
    items: &[OsString],
    preview: Option<&OsStr>,
    owner: HWND,
) -> AppResult<IContextMenu> {
    if !items.is_empty() {
        return selection(items, owner);
    }
    unsafe {
        let background = match preview {
            Some(path) => folder(path)?,
            None => {
                // Only an explicitly attached layer requests Explorer's own
                // background verbs. An isolated window never queries that view.
                if let Ok(menu) = desktop_background() {
                    return Ok(menu);
                }
                SHGetDesktopFolder().map_err(error)?
            }
        };
        background.CreateViewObject(owner).map_err(error)
    }
}

pub fn desktop_folder_menu(owner: HWND) -> AppResult<IContextMenu> {
    unsafe { SHGetDesktopFolder().and_then(|f| f.CreateViewObject(owner)) }.map_err(error)
}

pub fn desktop_background() -> windows::core::Result<IContextMenu> {
    unsafe { desktop_view()?.GetItemObject(SVGIO_BACKGROUND) }
}

pub(crate) fn desktop_view() -> windows::core::Result<IShellView> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let desktop = windows.FindWindowSW(
            &VARIANT::from(CSIDL_DESKTOP as i32),
            &VARIANT::default(),
            SWC_DESKTOP,
            &mut 0,
            SWFO_NEEDDISPATCH,
        )?;
        let services: IServiceProvider = desktop.cast()?;
        let browser: IShellBrowser = services.QueryService(&SID_STopLevelBrowser)?;
        browser.QueryActiveShellView()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Invocation {
    Dispatched,
    Cancelled,
}

impl Invocation {
    // Only interpret the final interactive call. A failed bind, identity
    // check or policy decision is never a dismissal of a Shell dialog.
    pub(crate) fn from_result(result: windows::core::Result<()>) -> AppResult<Self> {
        match result {
            Ok(()) => Ok(Self::Dispatched),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(Self::Cancelled),
            Err(e) => Err(error(e)),
        }
    }
}

/// Use the default verb as registered, not "open", a file extension heuristic
/// or a reconstructed shortcut command line. This also works for virtual PIDLs.
pub fn activate(
    owner: HWND,
    target: &crate::snapshot::Bound,
    check: impl FnOnce() -> AppResult<()>,
) -> AppResult<Invocation> {
    let source = target.source.as_os_str();
    let id = Pidl::new(source)?;
    let path = Path::new(source);
    if path.is_absolute() {
        let item: IShellItem = unsafe { SHCreateItemFromIDList(id.ptr()) }.map_err(error)?;
        if unsafe { item.GetAttributes(SFGAO_LINK) }
            .map_err(error)?
            .contains(SFGAO_LINK)
        {
            let link = unsafe { item.BindToHandler::<_, IShellLinkW>(None, &BHID_SFUIObject) };
            if crate::check::isolated() && link.is_err() {
                return Err("无法解析见证快捷方式".into());
            }
            if let Ok(link) = link {
                // Avoid Shell's interactive missing-target search or link repair.
                unsafe {
                    let flags = SLR_NO_UI | SLR_NOUPDATE | SLR_NOSEARCH | SLR_NOTRACK;
                    let result = (link.vtable().Resolve)(link.as_raw(), owner, flags.0 as u32);
                    if result != windows::Win32::Foundation::S_OK {
                        return Err(format!(
                            "快捷方式目标不可用：{} ({result:?})",
                            path.display()
                        ));
                    }
                }
            }
        }
    }
    // Let negative fixtures exercise real non-interactive link resolution,
    // but pin and verify both link and executable before any launch.
    let _locks = crate::fixture::witness::gate(source)?;
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_UNICODE,
        hwnd: owner,
        lpIDList: id.0.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    check()?;
    target.validate()?;
    Invocation::from_result(unsafe { ShellExecuteExW(&mut info) })
}

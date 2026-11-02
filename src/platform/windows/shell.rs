use super::wide;
pub(super) mod context_menu;
mod icons;
mod namespace;
mod rename;
pub(super) fn desktop_capabilities() -> crate::application::AppResult<serde_json::Value> {
    std::thread::spawn(|| {
        let _shell = WindowsShell::create()?;
        namespace::capabilities()
    })
    .join()
    .map_err(|_| "桌面能力检查线程异常退出")?
}
use crate::application::{
    AppResult,
    ports::{IconImage, ShellAccess},
};
use crate::domain::catalog::{Item, ItemTarget};
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
            CoUninitialize,
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::GUID,
};

fn known_folder(id: &GUID) -> AppResult<PathBuf> {
    let mut value = null_mut();
    // SAFETY: API allocates a terminated UTF-16 string; always release with CoTaskMemFree.
    unsafe {
        let result = SHGetKnownFolderPath(id, 0, null_mut(), &mut value);
        if result < 0 {
            CoTaskMemFree(value.cast());
            return Err(format!("读取已知目录失败 HRESULT {result:#x}").into());
        }
        let mut length = 0;
        while *value.add(length) != 0 {
            length += 1;
        }
        let path = OsString::from_wide(std::slice::from_raw_parts(value, length));
        CoTaskMemFree(value.cast());
        Ok(PathBuf::from(path))
    }
}

fn native_path(path: &Path) -> Vec<u16> {
    // std::fs accepts mixed separators, while Shell parsers are less forgiving.
    let normalized: PathBuf = path.components().collect();
    normalized
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect()
}
pub fn desktop_roots() -> AppResult<Vec<PathBuf>> {
    Ok(vec![
        known_folder(&FOLDERID_Desktop)?,
        known_folder(&FOLDERID_PublicDesktop)?,
    ])
}

fn open(path: &Path) -> AppResult<()> {
    if !path.is_absolute() {
        return Err("拒绝打开非绝对路径".into());
    }
    let value = native_path(path);
    // SAFETY: only an explicitly double-clicked existing mapping is passed to Shell;
    // verb is fixed, no command interpreter or synthesized command line is involved.
    let verb = wide("open");
    let result = unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        // This STA worker has no UI loop. Complete Shell activation here, with
        // errors returned to our UI instead of an unowned shell error dialog.
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        info.lpVerb = verb.as_ptr();
        info.lpFile = value.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        ShellExecuteExW(&mut info)
    };
    if result == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub struct WindowsShell {
    _thread_affinity: std::marker::PhantomData<std::rc::Rc<()>>,
}
impl WindowsShell {
    pub fn create() -> AppResult<Box<dyn ShellAccess>> {
        // SAFETY: constructed and dropped only on the background service thread.
        let result = unsafe {
            CoInitializeEx(
                null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        if result < 0 {
            return Err(format!("Shell COM 初始化失败 {result:#x}").into());
        }
        Ok(Box::new(Self {
            _thread_affinity: std::marker::PhantomData,
        }))
    }
}
impl ShellAccess for WindowsShell {
    fn rename(&mut self, target: &ItemTarget, name: &str) -> AppResult<ItemTarget> {
        rename::apply(target, name)
    }
    fn icon(&mut self, target: &ItemTarget, size: u32) -> AppResult<IconImage> {
        match target {
            ItemTarget::FileSystem(path) => icons::load(path, size),
            ItemTarget::Shell(id) => namespace::icon(id, size),
        }
    }
    fn open(&mut self, target: &ItemTarget) -> AppResult<()> {
        match target {
            ItemTarget::FileSystem(path) => open(path),
            ItemTarget::Shell(id) => namespace::open(id),
        }
    }
    fn desktop_layout(
        &mut self,
    ) -> AppResult<Vec<crate::domain::desktop_surface::NativeDesktopPosition>> {
        super::native_desktop::screen_layout_snapshot()
    }
    fn desktop_items(&mut self) -> AppResult<Vec<Item>> {
        namespace::desktop_items()
    }
    fn position_desktop(&mut self, targets: &[ItemTarget], point: (i32, i32)) -> AppResult<()> {
        super::native_desktop::position(targets, point)
    }
}
impl Drop for WindowsShell {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

//! UI-thread Shell identities, icon rasters, menus, and true folder targets.
use crate::{Result, desktop::{Raster, ShellText}, input::Modifiers};
use std::{os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, POINTL, SIZE},
        Graphics::{Gdi::{DeleteObject, HPALETTE}, Imaging::*},
        System::{Com::*, Ole::*, SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS}},
        UI::{Controls::{IImageList, ILD_TRANSPARENT}, Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*},
    },
    core::{Interface, PCWSTR, PSTR},
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(crate) fn wide(value: &Path) -> Vec<u16> {
    value.as_os_str().encode_wide().chain(Some(0)).collect()
}

fn item(path: &Path) -> Result<IShellItem> {
    // std::fs::canonicalize adds the Win32 verbatim prefix. Shell parsing
    // should use the ordinary DOS path when the fixture is short and local.
    let name = wide(path);
    Ok(unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)? })
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) { unsafe { CoTaskMemFree(Some(self.0.cast())) }; }
}
struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) { unsafe { let _ = DestroyIcon(self.0); } }
}

pub(crate) fn display_name(path: &Path) -> Result<String> {
    let object = item(path)?;
    let name = ShellText(unsafe { object.GetDisplayName(SIGDN_NORMALDISPLAY)? });
    Ok(unsafe { name.0.to_string()? })
}

pub(crate) fn icon(path: &Path, size: i32, wic: &IWICImagingFactory) -> Result<Raster> {
    unsafe {
        let name = wide(path);
        let mut info = SHFILEINFOW::default();
        let mut flags = SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX;
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
            flags |= SHGFI_LINKOVERLAY;
        }
        let ok = SHGetFileInfoW(
            PCWSTR(name.as_ptr()), Default::default(), Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32, flags,
        );
        if ok == 0 {
            return Err(format!("Shell 未返回图标：{}", path.display()).into());
        }
        let icon = Icon(info.hIcon);
        let index = info.iIcon & 0x00ff_ffff;
        let overlay = (info.iIcon as u32 >> 24) & 0x0f;
        let mut lists = Vec::new();
        // Find the nearest native raster at or above the view's physical size;
        // SHIL_LARGE/EXTRALARGE are DPI-sensitive, unlike the jumbo list.
        for kind in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
            if let Ok(list) = SHGetImageList::<IImageList>(kind as i32) {
                let (mut width, mut height) = (0, 0);
                if list.GetIconSize(&mut width, &mut height).is_ok() && width > 0 && height > 0 {
                    lists.push((width, list));
                }
            }
        }
        lists.sort_by_key(|(width, _)| if *width >= size { *width - size } else { 1024 + size - *width });
        let desired = Some(SIZE { cx: size, cy: size });
        // Exact stock-list size preserves the complete native HICON, including
        // its overlay/transparent margins, without a second resampling pass.
        let desired_overlay = flags.contains(SHGFI_LINKOVERLAY);
        for (_, list) in lists.iter().filter(|(width, _)| *width == size) {
            if overlay == 0 && desired_overlay {
                break;
            }
            if let Ok(image) = list.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) {
                let icon = Icon(image);
                let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                return Raster::from_wic(wic, &bitmap.cast()?, desired);
            }
        }
        // ImageFactory picks the closest available resource instead of painting
        // a 32 px Shell raster into a much larger viewport. Link overlays are
        // explicitly composed by the system image list or HICON path below.
        if !desired_overlay && overlay == 0 {
            let factory: IShellItemImageFactory = item(path)?.cast()?;
            if let Ok(image) = factory.GetImage(
                desired.unwrap(), SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            ) {
                let bitmap = wic.CreateBitmapFromHBITMAP(image, HPALETTE::default(), WICBitmapUseAlpha);
                let _ = DeleteObject(image.into());
                if let Ok(bitmap) = bitmap {
                    let raster = Raster::from_wic(wic, &bitmap.cast()?, desired)?;
                    if raster.bytes.chunks_exact(4).any(|pixel| pixel[3] != 0) {
                        return Ok(raster);
                    }
                }
            }
        }
        if overlay != 0 {
            for (_, list) in &lists {
                if let Ok(image) = list.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) {
                    let icon = Icon(image);
                    let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                    return Raster::from_wic(wic, &bitmap.cast()?, desired);
                }
            }
        }
        let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
        Raster::from_wic(wic, &bitmap.cast()?, desired)
    }
}

pub(crate) fn background_menu(view: &IShellView) -> Result<IContextMenu> {
    // SVGIO_BACKGROUND asks the real active desktop view, not the fixture
    // directory provider and not even the Desktop filesystem directory.
    Ok(unsafe { view.GetItemObject(SVGIO_BACKGROUND)? })
}

pub(crate) fn item_menu(window: HWND, paths: &[PathBuf]) -> Result<IContextMenu> {
    let (folder, children, _owners) = siblings(paths)?;
    Ok(unsafe { folder.GetUIObjectOf(window, &children, None)? })
}

fn siblings(paths: &[PathBuf]) -> Result<(IShellFolder, Vec<*const ITEMIDLIST>, Vec<Pidl>)> {
    let parent = paths.first().and_then(|path| path.parent()).ok_or("未选择夹具项目")?;
    if paths.iter().any(|path| path.parent() != Some(parent)) {
        return Err("夹具 Shell 项目必须来自同一目录".into());
    }
    let pidls = paths.iter().map(|path| -> Result<Pidl> {
        Ok(Pidl(unsafe { SHGetIDListFromObject(&item(path)?)? }))
    }).collect::<Result<Vec<_>>>()?;
    let folder: IShellFolder = unsafe { SHBindToParent(pidls[0].0, None)? };
    let children = pidls.iter().map(|pidl| unsafe { ILFindLastID(pidl.0).cast_const() }).collect();
    Ok((folder, children, pidls))
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) { unsafe { let _ = DestroyMenu(self.0); } }
}
struct Forwarder(Option<IContextMenu3>, Option<IContextMenu2>);
struct Subclass(HWND, Box<Forwarder>);
impl Subclass {
    fn new(window: HWND, context: &IContextMenu) -> Result<Self> {
        let forward = Box::new(Forwarder(context.cast().ok(), context.cast().ok()));
        let cookie = &*forward as *const Forwarder as usize;
        if unsafe { SetWindowSubclass(window.0, Some(on_menu), cookie, cookie) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(window, forward))
    }
}
impl Drop for Subclass {
    fn drop(&mut self) {
        unsafe { RemoveWindowSubclass(self.0.0, Some(on_menu), &*self.1 as *const Forwarder as usize); }
    }
}
unsafe extern "system" fn on_menu(
    window: windows_sys::Win32::Foundation::HWND, message: u32, word: usize, long: isize,
    cookie: usize, data: usize,
) -> isize {
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(on_menu), cookie);
        } else if matches!(message, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
            let forward = &*(data as *const Forwarder);
            if let Some(menu) = &forward.0 {
                let mut result = Default::default();
                if menu.HandleMenuMsg2(message, windows::Win32::Foundation::WPARAM(word), windows::Win32::Foundation::LPARAM(long), Some(&mut result)).is_ok() {
                    return result.0;
                }
            } else if let Some(menu) = &forward.1 {
                if message != WM_MENUCHAR && menu.HandleMenuMsg(message, windows::Win32::Foundation::WPARAM(word), windows::Win32::Foundation::LPARAM(long)).is_ok() {
                    return isize::from(matches!(message, WM_DRAWITEM | WM_MEASUREITEM));
                }
            }
        }
        DefSubclassProc(window, message, word, long)
    }
}

pub(crate) fn show_menu(window: HWND, context: IContextMenu, point: POINT, extended: bool) -> Result<Option<String>> {
    const FIRST: u32 = 1;
    const LAST: u32 = 0x6fff;
    unsafe {
        let menu = Menu(CreatePopupMenu()?);
        let _subclass = Subclass::new(window, &context)?;
        context.QueryContextMenu(menu.0, 0, FIRST, LAST, if extended { CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok()?;
        let _ = SetForegroundWindow(window);
        let choice = TrackPopupMenu(menu.0, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, None, window, None).0 as u32;
        if !(FIRST..=LAST).contains(&choice) {
            return Ok(None);
        }
        // The preview leaves Shell labels/structure intact, but never invokes
        // unbounded desktop/extension verbs. The host gates the returned verb.
        let mut name = [0u16; 256];
        let verb = context.GetCommandString((choice - FIRST) as usize, GCS_VERBW, None, PSTR(name.as_mut_ptr().cast()), name.len() as u32);
        if verb.is_err() {
            return Ok(Some(String::new()));
        }
        Ok(Some(String::from_utf16_lossy(&name[..name.iter().position(|v| *v == 0).unwrap_or(name.len())])))
    }
}

pub(crate) struct FolderDrag {
    data: IDataObject,
    target: IDropTarget,
    entered: bool,
}
impl FolderDrag {
    pub fn new(window: HWND, paths: &[PathBuf], folder: &Path) -> Result<Self> {
        let (parent, children, _owners) = siblings(paths)?;
        let (drop_parent, drop_children, _drop_owner) = siblings(&[folder.to_owned()])?;
        unsafe {
            Ok(Self {
                data: parent.GetUIObjectOf(window, &children, None)?,
                target: drop_parent.GetUIObjectOf(window, &drop_children, None)?,
                entered: false,
            })
        }
    }

    pub fn update(&mut self, point: POINT, mods: Modifiers) -> Result<DROPEFFECT> {
        let mut effect = DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK;
        let position = POINTL { x: point.x, y: point.y };
        unsafe {
            if !self.entered {
                self.target.DragEnter(&self.data, mouse_keys(mods, true), position, &mut effect)?;
                self.entered = true;
            } else {
                self.target.DragOver(mouse_keys(mods, true), position, &mut effect)?;
            }
        }
        Ok(effect & (DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK))
    }

    pub fn finish(mut self, point: POINT, mods: Modifiers) -> Result<DROPEFFECT> {
        let mut effect = self.update(point, mods)?;
        if effect != DROPEFFECT_NONE {
            self.entered = false;
            unsafe {
                self.target.Drop(&self.data, mouse_keys(mods, false), POINTL { x: point.x, y: point.y }, &mut effect)?;
            }
        }
        Ok(effect & (DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK))
    }
}

impl Drop for FolderDrag {
    fn drop(&mut self) {
        if self.entered { unsafe { let _ = self.target.DragLeave(); } }
    }
}

fn mouse_keys(mods: Modifiers, pressed: bool) -> MODIFIERKEYS_FLAGS {
    let mut result = MODIFIERKEYS_FLAGS(0);
    if mods.ctrl || mods.alt { result |= MK_CONTROL; }
    if mods.shift || mods.alt { result |= MK_SHIFT; }
    if pressed { result |= MK_LBUTTON; }
    result
}

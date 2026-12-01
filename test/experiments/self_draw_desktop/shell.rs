//! UI-thread Shell identities, icon rasters, menus, and true folder targets.
use crate::{
    Result,
    desktop::{Raster, ShellText},
    input::Modifiers,
};
use std::{
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, HWND, POINT, POINTL, SIZE},
        Graphics::{
            Gdi::{DeleteObject, HPALETTE},
            Imaging::*,
        },
        System::{
            Com::*,
            DataExchange::RegisterClipboardFormatW,
            Memory::*,
            Ole::*,
            SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCSTR, PCWSTR, PSTR},
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(crate) fn wide(value: &Path) -> Vec<u16> {
    // Win32 filenames can accept '/', but Shell parsing names do not always
    // do so. Keep paths built from repo-relative literals out of that trap.
    value
        .components()
        .collect::<PathBuf>()
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect()
}

fn item(path: &Path) -> Result<IShellItem> {
    // std::fs::canonicalize adds the Win32 verbatim prefix. Shell parsing
    // should use the ordinary DOS path when the fixture is short and local.
    let name = wide(path);
    Ok(unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)? })
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}
struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

pub(crate) fn display_name(path: &Path) -> Result<String> {
    let object = item(path)?;
    let name = ShellText(unsafe { object.GetDisplayName(SIGDN_NORMALDISPLAY)? });
    Ok(unsafe { name.0.to_string()? })
}

pub(crate) fn icon(path: &Path, size: i32, wic: &IWICImagingFactory) -> Result<Raster> {
    unsafe {
        let name = wide(path);
        let desired = SIZE { cx: size, cy: size };
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ico"))
        {
            if let Ok(image) = icon_file(PCWSTR(name.as_ptr()), desired, wic) {
                return Ok(image);
            }
        }
        if path.is_dir() {
            // The Shell's desktop folder artwork can include a contents flap.
            // Only use the thumbnail-capable path for folder backgrounds; a
            // document icon should not be replaced by its content preview.
            if let Ok(image) = factory_icon(path, desired, wic, SIIGBF_BIGGERSIZEOK) {
                return Ok(image);
            }
        }
        let mut info = SHFILEINFOW::default();
        let mut flags = SHGFI_ICON | SHGFI_SYSICONINDEX | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX;
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            flags |= SHGFI_LINKOVERLAY;
        }
        let ok = SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            flags,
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
        lists.sort_by_key(|(width, _)| {
            if *width >= size {
                *width - size
            } else {
                1024 + size - *width
            }
        });
        // Exact stock-list size preserves the complete native HICON, including
        // its overlay/transparent margins, without a second resampling pass.
        let desired_overlay = flags.contains(SHGFI_LINKOVERLAY);
        if desired_overlay && overlay != 0 {
            // Explorer's desktop paints the shortcut badge separately from the
            // artwork. Stretching an already overlaid HICON makes its arrow too
            // large when the desktop size lies between Shell image-list tiers.
            if let Ok(image) = icon_with_arrow(&lists, index, overlay, desired, wic) {
                return Ok(image);
            }
        }
        for (_, list) in lists.iter().filter(|(width, _)| *width == size) {
            if overlay == 0 && desired_overlay {
                break;
            }
            if let Ok(image) = list.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) {
                let icon = Icon(image);
                let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                return Raster::from_wic(wic, &bitmap.cast()?, Some(desired));
            }
        }
        // ImageFactory picks the closest available resource instead of painting
        // a 32 px Shell raster into a much larger viewport. Link overlays are
        // explicitly composed by the system image list or HICON path below.
        if !desired_overlay && overlay == 0 {
            if let Ok(image) =
                factory_icon(path, desired, wic, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            {
                return Ok(image);
            }
        }
        if overlay != 0 {
            for (_, list) in &lists {
                if let Ok(image) = list.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) {
                    let icon = Icon(image);
                    let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                    return Raster::from_wic(wic, &bitmap.cast()?, Some(desired));
                }
            }
        }
        let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
        Raster::from_wic(wic, &bitmap.cast()?, Some(desired))
    }
}

fn factory_icon(
    path: &Path,
    size: SIZE,
    wic: &IWICImagingFactory,
    flags: SIIGBF,
) -> Result<Raster> {
    unsafe {
        let factory: IShellItemImageFactory = item(path)?.cast()?;
        let image = factory.GetImage(size, flags)?;
        let bitmap = wic.CreateBitmapFromHBITMAP(image, HPALETTE::default(), WICBitmapUseAlpha);
        let _ = DeleteObject(image.into());
        let raster = Raster::from_wic(wic, &bitmap?.cast()?, Some(size))?;
        if raster.alpha_bounds().is_some() {
            Ok(raster)
        } else {
            Err("Shell 图像为空".into())
        }
    }
}

pub(crate) fn namespace_icon(
    item: &IShellItem,
    edge: i32,
    wic: &IWICImagingFactory,
) -> Result<Raster> {
    let size = SIZE { cx: edge, cy: edge };
    unsafe {
        let pidl = Pidl(SHGetIDListFromObject(item)?);
        let mut info = SHFILEINFOW::default();
        if SHGetFileInfoW(
            PCWSTR(pidl.0.cast()),
            Default::default(),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_ADDOVERLAYS,
        ) == 0
        {
            return Err("Shell 未返回桌面命名空间图标".into());
        }
        let native = Icon(info.hIcon);
        let bmp = wic.CreateBitmapFromHICON(native.0)?;
        Raster::from_wic(wic, &bmp.cast()?, Some(size))
    }
}

fn icon_file(path: PCWSTR, desired: SIZE, wic: &IWICImagingFactory) -> Result<Raster> {
    unsafe {
        let decoder = wic.CreateDecoderFromFilename(
            path,
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let mut best = None;
        for index in 0..decoder.GetFrameCount()?.min(256) {
            let frame = decoder.GetFrame(index)?;
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height)?;
            if width == 0 || height == 0 {
                continue;
            }
            let size = desired.cx as u32;
            let rank = if width >= size {
                width - size
            } else {
                1024 + size - width
            };
            if best.as_ref().is_none_or(|(prior, _)| rank < *prior) {
                best = Some((rank, frame));
            }
        }
        let (_, frame) = best.ok_or("ICO 没有可用图像")?;
        Raster::from_wic(wic, &frame.cast()?, Some(desired))
    }
}

fn icon_with_arrow(
    lists: &[(i32, IImageList)],
    index: i32,
    overlay: u32,
    desired: SIZE,
    wic: &IWICImagingFactory,
) -> Result<Raster> {
    let mut body = None;
    let mut arrow = None;
    let edge = ((desired.cx + 3) / 4).max(8) as usize;
    for (_, list) in lists {
        unsafe {
            if body.is_none() {
                if let Ok(handle) = list.GetIcon(index, ILD_TRANSPARENT.0) {
                    let icon = Icon(handle);
                    let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                    body = Some(Raster::from_wic(wic, &bitmap.cast()?, Some(desired))?);
                }
            }
            let Ok(arrow_index) = list.GetOverlayImage(overlay as i32) else {
                continue;
            };
            let Ok(handle) = list.GetIcon(arrow_index, ILD_TRANSPARENT.0) else {
                continue;
            };
            let icon = Icon(handle);
            let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
            let raster = Raster::from_wic(wic, &bitmap.cast()?, None)?;
            if let Some(bounds) = raster.alpha_bounds() {
                let distance = ((bounds.right - bounds.left).max(bounds.bottom - bounds.top)
                    as usize)
                    .abs_diff(edge);
                if arrow.as_ref().is_none_or(|(prior, _, _)| distance < *prior) {
                    arrow = Some((distance, raster, bounds));
                }
            }
        }
    }
    let mut body = body.ok_or("系统图像列表没有快捷方式图案")?;
    let (_, badge, bounds) = arrow.ok_or("系统图像列表没有快捷方式角标")?;
    let (source_w, source_h) = (
        (bounds.right - bounds.left) as usize,
        (bounds.bottom - bounds.top) as usize,
    );
    let pitch = body.width as usize * 4;
    let bottom = body.height as usize - edge;
    for y in 0..edge {
        for x in 0..edge {
            // Scale only the alpha-trimmed badge. All other icon pixels remain
            // unchanged, and BGRA color and alpha are interpolated together.
            let sample = |dest: usize, source: usize| {
                (((dest as f32 + 0.5) * source as f32 / edge as f32) - 0.5)
                    .clamp(0., (source - 1) as f32)
            };
            let (sx, sy) = (sample(x, source_w), sample(y, source_h));
            let (x0, y0) = (sx as usize, sy as usize);
            let (x1, y1) = ((x0 + 1).min(source_w - 1), (y0 + 1).min(source_h - 1));
            let (fx, fy) = (sx.fract(), sy.fract());
            let alpha = |x: usize, y: usize, channel: usize| {
                let offset =
                    ((y + bounds.top as usize) * badge.width as usize + x + bounds.left as usize)
                        * 4;
                badge.bytes[offset + channel] as f32
            };
            let channels = [0, 1, 2, 3].map(|channel| {
                let top = alpha(x0, y0, channel) * (1. - fx) + alpha(x1, y0, channel) * fx;
                let bottom = alpha(x0, y1, channel) * (1. - fx) + alpha(x1, y1, channel) * fx;
                (top * (1. - fy) + bottom * fy).round() as u16
            });
            let i = (bottom + y) * pitch + x * 4;
            for (channel, front) in channels.into_iter().enumerate() {
                body.bytes[i + channel] = (front
                    + (u16::from(body.bytes[i + channel]) * (255 - channels[3]) + 127) / 255)
                    .min(255) as u8;
            }
        }
    }
    Ok(body)
}

pub(crate) fn background_menu(window: HWND) -> Result<IContextMenu> {
    // The active Explorer view's IContextMenu cannot be marshaled across
    // processes. The Desktop namespace root exposes the background handler
    // in-process. Do not bind FOLDERID_DesktopDirectory or the fixture path.
    Ok(unsafe { SHGetDesktopFolder()?.CreateViewObject(window)? })
}

pub(crate) fn item_menu(window: HWND, paths: &[PathBuf]) -> Result<IContextMenu> {
    let (folder, children, _owners) = siblings(paths)?;
    Ok(unsafe { folder.GetUIObjectOf(window, &children, None)? })
}

pub(crate) fn desktop_item_menu(window: HWND, items: &[IShellItem]) -> Result<IContextMenu> {
    let pidls = items
        .iter()
        .map(|item| Ok(Pidl(unsafe { SHGetIDListFromObject(item)? })))
        .collect::<Result<Vec<_>>>()?;
    if let [one] = &pidls[..] {
        let mut child = std::ptr::null_mut();
        let parent: IShellFolder = unsafe { SHBindToParent(one.0, Some(&mut child))? };
        return Ok(unsafe { parent.GetUIObjectOf(window, &[child.cast_const()], None)? });
    }
    let ids: Vec<_> = pidls.iter().map(|pidl| pidl.0.cast_const()).collect();
    let items = unsafe { SHCreateShellItemArrayFromIDLists(&ids)? };
    Ok(unsafe { items.BindToHandler(None, &BHID_SFUIObject)? })
}

pub(crate) fn open_namespace(window: HWND, item: &IShellItem) -> Result<()> {
    use windows_sys::Win32::UI::Shell as sys;
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    let mut request = sys::SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<sys::SHELLEXECUTEINFOW>() as u32,
        hwnd: window.0,
        fMask: sys::SEE_MASK_IDLIST | sys::SEE_MASK_NOASYNC | sys::SEE_MASK_FLAG_NO_UI,
        lpVerb: windows::core::w!("open").as_ptr(),
        lpIDList: pidl.0.cast(),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if unsafe { sys::ShellExecuteExW(&mut request) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

fn siblings(paths: &[PathBuf]) -> Result<(IShellFolder, Vec<*const ITEMIDLIST>, Vec<Pidl>)> {
    let parent = paths
        .first()
        .and_then(|path| path.parent())
        .ok_or("未选择夹具项目")?;
    if paths.iter().any(|path| path.parent() != Some(parent)) {
        return Err("夹具 Shell 项目必须来自同一目录".into());
    }
    let pidls = paths
        .iter()
        .map(|path| -> Result<Pidl> { Ok(Pidl(unsafe { SHGetIDListFromObject(&item(path)?)? })) })
        .collect::<Result<Vec<_>>>()?;
    let folder: IShellFolder = unsafe { SHBindToParent(pidls[0].0, None)? };
    let children = pidls
        .iter()
        .map(|pidl| unsafe { ILFindLastID(pidl.0).cast_const() })
        .collect();
    Ok((folder, children, pidls))
}

struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}
const FIRST_COMMAND: u32 = 1;
const LAST_COMMAND: u32 = 0x6fff;

#[derive(Clone, Copy, Default)]
pub(crate) struct MenuAccess {
    pub open: bool,
    pub properties: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum MenuChoice {
    Dismissed,
    Blocked,
    Open,
    Properties(PropertiesCommand),
}

#[derive(Clone, Copy)]
pub(crate) struct PropertiesCommand(usize);

fn classify(context: &IContextMenu, id: u32, access: MenuAccess) -> MenuChoice {
    if !(FIRST_COMMAND..=LAST_COMMAND).contains(&id) || (!access.open && !access.properties) {
        return MenuChoice::Blocked;
    }
    let offset = (id - FIRST_COMMAND) as usize;
    let verb = |value: &str| {
        if access.open && value.eq_ignore_ascii_case("open") {
            MenuChoice::Open
        } else if access.properties && value.eq_ignore_ascii_case("properties") {
            MenuChoice::Properties(PropertiesCommand(offset))
        } else {
            MenuChoice::Blocked
        }
    };
    unsafe {
        let mut wide = [0u16; 128];
        if context
            .GetCommandString(
                offset,
                GCS_VERBW,
                None,
                PSTR(wide.as_mut_ptr().cast()),
                wide.len() as u32,
            )
            .is_ok()
        {
            let text = String::from_utf16_lossy(
                &wide[..wide.iter().position(|v| *v == 0).unwrap_or(wide.len())],
            );
            if !text.is_empty() {
                return verb(&text);
            }
        }
        // Some installed handlers only advertise an ANSI canonical verb.
        // The supported verbs are ASCII; visible menu labels are never used
        // to decide what may execute.
        let mut ansi = [0u8; 128];
        if context
            .GetCommandString(
                offset,
                GCS_VERBA,
                None,
                PSTR(ansi.as_mut_ptr()),
                ansi.len() as u32,
            )
            .is_ok()
        {
            if let Ok(text) = std::str::from_utf8(
                &ansi[..ansi.iter().position(|v| *v == 0).unwrap_or(ansi.len())],
            ) {
                return verb(text);
            }
        }
    }
    MenuChoice::Blocked
}

fn restrict(menu: HMENU, describe: &impl Fn(u32) -> MenuChoice, depth: u8) {
    if depth == 32 {
        return;
    }
    unsafe {
        for pos in 0..GetMenuItemCount(Some(menu)).max(0) as u32 {
            let mut item = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU,
                ..Default::default()
            };
            if GetMenuItemInfoW(menu, pos, true, &mut item).is_err()
                || item.fType.contains(MFT_SEPARATOR)
            {
                continue;
            }
            if !item.hSubMenu.is_invalid() {
                restrict(item.hSubMenu, describe, depth + 1);
            } else if matches!(describe(item.wID), MenuChoice::Blocked) {
                // Preserve the provider's label, icons, and owner-drawn
                // payload. Windows passes the disabled state to its draw code.
                let _ = EnableMenuItem(menu, pos, MF_BYPOSITION | MF_GRAYED);
            }
        }
    }
}

fn contains_popup(menu: HMENU, wanted: HMENU, depth: u8) -> bool {
    if menu == wanted {
        return true;
    }
    if depth == 32 {
        return false;
    }
    unsafe {
        (0..GetMenuItemCount(Some(menu))).any(|pos| {
            let child = GetSubMenu(menu, pos);
            !child.is_invalid() && contains_popup(child, wanted, depth + 1)
        })
    }
}

fn enabled_leaf(menu: HMENU, wanted: u32, depth: u8) -> bool {
    if depth == 32 {
        return false;
    }
    unsafe {
        (0..GetMenuItemCount(Some(menu)).max(0) as u32).any(|pos| {
            let mut item = MENUITEMINFOW {
                cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
                ..Default::default()
            };
            GetMenuItemInfoW(menu, pos, true, &mut item).is_ok()
                && item.fState.0 & MFS_DISABLED.0 == 0
                && if item.hSubMenu.is_invalid() {
                    item.wID == wanted
                } else {
                    enabled_leaf(item.hSubMenu, wanted, depth + 1)
                }
        })
    }
}

struct Forwarder {
    context: IContextMenu,
    menu3: Option<IContextMenu3>,
    menu2: Option<IContextMenu2>,
    root: HMENU,
    access: MenuAccess,
}
struct Subclass(HWND, Box<Forwarder>);
impl Subclass {
    fn new(window: HWND, context: &IContextMenu, root: HMENU, access: MenuAccess) -> Result<Self> {
        let forward = Box::new(Forwarder {
            context: context.clone(),
            menu3: context.cast().ok(),
            menu2: context.cast().ok(),
            root,
            access,
        });
        let cookie = &*forward as *const Forwarder as usize;
        if unsafe { SetWindowSubclass(window.0, Some(on_menu), cookie, cookie) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(window, forward))
    }
}
impl Drop for Subclass {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(
                self.0.0,
                Some(on_menu),
                &*self.1 as *const Forwarder as usize,
            );
        }
    }
}
unsafe extern "system" fn on_menu(
    window: windows_sys::Win32::Foundation::HWND,
    message: u32,
    word: usize,
    long: isize,
    cookie: usize,
    data: usize,
) -> isize {
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(on_menu), cookie);
        } else if matches!(
            message,
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
        ) {
            let forward = &*(data as *const Forwarder);
            let handled = if let Some(menu) = &forward.menu3 {
                let mut result = Default::default();
                menu.HandleMenuMsg2(
                    message,
                    windows::Win32::Foundation::WPARAM(word),
                    windows::Win32::Foundation::LPARAM(long),
                    Some(&mut result),
                )
                .ok()
                .map(|_| result.0)
            } else if let Some(menu) = &forward.menu2 {
                if message != WM_MENUCHAR
                    && menu
                        .HandleMenuMsg(
                            message,
                            windows::Win32::Foundation::WPARAM(word),
                            windows::Win32::Foundation::LPARAM(long),
                        )
                        .is_ok()
                {
                    Some(isize::from(matches!(message, WM_DRAWITEM | WM_MEASUREITEM)))
                } else {
                    None
                }
            } else {
                None
            };
            if message == WM_INITMENUPOPUP {
                let popup = HMENU(word as _);
                if contains_popup(forward.root, popup, 0) {
                    // Dynamic submenu entries exist only after the Shell
                    // provider handles WM_INITMENUPOPUP.
                    restrict(
                        popup,
                        &|id| classify(&forward.context, id, forward.access),
                        0,
                    );
                }
            }
            if let Some(result) = handled {
                return result;
            }
        }
        DefSubclassProc(window, message, word, long)
    }
}

pub(crate) fn show_menu(
    window: HWND,
    context: &IContextMenu,
    point: POINT,
    extended: bool,
    access: MenuAccess,
) -> Result<MenuChoice> {
    unsafe {
        let menu = Menu(CreatePopupMenu()?);
        context
            .QueryContextMenu(
                menu.0,
                0,
                FIRST_COMMAND,
                LAST_COMMAND,
                if extended {
                    CMF_EXTENDEDVERBS
                } else {
                    CMF_NORMAL
                },
            )
            .ok()?;
        restrict(menu.0, &|id| classify(context, id, access), 0);
        let _subclass = Subclass::new(window, context, menu.0, access)?;
        let _ = SetForegroundWindow(window);
        let choice = TrackPopupMenu(
            menu.0,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            None,
            window,
            None,
        )
        .0 as u32;
        // Recheck even for a command returned by owner-drawn WM_MENUCHAR.
        Ok(if choice == 0 {
            MenuChoice::Dismissed
        } else if enabled_leaf(menu.0, choice, 0) {
            classify(context, choice, access)
        } else {
            MenuChoice::Blocked
        })
    }
}

impl PropertiesCommand {
    pub fn invoke(self, window: HWND, context: &IContextMenu, point: POINT) -> Result<()> {
        let command = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            // The canonical "properties" was verified in this menu. Invoke
            // that exact offset on the same context, not a guessed menu label.
            fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
            hwnd: window,
            lpVerb: PCSTR(self.0 as *const u8),
            lpVerbW: PCWSTR(self.0 as *const u16),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: point,
            ..Default::default()
        };
        unsafe {
            context.InvokeCommand((&command as *const CMINVOKECOMMANDINFOEX).cast())?;
        }
        Ok(())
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
        let position = POINTL {
            x: point.x,
            y: point.y,
        };
        unsafe {
            if !self.entered {
                self.target
                    .DragEnter(&self.data, mouse_keys(mods, true), position, &mut effect)?;
                self.entered = true;
            } else {
                self.target
                    .DragOver(mouse_keys(mods, true), position, &mut effect)?;
            }
        }
        Ok(effect & (DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK))
    }

    pub fn finish(mut self, point: POINT, mods: Modifiers) -> Result<DROPEFFECT> {
        let mut effect = self.update(point, mods)?;
        if effect != DROPEFFECT_NONE {
            self.entered = false;
            unsafe {
                self.target.Drop(
                    &self.data,
                    mouse_keys(mods, false),
                    POINTL {
                        x: point.x,
                        y: point.y,
                    },
                    &mut effect,
                )?;
            }
            // Explorer optimized moves can set the output effect to NONE to
            // tell the source not to delete. The logical format records what
            // the user actually received, separately from source cleanup.
            if let Some(logical) = data_effect(&self.data, CFSTR_LOGICALPERFORMEDDROPEFFECT)
                .or_else(|| data_effect(&self.data, CFSTR_PERFORMEDDROPEFFECT))
            {
                effect = logical;
            }
        }
        Ok(effect & (DROPEFFECT_MOVE | DROPEFFECT_COPY | DROPEFFECT_LINK))
    }
}

fn data_effect(data: &IDataObject, key: PCWSTR) -> Option<DROPEFFECT> {
    unsafe {
        let format = RegisterClipboardFormatW(key);
        if format == 0 {
            return None;
        }
        let format = FORMATETC {
            cfFormat: format as u16,
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
            ..Default::default()
        };
        let mut medium = data.GetData(&format).ok()?;
        let result = if medium.tymed == TYMED_HGLOBAL.0 as u32 && GlobalSize(medium.u.hGlobal) >= 4
        {
            let memory = GlobalLock(medium.u.hGlobal);
            if memory.is_null() {
                None
            } else {
                let effect = DROPEFFECT(memory.cast::<u32>().read_unaligned());
                let _ = GlobalUnlock(medium.u.hGlobal);
                (effect != DROPEFFECT_NONE).then_some(effect)
            }
        } else {
            None
        };
        ReleaseStgMedium(&mut medium);
        result
    }
}

impl Drop for FolderDrag {
    fn drop(&mut self) {
        if self.entered {
            unsafe {
                let _ = self.target.DragLeave();
            }
        }
    }
}

fn mouse_keys(mods: Modifiers, pressed: bool) -> MODIFIERKEYS_FLAGS {
    let mut result = MODIFIERKEYS_FLAGS(0);
    if mods.ctrl || mods.alt {
        result |= MK_CONTROL;
    }
    if mods.shift || mods.alt {
        result |= MK_SHIFT;
    }
    if pressed {
        result |= MK_LBUTTON;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_namespace_exposes_nonempty_background_commands() {
        unsafe {
            OleInitialize(None).unwrap();
            {
                let context = background_menu(HWND::default()).unwrap();
                let menu = Menu(CreatePopupMenu().unwrap());
                let flags = context.QueryContextMenu(menu.0, 0, 1, 0x6fff, CMF_NORMAL);
                assert!(flags.is_ok(), "{flags:?}");
                assert!(GetMenuItemCount(Some(menu.0)) > 0);
                for index in 0..GetMenuItemCount(Some(menu.0)) {
                    let mut caption = [0u16; 100];
                    let length =
                        GetMenuStringW(menu.0, index as u32, Some(&mut caption), MF_BYPOSITION);
                    eprintln!(
                        "{}",
                        String::from_utf16_lossy(&caption[..length.max(0) as usize])
                    );
                }
            }
            OleUninitialize();
        }
    }

    #[test]
    fn menu_gates_leaves_without_replacing_labels_or_submenus() {
        use windows::core::w;
        unsafe {
            let root = Menu(CreatePopupMenu().unwrap());
            let submenu = CreatePopupMenu().unwrap();
            AppendMenuW(root.0, MF_STRING, 1, w!("Open")).unwrap();
            AppendMenuW(root.0, MF_OWNERDRAW, 2, PCWSTR::null()).unwrap();
            AppendMenuW(root.0, MF_POPUP, submenu.0 as usize, w!("More")).unwrap();
            let command = |id| {
                if id == 1 {
                    MenuChoice::Open
                } else {
                    MenuChoice::Blocked
                }
            };
            restrict(root.0, &command, 0);
            assert!(contains_popup(root.0, submenu, 0));

            // The provider can add the leaf only on submenu entry. The same
            // pass runs after WM_INITMENUPOPUP forwarding.
            AppendMenuW(submenu, MF_STRING, 3, w!("New")).unwrap();
            restrict(submenu, &command, 0);
            let state = |menu, position| {
                let mut info = MENUITEMINFOW {
                    cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_FTYPE | MIIM_STATE,
                    ..Default::default()
                };
                GetMenuItemInfoW(menu, position, true, &mut info).unwrap();
                (info.fType, info.fState.0 & MFS_GRAYED.0 != 0)
            };
            assert!(!state(root.0, 0).1);
            assert!(state(root.0, 1).0.contains(MFT_OWNERDRAW));
            assert!(state(root.0, 1).1);
            assert!(!state(root.0, 2).1);
            assert!(state(submenu, 0).1);
            assert!(enabled_leaf(root.0, 1, 0));
            assert!(!enabled_leaf(root.0, 2, 0));
            assert!(!enabled_leaf(root.0, 3, 0));
            let mut name = [0u16; 12];
            let len = GetMenuStringW(submenu, 0, Some(&mut name), MF_BYPOSITION) as usize;
            assert_eq!(String::from_utf16_lossy(&name[..len]), "New");
        }
    }
}

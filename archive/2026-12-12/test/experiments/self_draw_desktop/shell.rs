//! UI-thread Shell identities, icon rasters, menus, and true folder targets.
use crate::{
    Result,
    badge_settings::{Appearances, BadgeMode},
    desktop::{Pidl, Raster, ShellText},
};
use std::{
    ffi::OsString,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, SIZE},
        Graphics::{
            Gdi::{DeleteObject, HPALETTE},
            Imaging::*,
        },
        System::Com::*,
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::{Common::ITEMIDLIST, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Interface, PCSTR, PCWSTR, PSTR},
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

pub(crate) mod background;
pub(crate) mod drag_drop;
pub(crate) use drag_drop::FolderDrag;
mod icon_resource;
pub(crate) mod recycle_bin;
mod rename_item;
mod selection;
use icon_resource::IconScale;
pub(crate) use selection::{AcrossFolders, DeleteOutcome, Verb as SelectionVerb};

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

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

pub(crate) fn display_name(path: &Path) -> Result<String> {
    let object = item(path)?;
    let name = ShellText(unsafe { object.GetDisplayName(SIGDN_NORMALDISPLAY)? });
    Ok(unsafe { name.0.to_string()? })
}

#[cfg(test)]
fn icon_test_lane() -> std::sync::MutexGuard<'static, ()> {
    // The product extracts icons on its single UI STA. An unconstrained
    // parallel harness makes concurrent calls into Explorer's image lists
    // and can get a transient empty SHGetFileInfoW reply for a saved fixture.
    static LANE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LANE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) fn icon(path: &Path, size: i32, wic: &IWICImagingFactory) -> Result<Raster> {
    icon_with_appearance(path, size, wic, Appearances::default())
}

#[derive(Clone, Copy)]
enum BadgeSubject {
    Link,
    Url,
    Executable,
    Other,
}

impl BadgeSubject {
    fn for_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default();
        if ext.eq_ignore_ascii_case("lnk") {
            Self::Link
        } else if ext.eq_ignore_ascii_case("url") {
            Self::Url
        } else if ["exe", "msi", "com"]
            .iter()
            .any(|v| ext.eq_ignore_ascii_case(v))
        {
            Self::Executable
        } else {
            Self::Other
        }
    }

    fn arrow(self) -> bool {
        matches!(self, Self::Link | Self::Url)
    }

    fn shield(self) -> bool {
        matches!(self, Self::Link | Self::Executable)
    }
}

pub(crate) fn badge_change_affects(path: &Path, before: Appearances, after: Appearances) -> bool {
    let subject = BadgeSubject::for_path(path);
    (before.arrow != after.arrow && subject.arrow())
        || (before.shield != after.shield && subject.shield())
}

pub(crate) fn icon_with_appearance(
    path: &Path,
    size: i32,
    wic: &IWICImagingFactory,
    appearance: Appearances,
) -> Result<Raster> {
    #[cfg(test)]
    let _lane = icon_test_lane();
    let mut body = icon_body(path, size, wic, appearance.arrow)?;
    apply_shield(path, wic, appearance.shield, &mut body);
    Ok(body)
}

/// Both the live view and the review worker use the same source policy.
pub(crate) fn catalogue_image(
    path: &Path, size: i32, wic: &IWICImagingFactory, badges: Appearances, filesystem: bool,
    binding: impl FnOnce() -> Result<IShellItem>,
) -> Result<Raster> {
    if filesystem && let Ok(image) = icon_with_appearance(path, size, wic, badges) {
        return Ok(image);
    }
    namespace_icon(path, &binding()?, size, wic)
}

fn apply_shield(path: &Path, wic: &IWICImagingFactory, mode: BadgeMode, body: &mut Raster) {
    let subject = BadgeSubject::for_path(path);
    if mode != BadgeMode::Hide && subject.shield() {
        let native_shield = elevated_icon_flags(path)
            .is_some_and(|v| v & GIL_SHIELD != 0 && v & GIL_FORCENOSHIELD == 0);
        let known_run_as = mode == BadgeMode::Show
            && matches!(subject, BadgeSubject::Link)
            && shortcut_run_as(path);
        if (native_shield || known_run_as)
            && let Ok(badge) = stock_icon(SIID_SHIELD, wic)
        {
            stamp_badge(body, &badge, true);
        }
    }
}

/// Preserve the item's own known Shell badges over a user-selected base raster.
pub(crate) fn apply_known_badges(
    path: &Path,
    wic: &IWICImagingFactory,
    appearance: Appearances,
    body: &mut Raster,
) {
    if appearance.arrow != BadgeMode::Hide && BadgeSubject::for_path(path).arrow() {
        let name = wide(path);
        let slot = unsafe { SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32) };
        let overlay =
            ShellIcon::query(PCWSTR(name.as_ptr()), INDEXED_ICON).map(|icon| icon.overlay);
        let show = match overlay {
            Some(overlay) => shortcut_overlay(overlay, slot, appearance.arrow).1,
            None => appearance.arrow == BadgeMode::Show,
        };
        if show {
            let edge = body.width.max(body.height) as i32;
            if let Some(badge) = best_arrow(&image_lists(edge), slot, edge, wic)
                .or_else(|| stock_icon(SIID_LINK, wic).ok())
            {
                stamp_badge(body, &badge, false);
            }
        }
    }
    apply_shield(path, wic, appearance.shield, body);
}

fn load_shortcut(path: &Path) -> windows::core::Result<IShellLinkW> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = link.cast()?;
        let path = wide(path);
        persist.Load(PCWSTR(path.as_ptr()), STGM_READ)?;
        Ok(link)
    }
}

/// Read the saved PIDL; never resolve a missing target or launch the link.
pub(crate) fn shortcut_targets(path: &Path, source: &Path) -> bool {
    if !path.extension().is_some_and(|ext|ext.eq_ignore_ascii_case("lnk")) { return false; }
    let inspect = || -> Result<bool> {
        unsafe {
            let target = Pidl(load_shortcut(path)?.GetIDList()?);
            let original = Pidl(SHGetIDListFromObject(&item(source)?)?);
            Ok(!target.0.is_null() && ILIsEqual(target.0, original.0).as_bool())
        }
    };
    inspect().unwrap_or(false)
}

fn shortcut_run_as(path: &Path) -> bool {
    if !local_icon_file(path) {
        return false;
    }
    let read = || -> windows::core::Result<bool> {
        unsafe {
            let link = load_shortcut(path)?;
            Ok(link.cast::<IShellLinkDataList>()?.GetFlags()? & SLDF_RUNAS_USER.0 as u32 != 0)
        }
    };
    read().unwrap_or(false)
}

fn local_icon_file(path: &Path) -> bool {
    local_metadata(path).is_some_and(|m| m.is_file())
}

fn local_metadata(path: &Path) -> Option<std::fs::Metadata> {
    use windows_sys::Win32::{
        Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
        },
        System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    };
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
        return None;
    };
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    if !path.is_absolute()
        || path.components().any(|part| part == Component::ParentDir)
        || !matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_RAMDISK | DRIVE_REMOVABLE
        )
    {
        return None;
    }
    const UNSAFE: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    // Check parents in filesystem order, before crossing a junction or
    // inspecting a cloud/remote target hidden behind a normal-looking path.
    let parents = path.ancestors().collect::<Vec<_>>();
    let mut result = None;
    for absolute in parents.into_iter().rev().filter(|p| p.is_absolute()) {
        let info = std::fs::symlink_metadata(absolute).ok()?;
        if info.file_attributes() & UNSAFE != 0 {
            return None;
        }
        result = Some(info);
    }
    result
}

fn absolute_path(units: &[u16]) -> Option<PathBuf> {
    let end = units.iter().position(|&word| word == 0)?;
    if end == 0 || end + 1 == units.len() {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&units[..end]));
    path.is_absolute().then_some(path)
}

fn explicit_shortcut_body(path: &Path, desired: SIZE, wic: &IWICImagingFactory) -> Option<Raster> {
    if !local_icon_file(path) {
        return None;
    }
    let link = load_shortcut(path).ok()?;
    let mut name = [0; 520];
    let mut index = 0;
    unsafe {
        let flags = link.cast::<IShellLinkDataList>().ok()?.GetFlags().ok()?;
        if flags & SLDF_HAS_ICONLOCATION.0 as u32 == 0 {
            return None;
        }
        link.GetIconLocation(&mut name, &mut index).ok()?;
    }
    let source = absolute_path(&name)?;
    let extension = source.extension()?;
    if !local_icon_file(&source) {
        return None;
    }
    // The Shell system list can retain the previous art for a link rewritten
    // at the same path. Read its explicit ICO without resolving its target or
    // invalidating the system cache.
    if index == 0 && extension.eq_ignore_ascii_case("ico") {
        return icon_resource::ico(&source, desired, wic, IconScale::PixelCenters).ok();
    }
    if !["exe", "dll", "icl", "cpl", "mun"]
        .iter()
        .any(|ext| extension.eq_ignore_ascii_case(ext))
    {
        return None;
    }
    // Do not ask an icon provider to look up a shortcut with a potentially
    // remote or recall-on-open target. Inspect only the stored local path.
    let mut target = [0u16; 1024];
    unsafe {
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?
    };
    let target = absolute_path(&target)?;
    if target.extension().is_some_and(|ext| {
        [
            "lnk",
            "url",
            "website",
            "appref-ms",
            "library-ms",
            "search-ms",
            "scf",
        ]
        .iter()
        .any(|unsafe_ext| ext.eq_ignore_ascii_case(unsafe_ext))
    }) {
        return None;
    }
    local_metadata(&target)?;
    let (file, group, flags) = icon_location(path, GIL_FORSHELL)?;
    // A provider may return the underlying glyph but still require the
    // Shell to compose a document icon around it.
    if flags & (GIL_NOTFILENAME | GIL_SIMULATEDOC) != 0
        || group != index
        || !absolute_path(&file)?
            .as_os_str()
            .eq_ignore_ascii_case(source.as_os_str())
    {
        return None;
    }
    icon_resource::pe(&source, index, desired, wic).ok()
}

fn elevated_icon_flags(path: &Path) -> Option<u32> {
    icon_location(path, GIL_CHECKSHIELD | GIL_FORSHELL).map(|(_, _, flags)| flags)
}

fn icon_location(path: &Path, request: u32) -> Option<([u16; 520], i32, u32)> {
    unsafe {
        let (folder, items, _keep) = siblings(&[path.to_owned()]).ok()?;
        let extract: IExtractIconW = folder.GetUIObjectOf(HWND::default(), &items, None).ok()?;
        let mut file = [0u16; 520];
        let (mut index, mut flags) = (0, 0);
        extract
            .GetIconLocation(request, &mut file, &mut index, &mut flags)
            .ok()?;
        Some((file, index, flags))
    }
}

fn stock_icon(id: SHSTOCKICONID, wic: &IWICImagingFactory) -> Result<Raster> {
    unsafe {
        let mut info = SHSTOCKICONINFO {
            cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32,
            ..Default::default()
        };
        SHGetStockIconInfo(id, SHGSI_ICON | SHGSI_SMALLICON, &mut info)?;
        let icon = Icon(info.hIcon);
        let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
        Raster::from_wic(wic, &bitmap.cast()?, None)
    }
}

const INDEXED_ICON: SHGFI_FLAGS =
    SHGFI_FLAGS(SHGFI_ICON.0 | SHGFI_SYSICONINDEX.0 | SHGFI_ADDOVERLAYS.0 | SHGFI_OVERLAYINDEX.0);

struct ShellIcon {
    icon: Icon,
    index: i32,
    overlay: u32,
}

impl ShellIcon {
    fn query(name: PCWSTR, flags: SHGFI_FLAGS) -> Option<Self> {
        let mut info = SHFILEINFOW::default();
        let found = unsafe {
            SHGetFileInfoW(
                name,
                Default::default(),
                Some(&mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                flags,
            )
        };
        let icon = Icon(info.hIcon);
        (found != 0).then_some(Self {
            icon,
            index: info.iIcon & 0x00ff_ffff,
            overlay: info.iIcon as u32 >> 24,
        })
    }

    fn raster(&self, desired: SIZE, wic: &IWICImagingFactory) -> Result<Raster> {
        let bitmap = unsafe { wic.CreateBitmapFromHICON(self.icon.0)? };
        Raster::from_wic(wic, &bitmap.cast()?, Some(desired))
    }
}

fn image_lists(size: i32) -> Vec<(i32, IImageList)> {
    let mut lists = Vec::new();
    // Find the nearest native raster at or above the view's physical size;
    // SHIL_LARGE/EXTRALARGE are DPI-sensitive, unlike the jumbo list.
    for kind in [SHIL_SMALL, SHIL_LARGE, SHIL_EXTRALARGE, SHIL_JUMBO] {
        unsafe {
            if let Ok(list) = SHGetImageList::<IImageList>(kind as i32) {
                let (mut width, mut height) = (0, 0);
                if list.GetIconSize(&mut width, &mut height).is_ok() && width > 0 && height > 0 {
                    lists.push((width, list));
                }
            }
        }
    }
    lists.sort_by_key(|(width, _)| (*width < size, width.abs_diff(size)));
    lists
}

fn shortcut_overlay(overlay: u32, standard: i32, mode: BadgeMode) -> (u32, bool) {
    let native_arrow = (1..=15).contains(&standard) && overlay == standard as u32;
    let keep = if native_arrow { 0 } else { overlay };
    // A forced arrow must not replace an unidentified or third-party overlay.
    let stamp = keep == 0 && (mode == BadgeMode::Show || mode == BadgeMode::System && native_arrow);
    (keep, stamp)
}

fn icon_body(
    path: &Path,
    size: i32,
    wic: &IWICImagingFactory,
    arrow_mode: BadgeMode,
) -> Result<Raster> {
    unsafe {
        let name = wide(path);
        let desired = SIZE { cx: size, cy: size };
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ico"))
            && local_icon_file(path)
            && let Ok(image) = icon_resource::ico(path, desired, wic, IconScale::Standard)
        {
            return Ok(image);
        }
        if path.is_dir() {
            // The Shell's desktop folder artwork can include a contents flap.
            // Only use the thumbnail-capable path for folder backgrounds; a
            // document icon should not be replaced by its content preview.
            if let Ok(image) = factory_icon(path, desired, wic, SIIGBF_BIGGERSIZEOK) {
                return Ok(image);
            }
        }
        let native = ShellIcon::query(PCWSTR(name.as_ptr()), INDEXED_ICON)
            .ok_or_else(|| format!("Shell 未返回图标：{}", path.display()))?;
        let subject = BadgeSubject::for_path(path);
        let lnk = matches!(subject, BadgeSubject::Link);
        let shortcut = subject.arrow();
        let (index, overlay) = (native.index, native.overlay);
        if overlay > 15 {
            return native.raster(desired, wic);
        }
        let lists = image_lists(size);
        if shortcut {
            let arrow_slot = SHGetIconOverlayIndexW(PCWSTR::null(), IDO_SHGIOI_LINK as i32);
            let (other_overlay, stamp) = shortcut_overlay(overlay, arrow_slot, arrow_mode);
            let explicit = if lnk && other_overlay == 0 {
                explicit_shortcut_body(path, desired, wic)
            } else {
                None
            };
            let body = explicit.map_or_else(
                || image_list_body(&lists, index, other_overlay, desired, wic),
                Ok,
            );
            if let Ok(mut image) = body {
                if stamp {
                    let badge = best_arrow(&lists, arrow_slot, size, wic)
                        .or_else(|| stock_icon(SIID_LINK, wic).ok());
                    if let Some(badge) = badge {
                        stamp_badge(&mut image, &badge, false);
                    }
                }
                return Ok(image);
            }
        }
        // If a Shell provider does not expose a separable raster, keep its
        // original result. Never erase pixels on the basis of their colors.
        for (_, list) in lists.iter().filter(|(width, _)| *width == size) {
            if let Ok(image) = list.GetIcon(index, ILD_TRANSPARENT.0 | (overlay << 8)) {
                let icon = Icon(image);
                let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
                return Raster::from_wic(wic, &bitmap.cast()?, Some(desired));
            }
        }
        // ImageFactory picks the closest available resource instead of painting
        // a 32 px Shell raster into a much larger viewport. Link overlays are
        // explicitly composed by the system image list or HICON path below.
        if !shortcut
            && overlay == 0
            && let Ok(image) =
                factory_icon(path, desired, wic, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
        {
            return Ok(image);
        }
        if !shortcut && let Ok(image) = image_list_body(&lists, index, overlay, desired, wic) {
            return Ok(image);
        }
        native.raster(desired, wic)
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
    path: &Path,
    item: &IShellItem,
    edge: i32,
    wic: &IWICImagingFactory,
) -> Result<Raster> {
    #[cfg(test)]
    let _lane = icon_test_lane();
    let desired = SIZE { cx: edge, cy: edge };
    if path.as_os_str().eq_ignore_ascii_case(recycle_bin::PATH)
        && let Some(raster) = recycle_bin::current_icon(desired, wic)
    {
        return Ok(raster);
    }
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    let name = PCWSTR(pidl.0.cast());
    if let Some(native) = ShellIcon::query(name, SHGFI_PIDL | INDEXED_ICON) {
        return image_list_body(
            &image_lists(edge),
            native.index,
            native.overlay,
            desired,
            wic,
        )
        .or_else(|_| native.raster(desired, wic));
    }
    // Some namespace providers cannot supply an image-list index.
    ShellIcon::query(name, SHGFI_PIDL | SHGFI_ICON | SHGFI_ADDOVERLAYS)
        .ok_or("Shell 未返回桌面命名空间图标")?
        .raster(desired, wic)
}

fn scaled_side(short: u32, long: u32, target: u32) -> u32 {
    ((u64::from(short) * u64::from(target) + u64::from(long / 2)) / u64::from(long)).max(1) as u32
}

fn alpha_mass(image: &Raster) -> u64 {
    image.bytes.chunks_exact(4).map(|p| u64::from(p[3])).sum()
}

fn underfilled_jumbo(edge: i32, body: &Raster) -> bool {
    edge >= 256 && alpha_mass(body) < u64::from(body.width) * u64::from(body.height) * 255 / 8
}

fn list_image(
    list: &IImageList,
    index: i32,
    overlay: u32,
    wic: &IWICImagingFactory,
    desired: Option<SIZE>,
) -> Result<Raster> {
    unsafe {
        let icon = Icon(list.GetIcon(index, ILD_TRANSPARENT.0 | overlay << 8)?);
        let bitmap = wic.CreateBitmapFromHICON(icon.0)?;
        Raster::from_wic(wic, &bitmap.cast()?, desired)
    }
}

fn image_list_body(
    lists: &[(i32, IImageList)],
    index: i32,
    overlay: u32,
    desired: SIZE,
    wic: &IWICImagingFactory,
) -> Result<Raster> {
    if overlay > 15 {
        return Err("系统图像列表未提供可分离的项目角标".into());
    }
    let mut body: Option<(i32, Raster, &IImageList)> = None;
    // These are rasters for one Shell index, not original asset metadata.
    // Use its largest available tier, except a proven underfilled jumbo.
    let mut highest_first: Vec<_> = lists.iter().collect();
    highest_first.sort_by_key(|(width, _)| std::cmp::Reverse(*width));
    for (source_edge, list) in highest_first {
        if body.as_ref().is_none_or(|(primary_edge, base, _)| {
            source_edge < primary_edge && underfilled_jumbo(*primary_edge, base)
        }) && let Ok(candidate) = list_image(list, index, 0, wic, Some(desired))
        {
            // A low-resolution link may have 72px of artwork at the corner of
            // a 256px canvas. A genuinely sparse resource stays sparse at
            // the smaller tiers; never crop its intentional transparency.
            let mass = alpha_mass(&candidate);
            if mass > 0
                && body
                    .as_ref()
                    .is_none_or(|(_, base, _)| mass >= alpha_mass(base) * 4)
            {
                body = Some((*source_edge, candidate, list));
            }
        }
    }
    let (_, body, list) = body.ok_or("系统图像列表没有项目图案")?;
    if overlay != 0 {
        list_image(list, index, overlay, wic, Some(desired))
    } else {
        Ok(body)
    }
}

fn best_arrow(
    lists: &[(i32, IImageList)],
    slot: i32,
    edge: i32,
    wic: &IWICImagingFactory,
) -> Option<Raster> {
    if !(1..=15).contains(&slot) {
        return None;
    }
    let edge = ((edge + 3) / 4).max(8) as usize;
    let mut best = None;
    for (_, list) in lists {
        unsafe {
            let Ok(arrow_index) = list.GetOverlayImage(slot) else {
                continue;
            };
            let Ok(raster) = list_image(list, arrow_index, 0, wic, None) else {
                continue;
            };
            if let Some(bounds) = raster.alpha_bounds() {
                let distance = ((bounds.right - bounds.left).max(bounds.bottom - bounds.top)
                    as usize)
                    .abs_diff(edge);
                if best.as_ref().is_none_or(|(prior, _)| distance < *prior) {
                    best = Some((distance, raster));
                }
            }
        }
    }
    best.map(|(_, raster)| raster)
}

fn stamp_badge(body: &mut Raster, badge: &Raster, right: bool) {
    let Some(bounds) = badge.alpha_bounds() else {
        return;
    };
    let (source_w, source_h) = (
        (bounds.right - bounds.left) as usize,
        (bounds.bottom - bounds.top) as usize,
    );
    let edge = body
        .width
        .div_ceil(4)
        .max(8)
        .min(body.width.min(body.height));
    let (paint_w, paint_h) = if source_w >= source_h {
        (edge, scaled_side(source_h as u32, source_w as u32, edge))
    } else {
        (scaled_side(source_w as u32, source_h as u32, edge), edge)
    };
    let (paint_w, paint_h) = (paint_w as usize, paint_h as usize);
    let origin_x = if right {
        body.width as usize - paint_w
    } else {
        0
    };
    let origin_y = body.height as usize - paint_h;
    for y in 0..paint_h {
        for x in 0..paint_w {
            // Scale only the alpha-trimmed badge. All other icon pixels remain
            // unchanged, and BGRA color and alpha are interpolated together.
            let sample = |dest: usize, source: usize, output: usize| {
                (((dest as f32 + 0.5) * source as f32 / output as f32) - 0.5)
                    .clamp(0., (source - 1) as f32)
            };
            let (sx, sy) = (sample(x, source_w, paint_w), sample(y, source_h, paint_h));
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
            let i = ((origin_y + y) * body.width as usize + origin_x + x) * 4;
            for (channel, front) in channels.into_iter().enumerate() {
                body.bytes[i + channel] = (front
                    + (u16::from(body.bytes[i + channel]) * (255 - channels[3]) + 127) / 255)
                    .min(255) as u8;
            }
        }
    }
}

pub(crate) fn background_menu(window: HWND) -> Result<IContextMenu> {
    // The active Explorer view's IContextMenu cannot be marshaled across
    // processes. The Desktop namespace root exposes the background handler
    // in-process. Do not bind FOLDERID_DesktopDirectory or the fixture path.
    Ok(unsafe { SHGetDesktopFolder()?.CreateViewObject(window)? })
}

#[cfg(test)]
#[path = "shell/icon_probe.rs"]
mod icon_probe;

pub(crate) fn item_menu(window: HWND, paths: &[PathBuf]) -> Result<IContextMenu> {
    let (folder, children, _owners) = siblings(paths)?;
    Ok(unsafe { folder.GetUIObjectOf(window, &children, None)? })
}

pub(crate) fn desktop_item_menu(window: HWND, item: &IShellItem) -> Result<IContextMenu> {
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    let mut child = std::ptr::null_mut();
    let parent: IShellFolder = unsafe { SHBindToParent(pidl.0, Some(&mut child))? };
    Ok(unsafe { parent.GetUIObjectOf(window, &[child], None)? })
}

pub(crate) fn desktop_selection_menu(
    window: HWND,
    selected: &[*const ITEMIDLIST],
) -> Result<IContextMenu> {
    if selected.len() < 2 || !selected.iter().all(|&pidl| single_child(pidl)) {
        return Err("桌面多选菜单需要全部选定项目".into());
    }
    // The Desktop is a merged namespace (the user and common physical
    // folders plus virtual children). Its view supplies child PIDLs from
    // that namespace; piecing together absolute file paths loses this parent.
    Ok(unsafe { SHGetDesktopFolder()?.GetUIObjectOf(window, selected, None)? })
}

pub(crate) fn single_child(pidl: *const ITEMIDLIST) -> bool {
    // Trusted, live PIDLs from Windows. Their allocated length is declared
    // in the first 16-bit element; field pointers need not be aligned.
    if pidl.is_null() {
        return false;
    }
    unsafe {
        let bytes = pidl.cast::<u8>();
        let size = bytes.cast::<u16>().read_unaligned() as usize;
        size >= 2 && bytes.add(size).cast::<u16>().read_unaligned() == 0
    }
}

pub(crate) enum MenuContext {
    Native(IContextMenu),
    AcrossFolders(AcrossFolders),
}

impl MenuContext {
    pub(crate) fn exact_selection(window: HWND, items: &[IShellItem]) -> Result<Self> {
        selection::bind(window, items)
    }

    pub(crate) fn native(&self) -> Result<&IContextMenu> {
        if let Self::Native(context) = self {
            Ok(context)
        } else {
            Err("跨目录项目没有共同的完整 Windows 菜单".into())
        }
    }

    pub(crate) fn across_folders(&self) -> Result<&AcrossFolders> {
        if let Self::AcrossFolders(context) = self {
            Ok(context)
        } else {
            Err("这条命令需要跨目录选择".into())
        }
    }

    pub(crate) fn show(
        &self,
        window: HWND,
        point: POINT,
        extended: bool,
        policy: MenuPolicy,
        app: &[AppMenuItem<'_>],
    ) -> Result<MenuChoice> {
        match self {
            Self::Native(context) => {
                show_menu_with_app(window, context, point, extended, policy, app)
            }
            Self::AcrossFolders(context) if matches!(policy, MenuPolicy::NativeItems { .. }) => {
                context.show(window, point, app)
            }
            Self::AcrossFolders(_) => Ok(MenuChoice::Blocked),
        }
    }
}

pub(crate) use rename_item::{LabelAnchor, Rename, can_rename, prompt_box_title, rename};

pub(crate) fn rename_fixture(window: HWND, path: &Path, anchor: LabelAnchor) -> Result<Option<Rename>> {
    rename(window, &item(path)?, anchor)
}

pub(crate) fn can_rename_fixture(path: &Path) -> bool {
    item(path).is_ok_and(|item| can_rename(&item))
}

pub(crate) fn open_default_item(window: HWND, item: &IShellItem) -> Result<()> {
    // No verb override: the Shell chooses the default for this item.
    execute_item(window, item, PCWSTR::null(), SEE_MASK_INVOKEIDLIST)
}

pub(crate) fn open_namespace(window: HWND, item: &IShellItem) -> Result<()> {
    execute_item(
        window,
        item,
        windows::core::w!("open"),
        SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI,
    )
}

pub(crate) fn show_in_folder(item: &IShellItem) -> Result<()> {
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    // An empty children list selects this exact absolute item in its parent.
    // For a shortcut this means the .lnk, not the shortcut's destination.
    unsafe { SHOpenFolderAndSelectItems(pidl.0, None, 0)? };
    Ok(())
}

fn execute_item(window: HWND, item: &IShellItem, verb: PCWSTR, mask: u32) -> Result<()> {
    use windows_sys::Win32::UI::Shell as sys;
    let pidl = Pidl(unsafe { SHGetIDListFromObject(item)? });
    let mut request = sys::SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<sys::SHELLEXECUTEINFOW>() as u32,
        hwnd: window.0,
        fMask: mask | sys::SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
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
const FIRST_APP_COMMAND: u32 = 0x7000;
const MAX_APP_COMMANDS: usize = 0x100;

#[derive(Clone, Copy, Default)]
pub(crate) struct MenuAccess {
    pub open: bool,
    pub properties: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum MenuPolicy {
    Restricted(MenuAccess),
    NativeItems { can_rename: bool },
    NativeBackground,
}

pub(crate) enum MenuChoice {
    Dismissed,
    Blocked,
    Open,
    Properties(PropertiesCommand),
    Native(NativeCommand),
    AcrossFolders(SelectionVerb),
    Rename,
    Refresh,
    App(u32),
}

pub(crate) struct AppMenuItem<'a> {
    pub id: u32,
    pub label: &'a str,
    pub enabled: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct PropertiesCommand(usize);

fn classify(context: &IContextMenu, id: u32, access: MenuAccess) -> MenuChoice {
    if !(FIRST_COMMAND..=LAST_COMMAND).contains(&id) || (!access.open && !access.properties) {
        return MenuChoice::Blocked;
    }
    let offset = (id - FIRST_COMMAND) as usize;
    match canonical_verb(context, offset).as_deref() {
        Some("open") if access.open => MenuChoice::Open,
        Some("properties") if access.properties => {
            MenuChoice::Properties(PropertiesCommand(offset))
        }
        _ => MenuChoice::Blocked,
    }
}

fn canonical_verb(context: &IContextMenu, offset: usize) -> Option<String> {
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
                return Some(text.to_ascii_lowercase());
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
            && let Ok(text) = std::str::from_utf8(
                &ansi[..ansi.iter().position(|v| *v == 0).unwrap_or(ansi.len())],
            )
        {
            return (!text.is_empty()).then(|| text.to_ascii_lowercase());
        }
    }
    None
}

fn restrict(menu: HMENU, blocked: &impl Fn(u32) -> bool, depth: u8) {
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
                restrict(item.hSubMenu, blocked, depth + 1);
            } else if blocked(item.wID) {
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
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_STATE | MIIM_SUBMENU,
                ..Default::default()
            };
            GetMenuItemInfoW(menu, pos, true, &mut item).is_ok()
                && !item.fType.contains(MFT_SEPARATOR)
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
    policy: MenuPolicy,
    app_count: usize,
}
struct Subclass(HWND, Box<Forwarder>);
impl Subclass {
    fn new(
        window: HWND,
        context: &IContextMenu,
        root: HMENU,
        policy: MenuPolicy,
        app_count: usize,
    ) -> Result<Self> {
        let forward = Box::new(Forwarder {
            context: context.clone(),
            menu3: context.cast().ok(),
            menu2: context.cast().ok(),
            root,
            policy,
            app_count,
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
                    let app_count = if popup == forward.root {
                        forward.app_count
                    } else {
                        0
                    };
                    apply_policy(popup, &forward.context, forward.policy, app_count);
                }
            }
            if let Some(result) = handled {
                return result;
            }
        }
        DefSubclassProc(window, message, word, long)
    }
}

pub(crate) fn show_menu_with_app(
    window: HWND,
    context: &IContextMenu,
    point: POINT,
    extended: bool,
    policy: MenuPolicy,
    app: &[AppMenuItem<'_>],
) -> Result<MenuChoice> {
    if app.len() > MAX_APP_COMMANDS
        || (!app.is_empty() && matches!(policy, MenuPolicy::NativeBackground))
    {
        return Err("自定义命令只用于项目菜单".into());
    }
    unsafe {
        let menu = Menu(CreatePopupMenu()?);
        let flags = if extended {
            CMF_EXTENDEDVERBS
        } else {
            CMF_NORMAL
        } | if matches!(policy, MenuPolicy::NativeItems { can_rename: true }) {
            CMF_CANRENAME
        } else {
            0
        };
        let range = context.QueryContextMenu(menu.0, 0, FIRST_COMMAND, LAST_COMMAND, flags);
        range.ok()?;
        let command_count = range.0 as u32 & 0xffff;
        let refresh = if matches!(policy, MenuPolicy::NativeBackground) {
            Some(background::install_refresh(
                menu.0,
                context,
                FIRST_COMMAND,
                command_count,
            )?)
        } else {
            None
        };
        apply_policy(menu.0, context, policy, 0);
        append_app_commands(menu.0, app)?;
        let _subclass = Subclass::new(window, context, menu.0, policy, app.len())?;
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
        } else if IsWindow(Some(window)).as_bool() && enabled_leaf(menu.0, choice, 0) {
            if refresh == Some(choice) {
                MenuChoice::Refresh
            } else if let Some(action) = choice
                .checked_sub(FIRST_APP_COMMAND)
                .and_then(|index| app.get(index as usize))
                .filter(|action| action.enabled)
            {
                MenuChoice::App(action.id)
            } else {
                select_command(context, policy, command_count, choice)
            }
        } else {
            MenuChoice::Blocked
        })
    }
}

fn append_app_commands(menu: HMENU, app: &[AppMenuItem<'_>]) -> Result<()> {
    if app.is_empty() {
        return Ok(());
    }
    unsafe {
        if GetMenuItemCount(Some(menu)) > 0 {
            AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null())?;
        }
        for (index, item) in app.iter().enumerate() {
            let label: Vec<_> = item.label.encode_utf16().chain([0]).collect();
            let flags = MF_STRING | if item.enabled { MF_ENABLED } else { MF_GRAYED };
            AppendMenuW(
                menu,
                flags,
                FIRST_APP_COMMAND as usize + index,
                PCWSTR(label.as_ptr()),
            )?;
        }
    }
    Ok(())
}

fn apply_policy(menu: HMENU, context: &IContextMenu, policy: MenuPolicy, app_count: usize) {
    match policy {
        MenuPolicy::Restricted(access) => restrict(
            menu,
            &|id| {
                !(FIRST_APP_COMMAND..FIRST_APP_COMMAND + app_count as u32).contains(&id)
                    && matches!(classify(context, id, access), MenuChoice::Blocked)
            },
            0,
        ),
        MenuPolicy::NativeItems { can_rename: false } => restrict(
            menu,
            &|id| {
                (FIRST_COMMAND..=LAST_COMMAND).contains(&id)
                    && canonical_verb(context, (id - FIRST_COMMAND) as usize).as_deref()
                        == Some("rename")
            },
            0,
        ),
        _ => {}
    }
}

fn select_command(
    context: &IContextMenu,
    policy: MenuPolicy,
    command_count: u32,
    choice: u32,
) -> MenuChoice {
    if !(FIRST_COMMAND..=LAST_COMMAND).contains(&choice) || choice - FIRST_COMMAND >= command_count
    {
        return MenuChoice::Blocked;
    }
    if let MenuPolicy::Restricted(access) = policy {
        return classify(context, choice, access);
    }
    let offset = (choice - FIRST_COMMAND) as usize;
    let verb = canonical_verb(context, offset);
    if verb.as_deref() == Some("rename") {
        return if matches!(policy, MenuPolicy::NativeItems { can_rename: true }) {
            MenuChoice::Rename
        } else {
            MenuChoice::Blocked
        };
    }
    MenuChoice::Native(NativeCommand {
        context: context.clone(),
        offset,
        verb,
    })
}

pub(crate) struct NativeCommand {
    context: IContextMenu,
    offset: usize,
    verb: Option<String>,
}

impl NativeCommand {
    pub fn invoke(self, window: HWND, point: POINT) -> Result<Option<String>> {
        invoke_offset(&self.context, self.offset, window, point)?;
        Ok(self.verb)
    }
}

impl PropertiesCommand {
    pub fn invoke(self, window: HWND, context: &IContextMenu, point: POINT) -> Result<()> {
        invoke_offset(context, self.0, window, point)
    }
}

/// Invoke a keyboard command against the same exact object(s) as the item menu.
pub(crate) fn shortcut_verb(window: HWND, context: &IContextMenu, verb: PCSTR, shift: bool) -> Result<()> {
    unsafe {
        let menu = Menu(CreatePopupMenu()?);
        context.QueryContextMenu(menu.0, 0, FIRST_COMMAND, LAST_COMMAND, CMF_NORMAL).ok()?;
        let command = CMINVOKECOMMANDINFOEX {
            cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: if shift { CMIC_MASK_SHIFT_DOWN } else { 0 },
            hwnd: window, lpVerb: verb, nShow: SW_SHOWNORMAL.0, ..Default::default()
        };
        context.InvokeCommand((&command as *const CMINVOKECOMMANDINFOEX).cast())?;
    }
    Ok(())
}

pub(crate) fn folder_background(window: HWND, path: &Path) -> Result<IContextMenu> {
    unsafe {
        let folder: IShellFolder = item(path)?.BindToHandler(None, &BHID_SFObject)?;
        Ok(folder.CreateViewObject(window)?)
    }
}

fn invoke_offset(context: &IContextMenu, offset: usize, window: HWND, point: POINT) -> Result<()> {
    let command = CMINVOKECOMMANDINFOEX {
        cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        // Invoke this context's selected ordinal. Do not bypass Shell UI,
        // replace its target, or derive a command from the displayed text.
        fMask: SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
        hwnd: window,
        lpVerb: PCSTR(offset as *const u8),
        lpVerbW: PCWSTR(offset as *const u16),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: point,
        ..Default::default()
    };
    unsafe {
        context.InvokeCommand((&command as *const CMINVOKECOMMANDINFOEX).cast())?;
    }
    Ok(())
}

pub(crate) fn operation_cancelled(error: &(dyn std::error::Error + 'static)) -> bool {
    use windows::Win32::Foundation::{E_ABORT, ERROR_CANCELLED};
    error
        .downcast_ref::<windows::core::Error>()
        .is_some_and(|error| {
            error.code() == E_ABORT
                || error.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    fn popup(context: IContextMenu, can_rename: bool) -> (IContextMenu, Menu, u32) {
        let menu = Menu(unsafe { CreatePopupMenu().unwrap() });
        let flags = if can_rename {
            CMF_CANRENAME
        } else {
            CMF_NORMAL
        };
        let range =
            unsafe { context.QueryContextMenu(menu.0, 0, FIRST_COMMAND, LAST_COMMAND, flags) };
        range.ok().unwrap();
        (context, menu, range.0 as u32 & 0xffff)
    }

    fn menu_ids_for(context: &IContextMenu, menu: HMENU, verb: &str) -> Vec<u32> {
        unsafe {
            (0..GetMenuItemCount(Some(menu)))
                .map(|pos| GetMenuItemID(menu, pos))
                .filter(|id| (FIRST_COMMAND..=LAST_COMMAND).contains(id))
                .filter(|id| {
                    canonical_verb(context, (id - FIRST_COMMAND) as usize).as_deref() == Some(verb)
                })
                .collect()
        }
    }

    #[test]
    fn native_menus_keep_commands_for_real_shell_selections() {
        let root = crate::fixture::Fixture::standalone().unwrap().root;
        let originals = [root.join("01 计划.txt"), root.join("03 备忘.txt")];
        unsafe { OleInitialize(None).unwrap() };
        let single = desktop_item_menu(HWND::default(), &item(&originals[0]).unwrap()).unwrap();
        let (context, menu, count) = popup(single, true);
        let rename = menu_ids_for(&context, menu.0, "rename");
        assert_eq!(rename.len(), 1);
        assert!(matches!(
            select_command(
                &context,
                MenuPolicy::NativeItems { can_rename: true },
                count,
                rename[0]
            ),
            MenuChoice::Rename
        ));
        assert!(matches!(
            select_command(
                &context,
                MenuPolicy::NativeItems { can_rename: false },
                count,
                rename[0]
            ),
            MenuChoice::Blocked
        ));
        assert!(matches!(
            select_command(
                &context,
                MenuPolicy::NativeItems { can_rename: true },
                count,
                FIRST_COMMAND + count
            ),
            MenuChoice::Blocked
        ));
        drop((context, menu));
        {
            let (context, menu, count) =
                popup(item_menu(HWND::default(), &originals).unwrap(), false);
            for verb in ["copy", "cut", "delete", "properties"] {
                let ids = menu_ids_for(&context, menu.0, verb);
                assert_eq!(ids.len(), 1, "{verb}");
                assert!(enabled_leaf(menu.0, ids[0], 0), "{verb}");
                assert!(matches!(
                    select_command(
                        &context,
                        MenuPolicy::NativeItems { can_rename: false },
                        count,
                        ids[0]
                    ),
                    MenuChoice::Native(_)
                ));
            }
        }
        unsafe { OleUninitialize() };
    }

    #[test]
    fn project_commands_do_not_open_restricted_shell_verbs() {
        unsafe { OleInitialize(None).unwrap() };
        {
            let root = crate::fixture::Fixture::standalone().unwrap().root;
            let context = item_menu(HWND::default(), &[root.join("01 计划.txt")]).unwrap();
            let (context, menu, _) = popup(context, false);
            let native = menu_ids_for(&context, menu.0, "delete");
            assert_eq!(native.len(), 1);
            let entries = [
                AppMenuItem {
                    id: 17,
                    label: "移出盒子",
                    enabled: true,
                },
                AppMenuItem {
                    id: 23,
                    label: "恢复图标",
                    enabled: false,
                },
            ];
            append_app_commands(menu.0, &entries).unwrap();
            apply_policy(
                menu.0,
                &context,
                MenuPolicy::Restricted(MenuAccess::default()),
                entries.len(),
            );
            assert!(!enabled_leaf(menu.0, native[0], 0));
            assert!(enabled_leaf(menu.0, FIRST_APP_COMMAND, 0));
            assert!(!enabled_leaf(menu.0, FIRST_APP_COMMAND + 1, 0));
        }
        unsafe { OleUninitialize() };
    }

    #[test]
    fn desktop_namespace_combines_builtin_virtual_selections() {
        unsafe { OleInitialize(None).unwrap() };
        {
            let virtual_items = [
                "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", // This PC
                "::{645FF040-5081-101B-9F08-00AA002F954E}", // Recycle Bin
            ];
            let pidls = virtual_items.map(|id| unsafe {
                Pidl(SHGetIDListFromObject(&item(Path::new(id)).unwrap()).unwrap())
            });
            let selection = pidls.each_ref().map(|id| id.0.cast_const());
            let context = desktop_selection_menu(HWND::default(), &selection).unwrap();
            let (_, _, count) = popup(context, false);
            assert!(count > 0);
        }
        unsafe { OleUninitialize() };
    }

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
            let command = |id| id != 1;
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

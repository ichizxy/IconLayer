use super::super::bitmap::Bitmap;
use crate::application::{AppResult, ports::IconImage};
use std::{
    mem::{size_of, zeroed},
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Graphics::Gdi::GdiFlush,
    UI::{Shell::*, WindowsAndMessaging::*},
};
mod resolution;

struct OwnedIcon(HICON);
impl Drop for OwnedIcon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

pub(super) fn load(path: &Path, size: u32) -> AppResult<IconImage> {
    if !path.is_absolute() || !(16..=256).contains(&size) {
        return Err("图标请求的路径或尺寸无效".into());
    }
    let path = super::native_path(path);
    resolution::load_path(path.as_ptr(), size).or_else(|_| load_native(path.as_ptr(), 0, size))
}

pub(super) fn load_pidl(
    pidl: *const windows_sys::Win32::UI::Shell::Common::ITEMIDLIST,
    size: u32,
) -> AppResult<IconImage> {
    if pidl.is_null() || !(16..=256).contains(&size) {
        return Err("系统项目图标请求无效".into());
    }
    resolution::load_pidl(pidl.cast(), size).or_else(|_| load_native(pidl.cast(), SHGFI_PIDL, size))
}

// Both callers keep their UTF-16 path or owned PIDL alive for this entire call.
fn load_native(value: *const u16, flags: u32, size: u32) -> AppResult<IconImage> {
    // SAFETY: called in a COM-initialized worker. API initializes SHFILEINFOW and
    // transfers the requested icon handle; the wrapper frees it on all paths.
    let icon = unsafe {
        let mut info: SHFILEINFOW = zeroed();
        if SHGetFileInfoW(
            value,
            0,
            &mut info,
            size_of::<SHFILEINFOW>() as u32,
            flags | SHGFI_ICON | SHGFI_LARGEICON | SHGFI_ADDOVERLAYS,
        ) == 0
            || info.hIcon.is_null()
        {
            if !info.hIcon.is_null() {
                DestroyIcon(info.hIcon);
            }
            return Err("系统图标暂时不可用".into());
        }
        OwnedIcon(info.hIcon)
    };
    let mut dark = Bitmap::new(size as i32, size as i32)?;
    let mut light = Bitmap::new(size as i32, size as i32)?;
    dark.pixels().fill(0xff000000);
    light.pixels().fill(0xffffffff);
    // Render on black/white to recover alpha for both modern 32-bit and legacy
    // mask icons. This avoids treating black opaque pixels as transparent.
    unsafe {
        for surface in [&dark, &light] {
            if DrawIconEx(
                surface.dc,
                0,
                0,
                icon.0,
                size as i32,
                size as i32,
                0,
                null_mut(),
                DI_NORMAL | DI_NOMIRROR,
            ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        GdiFlush();
    }
    let pixels = dark
        .pixels()
        .iter()
        .zip(light.pixels())
        .map(|(black, white)| {
            let difference = (0..3)
                .map(|shift| {
                    ((*white >> (shift * 8)) & 255).saturating_sub((black >> (shift * 8)) & 255)
                })
                .max()
                .unwrap_or(0);
            let alpha = 255 - difference;
            let r = ((black >> 16) & 255).min(alpha);
            let g = ((black >> 8) & 255).min(alpha);
            let b = (black & 255).min(alpha);
            (alpha << 24) | (r << 16) | (g << 8) | b
        })
        .collect();
    Ok(IconImage { size, pixels })
}

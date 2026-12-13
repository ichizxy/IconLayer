//! Resolve the Shell's own overlay on the image worker. Keep the full-size
//! image factory result (including a content thumbnail), never the file-info
//! icon. A provider without an overlay does not turn a good decode into a miss.
use super::Pidl;
use crate::pixels::{Dib, Image, over};
use windows::{
    Win32::{
        Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES,
        UI::{
            Controls::{IImageList, ILD_TRANSPARENT},
            Shell::*,
            WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx},
        },
    },
    core::PCWSTR,
};

fn glyph(factory: &IShellItemImageFactory, side: i32) -> Option<Dib> {
    // Reuse the exact item being decoded, including namespace objects. Do
    // not infer a link from its display name or force SHGFI_LINKOVERLAY.
    let id = Pidl(unsafe { SHGetIDListFromObject(factory) }.ok()?);
    let mut info = SHFILEINFOW::default();
    let list = unsafe {
        SHGetFileInfoW(
            PCWSTR(id.ptr().cast()),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_ICON | SHGFI_ADDOVERLAYS | SHGFI_OVERLAYINDEX,
        )
    };
    if !info.hIcon.is_invalid() {
        let _ = unsafe { DestroyIcon(info.hIcon) };
    }
    let slot = info.iIcon >> 24;
    if list == 0 || !(1..=15).contains(&slot) {
        return None;
    }

    let icons: IImageList = unsafe { SHGetImageList(SHIL_EXTRALARGE as i32) }.ok()?;
    let index = unsafe { icons.GetOverlayImage(slot) }.ok()?;
    let mut dib = Dib::new(side, side).ok()?;
    dib.pixels().fill(0);
    let icon = unsafe { icons.GetIcon(index, ILD_TRANSPARENT.0) }.ok()?;
    let result = unsafe { DrawIconEx(dib.dc, 0, 0, icon, side, side, 0, None, DI_NORMAL) };
    let _ = unsafe { DestroyIcon(icon) };
    result.ok()?;
    Some(dib)
}

// Only the pixels covered by the Shell glyph have a second value. Swap
// those in-place rather than re-decoding every icon and thumbnail, which
// would briefly replace the desktop with fallback document icons.
#[derive(Default)]
pub(super) struct Patch(Vec<(u32, u32)>);

impl Patch {
    pub fn bytes(&self) -> usize {
        self.0.capacity() * size_of::<(u32, u32)>()
    }

    pub fn toggle(&mut self, image: &mut Image) -> bool {
        for (index, color) in &mut self.0 {
            std::mem::swap(color, &mut image.data[*index as usize]);
        }
        !self.0.is_empty()
    }
}

pub(super) fn apply(factory: &IShellItemImageFactory, image: &mut Image) -> Patch {
    let side = image.w.min(image.h);
    let Some(mut mask) = glyph(factory, side) else {
        return Patch::default();
    };
    // The system list positions the mark within its own transparent square.
    // Anchor that square at the lower left without stretching non-square art.
    let top = image.h - side;
    let mut patch = Patch::default();
    for (y, row) in mask.pixels().chunks_exact(side as usize).enumerate() {
        let offset = (top as usize + y) * image.w as usize;
        for (x, (dst, &src)) in image.data[offset..].iter_mut().zip(row).enumerate() {
            if src >> 24 != 0 {
                patch.0.push(((offset + x) as u32, *dst));
                *dst = over(*dst, src);
            }
        }
    }
    patch
}

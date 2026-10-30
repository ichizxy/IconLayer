//! Request the physical display size from Shell before resampling. SHGFI_LARGEICON
//! supplies a fixed system raster, regardless of the later DrawIconEx dimensions.
use crate::application::{AppResult, ports::IconImage};
use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::{Gdi::*, Imaging::*},
        System::Com::*,
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::PCWSTR,
};

struct OwnedBitmap(HBITMAP);
impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub(super) fn load_path(path: *const u16, size: u32) -> AppResult<IconImage> {
    let factory = unsafe { SHCreateItemFromParsingName(PCWSTR(path), None)? };
    load(&factory, size)
}

pub(super) fn load_pidl(pidl: *const ITEMIDLIST, size: u32) -> AppResult<IconImage> {
    let factory = unsafe { SHCreateItemFromIDList(pidl)? };
    load(&factory, size)
}

fn load(factory: &IShellItemImageFactory, size: u32) -> AppResult<IconImage> {
    // Runs on the existing Shell STA. ICONONLY prevents document thumbnails from
    // replacing icons; BIGGERSIZEOK lets WIC do the downsampling in premultiplied
    // alpha instead of Shell's GDI stretch. Every native object stays on this STA.
    unsafe {
        let source_size = match size {
            0..=16 => 16,
            17..=32 => 32,
            33..=48 => 48,
            _ => 256,
        };
        let bitmap = OwnedBitmap(factory.GetImage(
            SIZE {
                cx: source_size,
                cy: source_size,
            },
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        )?);
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let source =
            wic.CreateBitmapFromHBITMAP(bitmap.0, HPALETTE::default(), WICBitmapUseAlpha)?;
        let (mut width, mut height) = (0, 0);
        source.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return Err("系统图标位图尺寸无效".into());
        }
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&converter, size, size, WICBitmapInterpolationModeFant)?;
        let mut bytes = vec![0u8; (size * size * 4) as usize];
        scaler.CopyPixels(std::ptr::null(), size * 4, &mut bytes)?;
        let pixels: Vec<_> = bytes
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
            .collect();
        if !pixels.iter().any(|pixel| pixel >> 24 != 0) {
            return Err("系统图标位图为空".into());
        }
        Ok(IconImage { size, pixels })
    }
}

#[cfg(test)]
#[path = "resolution_tests.rs"]
mod tests;

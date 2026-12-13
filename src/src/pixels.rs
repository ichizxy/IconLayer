//! All window buffers use top-down premultiplied BGRA (0xAARRGGBB).
use std::{ffi::c_void, fs::File, io::BufWriter, path::Path, ptr};
use windows::Win32::Graphics::Gdi::*;

use crate::AppResult;

fn format(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    }
}

pub struct Dib {
    pub dc: HDC,
    pub bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> AppResult<Self> {
        if w <= 0 || h <= 0 || w.checked_mul(h).is_none() {
            return Err(format!("无效画布 {w}×{h}"));
        }
        unsafe {
            let mut bits = ptr::null_mut();
            let bitmap = CreateDIBSection(None, &format(w, h), DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| e.to_string())?;
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, bitmap.into());
            if old.is_invalid() {
                let _ = DeleteDC(dc);
                let _ = DeleteObject(bitmap.into());
                return Err("无法创建 GDI 缓冲区".into());
            }
            Ok(Self {
                dc,
                bitmap,
                old,
                bits,
                w,
                h,
            })
        }
    }

    pub fn pixels(&mut self) -> &mut [u32] {
        // Synchronize outstanding GDI commands before CPU access to the section.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits.cast(), (self.w * self.h) as usize)
        }
    }

    pub fn image(&mut self) -> Image {
        Image {
            w: self.w,
            h: self.h,
            data: self.pixels().to_vec(),
        }
    }

    pub fn unselect(&mut self) -> HBITMAP {
        unsafe {
            SelectObject(self.dc, self.old);
        }
        self.bitmap
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[derive(Clone)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u32>,
}

impl Image {
    /// Take ownership of an IShellItemImageFactory bitmap. Never send a GDI
    /// object or a COM interface across the thumbnail thread boundary.
    pub fn from_shell(bitmap: HBITMAP) -> Option<Self> {
        unsafe {
            let mut bm = BITMAP::default();
            GetObjectW(
                bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some(ptr::addr_of_mut!(bm).cast()),
            );
            let (w, h) = (bm.bmWidth, bm.bmHeight);
            let mut data = vec![0; w.saturating_mul(h).max(0) as usize];
            let dc = CreateCompatibleDC(None);
            let rows = GetDIBits(
                dc,
                bitmap,
                0,
                h as u32,
                Some(data.as_mut_ptr().cast()),
                &mut format(w, h),
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bitmap.into());
            if h <= 0 || w <= 0 || rows != h {
                return None;
            }
            if bm.bmBitsPixel < 32 || data.iter().all(|p| p >> 24 == 0) {
                for p in &mut data {
                    *p |= 0xff000000;
                }
            } else if data.iter().any(|p| {
                let a = p >> 24;
                a > 0 && ((p & 255) > a || ((p >> 8) & 255) > a || ((p >> 16) & 255) > a)
            }) {
                for p in &mut data {
                    *p = fade(*p | 0xff000000, *p >> 24);
                }
            }
            Some(Self { w, h, data })
        }
    }

    pub fn save(&self, path: &Path) -> AppResult<()> {
        self.write(File::create(path).map_err(|e| format!("无法保存图像：{e}"))?)
    }

    pub fn write(&self, file: File) -> AppResult<()> {
        let writer = BufWriter::new(file);
        let mut encoder = png::Encoder::new(writer, self.w as u32, self.h as u32);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        let mut bytes = Vec::with_capacity(self.data.len() * 3);
        for &p in &self.data {
            bytes.extend_from_slice(&p.to_be_bytes()[1..]);
        }
        writer.write_image_data(&bytes).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())
    }
}

// Multiply all channels by a / 255, rounding independently.
pub fn fade(p: u32, a: u32) -> u32 {
    let scale = |v: u32| {
        let t = (v & 0xff00ff) * a + 0x800080;
        ((t + ((t >> 8) & 0xff00ff)) >> 8) & 0xff00ff
    };
    scale(p) | (scale(p >> 8) << 8)
}
pub fn over(dst: u32, src: u32) -> u32 {
    src.wrapping_add(fade(dst, 255 - (src >> 24)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compositing_uses_premultiplied_channels() {
        assert_eq!(over(0xff295172, fade(0xff0078d7, 55)), 0xff205a87);
        assert_eq!(over(0x78844811, 0), 0x78844811);
        assert_eq!(over(0x11223344, 0xff123456), 0xff123456);
    }
}

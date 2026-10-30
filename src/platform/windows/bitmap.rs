use crate::application::AppResult;
use std::{
    mem::{size_of, zeroed},
    ptr::null_mut,
};
use windows_sys::Win32::Graphics::Gdi::*;

/// A thread-local top-down BGRA DIB and its memory DC. Selection is restored before
/// handles are freed. Raw pixel access is bounded by the allocated dimensions.
pub(super) struct Bitmap {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    pub width: i32,
    pub height: i32,
}
impl Bitmap {
    pub fn new(width: i32, height: i32) -> AppResult<Self> {
        if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
            return Err("无效的绘制尺寸".into());
        }
        // SAFETY: initialized header describes exactly width*height 32-bit pixels.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                let error = std::io::Error::last_os_error();
                DeleteDC(dc);
                return Err(error.into());
            }
            let previous = SelectObject(dc, bitmap);
            let mut result = Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            };
            result.pixels().fill(0);
            Ok(result)
        }
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        // SAFETY: exclusive access to the bitmap's live allocation.
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }
}
impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: all handles are owned, and bitmap is deselected first.
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

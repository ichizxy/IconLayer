//! Premultiplied backing for a child of the real Explorer desktop.
use crate::Result;
use windows::Win32::{
    Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
    Graphics::{
        Direct2D::{Common::*, *},
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        Gdi::*,
    },
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

pub(super) struct Layer {
    pub target: ID2D1DCRenderTarget,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: SIZE,
}
impl Layer {
    pub fn new(factory: &ID2D1Factory, width: u32, height: u32) -> Result<Self> {
        if u64::from(width) * u64::from(height) > 32 * 1024 * 1024 {
            return Err("桌面绘制区域超过单屏安全限制".into());
        }
        unsafe {
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                ..Default::default()
            })?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return Err(windows::core::Error::from_thread().into());
            }
            let size = SIZE {
                cx: width as i32,
                cy: height as i32,
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(
                Some(dc),
                &BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: size.cx,
                        biHeight: -size.cy,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            ) {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(error.into());
                }
            };
            let previous = SelectObject(dc, bitmap.into());
            if previous.is_invalid() {
                let _ = DeleteObject(bitmap.into());
                let _ = DeleteDC(dc);
                return Err("桌面画布无法选择到绘图 DC".into());
            }
            let layer = Self {
                target,
                dc,
                bitmap,
                previous,
                size,
            };
            // This layer owns a fixed DC and a fixed-size DIB. A size
            // change creates a new layer, so repainting needs no rebind.
            layer.target.BindDC(
                layer.dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: size.cx,
                    bottom: size.cy,
                },
            )?;
            Ok(layer)
        }
    }
    pub fn publish(&self, window: HWND) -> Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                window,
                None,
                None,
                Some(&self.size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn pixels(&self, rect: crate::input::Rect) -> Vec<u32> {
        unsafe {
            let _ = GdiFlush();
        }
        (rect.top..rect.bottom)
            .flat_map(|y| {
                (rect.left..rect.right).map(move |x| unsafe { GetPixel(self.dc, x, y).0 })
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn premultiplied_rgba(&self, rect: crate::input::Rect) -> Result<Vec<u8>> {
        if rect.left < 0
            || rect.top < 0
            || rect.right > self.size.cx
            || rect.bottom > self.size.cy
            || rect.left >= rect.right
            || rect.top >= rect.bottom
        {
            return Err("样例裁切不在已提交的 DIB 内".into());
        }
        let mut dib = DIBSECTION::default();
        let expected = std::mem::size_of::<DIBSECTION>() as i32;
        unsafe {
            let _ = GdiFlush();
            let bytes = GetObjectW(
                self.bitmap.into(),
                expected,
                Some((&mut dib as *mut DIBSECTION).cast()),
            );
            if bytes != expected
                || dib.dsBm.bmBits.is_null()
                || dib.dsBm.bmBitsPixel != 32
                || dib.dsBm.bmWidth != self.size.cx
                || dib.dsBmih.biHeight.unsigned_abs() != self.size.cy as u32
                || dib.dsBm.bmWidthBytes < 4 * self.size.cx
            {
                return Err("不能读取当前 32 位分层 DIB".into());
            }
            let stride = dib.dsBm.bmWidthBytes as usize;
            let bits = dib.dsBm.bmBits.cast::<u8>();
            let width = (rect.right - rect.left) as usize;
            let mut rgba = Vec::with_capacity(width * (rect.bottom - rect.top) as usize * 4);
            for y in rect.top..rect.bottom {
                // Layer::new always creates a top-down DIB (negative biHeight).
                // GetObjectW can return the stored height as a positive size;
                // that normalized dimension does not change the backing order.
                let start = y as usize * stride + rect.left as usize * 4;
                for pixel in std::slice::from_raw_parts(bits.add(start), width * 4).chunks_exact(4)
                {
                    rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                }
            }
            Ok(rgba)
        }
    }
}
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Rect;

    #[test]
    fn owned_dc_supports_redraw_and_replacement_at_a_new_size() -> Result<()> {
        let factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        for (width, height) in [(16, 12), (24, 20)] {
            let layer = Layer::new(&factory, width, height)?;
            let last_pixel = Rect {
                left: width as i32 - 1,
                top: height as i32 - 1,
                right: width as i32,
                bottom: height as i32,
            };
            for (r, g, expected) in [(1., 0., [128, 0, 0, 128]), (0., 1., [0, 128, 0, 128])] {
                unsafe {
                    layer.target.BeginDraw();
                    layer.target.Clear(Some(&D2D1_COLOR_F {
                        r,
                        g,
                        b: 0.,
                        a: 128. / 255.,
                    }));
                    layer.target.EndDraw(None, None)?;
                }
                assert_eq!(layer.premultiplied_rgba(last_pixel)?, expected);
            }
        }
        Ok(())
    }
}

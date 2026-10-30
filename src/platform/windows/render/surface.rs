use super::*;
impl Surface {
    pub(super) fn blend_image(
        &mut self,
        image: &crate::application::ports::IconImage,
        rect: Rect,
        clip: Rect,
        grayscale: bool,
    ) {
        let size = image.size as usize;
        if size == 0
            || size.checked_mul(size) != Some(image.pixels.len())
            || rect.width <= 0
            || rect.height <= 0
        {
            return;
        }
        let width = self.width;
        let height = self.height;
        let clipped = rect.intersection(clip).intersection(Rect {
            x: 0,
            y: 0,
            width,
            height,
        });
        let destination = self.pixels();
        // Shell rasters are bounded at 256px. Honor the full physical item size
        // on high DPI without increasing the shared icon cache's memory budget.
        for dy in clipped.y..clipped.y + clipped.height {
            let row = ((i64::from(dy) - i64::from(rect.y)) as u64 * size as u64
                / rect.height as u64) as usize;
            for dx in clipped.x..clipped.x + clipped.width {
                let column = if rect.width as usize == size {
                    (dx - rect.x) as usize
                } else {
                    ((i64::from(dx) - i64::from(rect.x)) as u64 * size as u64 / rect.width as u64)
                        as usize
                };
                let mut source = image.pixels[row * size + column];
                if grayscale {
                    let gray = (((source >> 16) & 255) * 77
                        + ((source >> 8) & 255) * 150
                        + (source & 255) * 29)
                        / 256;
                    source = (source & 0xff000000) | (gray << 16) | (gray << 8) | gray;
                }
                let pixel = &mut destination[(dy * width + dx) as usize];
                let alpha = source >> 24;
                let inverse = 255 - alpha;
                let a = alpha + (*pixel >> 24) * inverse / 255;
                let r = ((source >> 16) & 255) + ((*pixel >> 16) & 255) * inverse / 255;
                let g = ((source >> 8) & 255) + ((*pixel >> 8) & 255) * inverse / 255;
                let b = (source & 255) + (*pixel & 255) * inverse / 255;
                *pixel = (a << 24) | (r << 16) | (g << 8) | b;
            }
        }
    }
    pub(super) fn fill(&mut self, rect: Rect, pixel: u32) {
        let w = self.width;
        let h = self.height;
        let pixels = self.pixels();
        for y in rect.y.max(0)..(rect.y + rect.height).min(h) {
            for x in rect.x.max(0)..(rect.x + rect.width).min(w) {
                pixels[(y * w + x) as usize] = pixel;
            }
        }
    }
    pub(super) fn upload(&self, window: HWND, x: i32, y: i32) -> AppResult<()> {
        let destination = POINT { x, y };
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let origin = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: bitmap/DC remain alive; UpdateLayeredWindow copies their content synchronously.
        if unsafe {
            UpdateLayeredWindow(
                window,
                null_mut(),
                &destination,
                &size,
                self.dc,
                &origin,
                0,
                &blend,
                ULW_ALPHA,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}

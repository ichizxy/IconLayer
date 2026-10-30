//! Inspect native output without repairing/repainting it. GDI may clear alpha
//! while retaining text RGB; an RGB-only print test cannot prove opacity.
use super::*;
use serde::Serialize;
#[derive(Default, Serialize)]
pub(super) struct Statistics {
    pub pixels: usize,
    pub zero_alpha: usize,
    pub full_alpha: usize,
    pub partial_alpha: usize,
    pub zero_alpha_nonzero_rgb: usize,
    pub not_premultiplied: usize,
}
pub(super) fn analyze(pixels: &[u32], width: i32, height: i32, rect: RECT) -> Statistics {
    let mut result = Statistics::default();
    for y in rect.top.max(0)..rect.bottom.min(height) {
        for x in rect.left.max(0)..rect.right.min(width) {
            let pixel = pixels[(y * width + x) as usize];
            let alpha = pixel >> 24;
            result.pixels += 1;
            match alpha {
                0 => result.zero_alpha += 1,
                255 => result.full_alpha += 1,
                _ => result.partial_alpha += 1,
            }
            if alpha == 0 && pixel & 0xffffff != 0 {
                result.zero_alpha_nonzero_rgb += 1;
            }
            if [0, 8, 16]
                .into_iter()
                .any(|shift| (pixel >> shift) & 255 > alpha)
            {
                result.not_premultiplied += 1;
            }
        }
    }
    result
}
#[cfg(test)]
mod checks {
    use super::*;
    #[test]
    fn zero_rgb_change_is_not_opacity_and_gdi_text_rgb_is_not_valid_alpha() {
        let values = [0u32, 0x00ffffff, 0x80402010, 0xff123456];
        let stats = analyze(
            &values,
            2,
            2,
            RECT {
                left: 0,
                top: 0,
                right: 2,
                bottom: 2,
            },
        );
        assert_eq!(stats.zero_alpha, 2);
        assert_eq!(stats.full_alpha, 1);
        assert_eq!(stats.partial_alpha, 1);
        assert_eq!(stats.zero_alpha_nonzero_rgb, 1);
        assert_eq!(stats.not_premultiplied, 1);
        let blank = analyze(
            &values,
            2,
            2,
            RECT {
                left: -2,
                top: -2,
                right: 1,
                bottom: 1,
            },
        );
        assert_eq!(blank.pixels, 1);
        assert_eq!(blank.zero_alpha, 1);
        assert_eq!(blank.not_premultiplied, 0);
    }
}

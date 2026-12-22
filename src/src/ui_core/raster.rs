//! Top-down, tightly packed premultiplied BGRA (0xAARRGGBB). All geometry,
//! including damage clips and the focus pattern, is in physical coordinates.
use crate::{Point, Rect};
use std::ops::Range;

mod image;
pub use image::ImageRef;

#[cfg(test)]
mod tests;

/// Multiply all four channels by `a / 255`, rounding independently. Opacity
/// `a` is in 0..=255.
#[inline]
pub fn fade(p: u32, a: u32) -> u32 {
    debug_assert!(a <= 255);
    let scale = |v: u32| {
        let t = (v & 0xff00ff) * a + 0x800080;
        ((t + ((t >> 8) & 0xff00ff)) >> 8) & 0xff00ff
    };
    scale(p) | (scale(p >> 8) << 8)
}

/// Porter-Duff source over destination. Both inputs are premultiplied.
#[inline]
pub fn over(dst: u32, src: u32) -> u32 {
    src.wrapping_add(fade(dst, 255 - (src >> 24)))
}

/// Interpolate in 256ths: 0 selects `a`, 256 selects `b`, and 128 is
/// exactly halfway.
#[inline]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    debug_assert!(t <= 256);
    let lerp = |x, y| {
        (((x & 0xff00ffu32) * (256 - t) + (y & 0xff00ffu32) * t + 0x800080u32) >> 8) & 0xff00ffu32
    };
    lerp(a, b) | lerp(a >> 8, b >> 8) << 8
}

#[track_caller]
fn pixel_count(w: i32, h: i32) -> usize {
    assert!(w >= 0 && h >= 0, "negative raster extent");
    (w as usize)
        .checked_mul(h as usize)
        .expect("raster too large")
}

/// A borrowed target. The top left pixel of the slice is at `area`'s origin,
/// not at the origin of the current clip.
pub struct Paint<'a> {
    area: Rect,
    clip: Rect,
    data: &'a mut [u32],
}

impl<'a> Paint<'a> {
    /// Clips may extend outside the target. Empty targets draw nothing.
    /// Panics unless both extents fit non-negative i32 and the slice has
    /// exactly one pixel for every point in `area`.
    #[track_caller]
    #[inline]
    pub fn new(area: Rect, clip: Rect, data: &'a mut [u32]) -> Self {
        let w = area.right.checked_sub(area.left).expect("invalid width");
        let h = area.bottom.checked_sub(area.top).expect("invalid height");
        assert_eq!(data.len(), pixel_count(w, h), "invalid target length");
        Self {
            area,
            clip: area.intersection(clip).unwrap_or_default(),
            data,
        }
    }

    #[inline]
    pub fn clip(&self) -> Rect {
        self.clip
    }

    /// Restrict a child pass without changing the parent's clip or stride.
    #[inline]
    pub fn clipped(&mut self, rect: Rect) -> Option<Paint<'_>> {
        Some(Paint {
            area: self.area,
            clip: self.clip.intersection(rect)?,
            data: self.data,
        })
    }

    fn offset(&self, x: i32, y: i32) -> usize {
        let a = self.area;
        (y - a.top) as usize * (a.right - a.left) as usize + (x - a.left) as usize
    }

    fn span(&self, r: Rect, y: i32) -> Range<usize> {
        let start = self.offset(r.left, y);
        start..start + (r.right - r.left) as usize
    }

    /// Copy (rather than blend) from a backdrop with the same extent and
    /// stride as the target, even when the damage touches only one column.
    #[track_caller]
    pub fn restore(&mut self, r: Rect, backdrop: &[u32]) {
        assert_eq!(self.data.len(), backdrop.len(), "invalid backdrop length");
        let Some(r) = self.clip.intersection(r) else {
            return;
        };
        for y in r.top..r.bottom {
            let span = self.span(r, y);
            self.data[span.clone()].copy_from_slice(&backdrop[span]);
        }
    }

    /// Replace pixels without blending, including zero and near-zero alpha.
    pub fn clear(&mut self, r: Rect, color: u32) {
        let Some(r) = self.clip.intersection(r) else {
            return;
        };
        if r.left == self.area.left && r.right == self.area.right {
            let start = self.offset(r.left, r.top);
            let end = self.offset(r.left, r.bottom);
            self.data[start..end].fill(color);
        } else {
            for y in r.top..r.bottom {
                let span = self.span(r, y);
                self.data[span].fill(color);
            }
        }
    }

    pub fn fill(&mut self, r: Rect, color: u32) {
        if color >> 24 == 255 {
            return self.clear(r, color);
        }
        let Some(r) = self.clip.intersection(r) else {
            return;
        };
        for y in r.top..r.bottom {
            let span = self.span(r, y);
            for p in &mut self.data[span] {
                *p = over(*p, color);
            }
        }
    }

    #[inline]
    pub fn dot(&mut self, x: i32, y: i32, color: u32) {
        if self.clip.contains(Point { x, y }) {
            let i = self.offset(x, y);
            self.data[i] = over(self.data[i], color);
        }
    }

    fn outline(&mut self, r: Rect, mut mark: impl FnMut(i32, i32, &mut u32)) {
        let clip = self.clip;
        let mut visit = |x, y| {
            if clip.contains(Point { x, y }) {
                let i = self.offset(x, y);
                mark(x, y, &mut self.data[i]);
            }
        };
        for x in r.left.max(clip.left)..r.right.min(clip.right) {
            visit(x, r.top);
            if let Some(y) = r.bottom.checked_sub(1) {
                visit(x, y);
            }
        }
        let top = r.top.saturating_add(1).max(clip.top);
        let bottom = r.bottom.saturating_sub(1).min(clip.bottom);
        for y in top..bottom {
            visit(r.left, y);
            if let Some(x) = r.right.checked_sub(1) {
                visit(x, y);
            }
        }
    }

    /// Draw both opposing edges even on a zero-width or zero-height marquee.
    pub fn edge(&mut self, r: Rect, color: u32) {
        self.outline(r, |_, _, p| *p = over(*p, color));
    }

    /// Invert alternate RGB samples one pixel inside the bounds. Raise alpha
    /// only as far as necessary to keep the inverted result premultiplied.
    pub fn focus(&mut self, r: Rect) {
        let inset = Rect {
            left: r.left.saturating_add(1),
            top: r.top.saturating_add(1),
            right: r.right.saturating_sub(1),
            bottom: r.bottom.saturating_sub(1),
        };
        self.outline(inset, |x, y, p| {
            if (x ^ y) & 1 != 0 {
                let rgb = *p ^ 0xffffff;
                let alpha = rgb.to_be_bytes().into_iter().max().unwrap();
                *p = (u32::from(alpha) << 24) | (rgb & 0xffffff);
            }
        });
    }
}

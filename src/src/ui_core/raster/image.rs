use super::{Paint, Rect, fade, mix, over, pixel_count};

/// Read-only, tightly packed source. Borrowing keeps storage and cache
/// ownership with the host.
#[derive(Clone, Copy)]
pub struct ImageRef<'a> {
    w: i32,
    h: i32,
    data: &'a [u32],
}

impl<'a> ImageRef<'a> {
    /// Empty images paint nothing. Panics on negative dimensions or a slice
    /// whose length is not exactly `w * h`.
    #[track_caller]
    #[inline]
    pub fn new(w: i32, h: i32, data: &'a [u32]) -> Self {
        assert_eq!(data.len(), pixel_count(w, h), "invalid image length");
        Self { w, h, data }
    }

    /// Square transparent bitmap of the same footprint as [Paint::icon].
    /// Only allocates the returned pixels. Non-positive sizes return no pixels.
    pub fn icon_bitmap(self, size: i32) -> Vec<u32> {
        if size <= 0 {
            return Vec::new();
        }
        let area = Rect {
            right: size,
            bottom: size,
            ..Rect::default()
        };
        let mut data = vec![0; pixel_count(size, size)];
        Paint::new(area, area, &mut data).icon(self, area, 255);
        data
    }

    /// Bilinear filtering of premultiplied channels. Units are 1/256 pixel
    /// from the centre of the first texel. Extend the edges, or return
    /// transparent black for an empty source.
    #[inline]
    pub fn sample_linear(self, x: i64, y: i64) -> u32 {
        if self.data.is_empty() {
            return 0;
        }
        let taps = |p: i64, extent: i32| {
            let last = (extent - 1) as usize;
            let p = p.clamp(0, last as i64 * 256);
            let lo = (p >> 8) as usize;
            (lo, (lo + 1).min(last), (p & 255) as u32)
        };
        let (l, r, u) = taps(x, self.w);
        let (a, b, t) = taps(y, self.h);
        let row = |i| {
            let start = i * self.w as usize;
            mix(self.data[start + l], self.data[start + r], u)
        };
        mix(row(a), row(b), t)
    }
}

fn scale(n: i32, src: i32, dst: i32) -> i32 {
    (i64::from(n) * i64::from(src) / i64::from(dst)) as i32
}

// Align pixel centres, retaining eight fractional bits before interpolation.
fn centre(n: i32, src: i32, dst: i32) -> i64 {
    let p = (i64::from(n) * 2 + 1) * i64::from(src);
    let d = i64::from(dst);
    let fixed = match p.checked_mul(128) {
        Some(p) => p / d,
        None => (p / d) * 128 + (p % d) * 128 / d,
    };
    fixed - 128
}

#[inline]
fn blend(dst: &mut u32, src: u32, alpha: u32) {
    let ink = if alpha == 255 { src } else { fade(src, alpha) };
    *dst = over(*dst, ink);
}

impl Paint<'_> {
    /// Nearest-neighbour blend with opacity. The sampling grid always starts
    /// at the original destination, even for a one-column damage strip.
    pub fn image(&mut self, image: ImageRef<'_>, left: i32, top: i32, w: i32, h: i32, alpha: u32) {
        let dest = Rect {
            left,
            top,
            right: left.saturating_add(w),
            bottom: top.saturating_add(h),
        };
        let Some(r) = self.clip.intersection(dest) else {
            return;
        };
        if image.data.is_empty() || alpha == 0 {
            return;
        }
        for y in r.top..r.bottom {
            let source = scale(y - top, image.h, h) as usize * image.w as usize;
            let span = self.span(r, y);
            for (x, out) in (r.left - left..r.right - left).zip(&mut self.data[span]) {
                let u = if image.w == w {
                    x
                } else {
                    scale(x, image.w, w)
                };
                let pixel = image.data[source + u as usize];
                if pixel >> 24 != 0 {
                    blend(out, pixel, alpha);
                }
            }
        }
    }

    /// Nearest-neighbour icon in a square whose side is the slot width.
    /// Preserve integer truncation, including a thin axis rounding to zero.
    pub fn icon(&mut self, image: ImageRef<'_>, r: Rect, alpha: u32) {
        let size = r.right.saturating_sub(r.left);
        if size <= 0 || r.top >= r.bottom || image.data.is_empty() {
            return;
        }
        let max = image.w.max(image.h);
        let (w, h) = (scale(size, image.w, max), scale(size, image.h, max));
        self.image(
            image,
            r.left + (size - w) / 2,
            r.top.saturating_add((size - h) / 2),
            w,
            h,
            alpha,
        );
    }

    /// Bilinear, aspect-fitted icon for animated or rectangular slots. Keep
    /// at least one pixel on each axis. At native square size use the exact
    /// same source pixels (including transparent cutouts) as [Self::icon].
    pub fn smooth_icon(&mut self, image: ImageRef<'_>, r: Rect, alpha: u32) {
        let (w, h) = (
            r.right.saturating_sub(r.left),
            r.bottom.saturating_sub(r.top),
        );
        let size = w.min(h);
        if size <= 0 || image.data.is_empty() || alpha == 0 {
            return;
        }
        let max = image.w.max(image.h);
        if size == max && w == h {
            self.icon(image, r, alpha);
            return;
        }
        let width = scale(size, image.w, max).max(1);
        let height = scale(size, image.h, max).max(1);
        let left = r.left + (w - width) / 2;
        let top = r.top + (h - height) / 2;
        let Some(clip) = self.clip.intersection(Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }) else {
            return;
        };
        for y in clip.top..clip.bottom {
            let v = centre(y - top, image.h, height);
            let span = self.span(clip, y);
            for (x, out) in (clip.left..clip.right).zip(&mut self.data[span]) {
                let pixel = image.sample_linear(centre(x - left, image.w, width), v);
                if pixel != 0 {
                    blend(out, pixel, alpha);
                }
            }
        }
    }
}

//! Spatial filtering of supplied pixels. Both reduction paths share the
//! same blur but interpolate in different orders and at different phases.
use crate::raster::mix;

/// Crossfade two equally sized planes. Both endpoints are exact.
pub fn dissolve(out: &mut [u32], a: &[u32], b: &[u32], light: u8) {
    assert_eq!(out.len(), a.len());
    assert_eq!(out.len(), b.len());
    let t = u32::from(light) + u32::from(light > 127);
    for ((p, &a), &b) in out.iter_mut().zip(a).zip(b) {
        *p = mix(a, b, t);
    }
}

/// Eight-pixel area prefilter followed by a separable binomial blur.
/// Retain just 1/64 of the source, interpolate only inside damaged glass.
#[derive(Clone)]
pub struct Fog {
    data: Vec<u32>,
    w: usize,
    h: usize,
}

impl Fog {
    /// Reduce a non-empty, tightly packed, opaque backdrop.
    pub fn new(src: &[u32], width: usize) -> Self {
        assert!(width > 0 && !src.is_empty() && src.len().is_multiple_of(width));
        let height = src.len() / width;
        let w = width.div_ceil(8);
        let h = height.div_ceil(8);
        let mut data = Vec::with_capacity(w * h);
        for tile in src.chunks(width * 8) {
            for x in (0..width).step_by(8) {
                let right = (x + 8).min(width);
                let (mut rb, mut g) = (0, 0);
                for row in tile.chunks_exact(width) {
                    for &p in &row[x..right] {
                        rb += p & 0xff00ff;
                        g += p & 0xff00;
                    }
                }
                let n = ((right - x) * (tile.len() / width)) as u32;
                let avg = |v: u32| (v + n / 2) / n;
                data.push(0xff000000 | avg(rb >> 16) << 16 | avg(g >> 8) << 8 | avg(rb & 65535));
            }
        }
        blur(&mut data, w, h);
        Self { data, w, h }
    }

    /// Blend the filtered planes, without re-filtering the full backdrop.
    pub fn blend(&mut self, a: &Self, b: &Self, light: u8) {
        assert_eq!((self.w, self.h), (a.w, a.h));
        assert_eq!((self.w, self.h), (b.w, b.h));
        dissolve(&mut self.data, &a.data, &b.data, light);
    }

    #[inline]
    pub(super) fn sample(&self, x: usize, y: usize) -> u32 {
        let axis = |v: usize, len: usize| {
            let p = (2 * v).saturating_sub(7);
            (p >> 4, ((p >> 4) + 1).min(len - 1), ((p & 15) * 16) as u32)
        };
        let (a, b, t) = axis(x, self.w);
        let (c, d, u) = axis(y, self.h);
        let row = |j| mix(self.data[j * self.w + a], self.data[j * self.w + b], t);
        mix(row(c), row(d), u)
    }
}

pub(super) fn blur(data: &mut [u32], w: usize, h: usize) {
    let mut temp = vec![0; data.len()];
    for _ in 0..2 {
        sweep(data, &mut temp, w, h);
        sweep(&temp, data, h, w);
    }
}

// Clamp only at actual texture edges. Transpose on write for the next sweep.
fn sweep(src: &[u32], dst: &mut [u32], w: usize, h: usize) {
    for (y, row) in src.chunks_exact(w).enumerate() {
        for x in 0..w {
            let a = row[x.saturating_sub(2)];
            let b = row[x.saturating_sub(1)];
            let c = row[x];
            let d = row[(x + 1).min(w - 1)];
            let e = row[(x + 2).min(w - 1)];
            let sum = |mask: u32| -> u32 {
                let n = (a & mask) + 4 * (b & mask) + 6 * (c & mask) + 4 * (d & mask) + (e & mask);
                ((n + (mask & 0x80808)) >> 4) & mask
            };
            dst[x * h + y] = 0xff000000 | sum(0xff00ff) | sum(0xff00);
        }
    }
}

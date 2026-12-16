//! A filtered, opaque texture with fixed physical sampling phase.
use super::filter::blur;
use crate::Rect;
use crate::budget::{DESKTOP, physical_size};
use crate::raster::{mix, over};
use std::sync::Arc;

/// A single immutable texture, prefiltered at its reduced resolution. Views
/// share the texels and keep their original filter halo and fractional taps.
pub struct Texture {
    bounds: Rect,
    width: usize,
    data: Arc<Vec<u32>>,
    x: Vec<Tap>,
    y: Vec<Tap>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Tap {
    lo: u16,
    hi: u16,
    t: u16,
}

// Map physical pixel centres to texel centres, including fractional
// reductions and the clamped half-texels at the two screen edges.
fn axis(len: usize, texels: usize) -> Vec<Tap> {
    let (length, count) = (len as u64, texels as u64);
    (0..len)
        .map(|i| {
            let p = (((2 * i as u64 + 1) * count * 128 + length / 2) / length)
                .saturating_sub(128)
                .min((count - 1) * 256);
            Tap {
                lo: (p >> 8) as u16,
                hi: p.div_ceil(256) as u16,
                t: (p & 255) as u16,
            }
        })
        .collect()
}

impl Texture {
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Export a clipped light plane to a compositor. Coordinates are relative
    /// to its first texel, in 256ths. Preserve the original viewport phase:
    /// re-scaling a cropped texture would introduce seams between patches.
    pub fn samples(
        &self,
        area: Rect,
    ) -> (
        impl Iterator<Item = u32> + '_,
        impl Iterator<Item = u32> + '_,
        impl ExactSizeIterator<Item = &[u32]> + '_,
    ) {
        assert_eq!(self.bounds.intersection(area), Some(area));
        let xs = &self.x
            [(area.left - self.bounds.left) as usize..(area.right - self.bounds.left) as usize];
        let ys = &self.y
            [(area.top - self.bounds.top) as usize..(area.bottom - self.bounds.top) as usize];
        let x = xs[0].lo as usize..xs.last().unwrap().hi as usize + 1;
        let y = ys[0].lo as usize..ys.last().unwrap().hi as usize + 1;
        fn positions(axis: &[Tap]) -> impl Iterator<Item = u32> + '_ {
            axis.iter()
                .map(|tap| u32::from(tap.lo - axis[0].lo) * 256 + u32::from(tap.t))
        }
        (
            positions(xs),
            positions(ys),
            y.map(move |row| {
                let offset = row * self.width;
                &self.data[offset + x.start..offset + x.end]
            }),
        )
    }

    /// Bind an opaque, already area-reduced plane to physical coordinates.
    /// Reject invalid dimensions, non-opaque pixels and oversized planes
    /// before allocating tap tables or applying the spatial filter.
    pub fn new(bounds: Rect, width: usize, height: usize, mut pixels: Vec<u32>) -> Option<Self> {
        let (w, h) = physical_size(bounds)?;
        if !DESKTOP.accepts_plane(w, h, width, height)
            || pixels.len() != width * height
            || pixels.iter().any(|p| p >> 24 != 255)
        {
            return None;
        }
        blur(&mut pixels, width, height);
        Some(Self {
            bounds,
            width,
            data: Arc::new(pixels),
            x: axis(w, width),
            y: axis(h, height),
        })
    }

    /// Compare both full frames at the same physical position, before cropping.
    pub fn changed_in(&self, older: &Self, screen: Rect) -> bool {
        self.changed(older, screen).is_some()
    }

    /// Rebase a physical screen rectangle to a zero-origin canvas. Keep the
    /// full filter halo and exact sample phase; only copy the two tap spans.
    /// Offscreen margins clamp to the nearest edge, never stretch the crop.
    pub fn viewport(&self, screen: Rect) -> Option<Arc<Self>> {
        self.bounds.intersection(screen)?;
        let crop = |axis: &[Tap], origin: i32, start: i32, len: i32| {
            (0..len)
                .map(|i| {
                    let at = (start + i).saturating_sub(origin);
                    axis[at.clamp(0, axis.len() as i32 - 1) as usize]
                })
                .collect()
        };
        let (w, h) = physical_size(screen)?;
        let (w, h) = (w as i32, h as i32);
        Some(Arc::new(Self {
            bounds: Rect {
                right: w,
                bottom: h,
                ..Default::default()
            },
            width: self.width,
            data: self.data.clone(),
            x: crop(&self.x, self.bounds.left, screen.left, w),
            y: crop(&self.y, self.bounds.top, screen.top, h),
        }))
    }

    // Do the vertical mix once per contributing texel rather than per
    // output pixel. A one-pixel clip uses exactly the same taps as a full row.
    pub(super) fn row<'a>(&'a self, y: i32, area: Rect, scratch: &'a mut Vec<u64>) -> Row<'a> {
        let tap = self.y[(y - self.bounds.top) as usize];
        let first = self.x[(area.left - self.bounds.left) as usize].lo as usize;
        let end = self.x[(area.right - 1 - self.bounds.left) as usize].hi as usize + 1;
        let row = |i: u16| {
            let at = i as usize * self.width;
            &self.data[at + first..at + end]
        };
        scratch.clear();
        scratch.extend(
            row(tap.lo)
                .iter()
                .zip(row(tap.hi))
                .map(|(&a, &b)| widen(mix(a, b, tap.t.into()))),
        );
        Row {
            left: self.bounds.left,
            x: &self.x,
            first,
            data: scratch,
        }
    }

    /// Damage within a physical clip, including the interpolation halo.
    /// A change to the covered area invalidates the entire clip.
    pub fn changed(&self, older: &Self, clip: Rect) -> Option<Rect> {
        let visible = self.bounds.intersection(clip);
        if visible != older.bounds.intersection(clip) {
            return Some(clip);
        }
        let r = visible?;
        if self.bounds != older.bounds
            || self.width != older.width
            || self.data.len() != older.data.len()
        {
            return Some(r);
        }
        let b = self.bounds;
        let xs = &self.x[(r.left - b.left) as usize..(r.right - b.left) as usize];
        let ys = &self.y[(r.top - b.top) as usize..(r.bottom - b.top) as usize];
        // A stationary texture still moves behind a dragged viewport.
        if xs != &older.x[(r.left - b.left) as usize..(r.right - b.left) as usize]
            || ys != &older.y[(r.top - b.top) as usize..(r.bottom - b.top) as usize]
        {
            return Some(r);
        }
        let x0 = xs[0].lo as usize;
        let x1 = xs.last()?.hi as usize + 1;
        let (mut left, mut right, mut top, mut bottom) = (x1, 0, usize::MAX, 0);
        for y in ys[0].lo as usize..=ys.last()?.hi as usize {
            let at = y * self.width;
            let span = at + x0..at + x1;
            let (a, b) = (&self.data[span.clone()], &older.data[span]);
            if a == b {
                continue;
            }
            top = top.min(y);
            bottom = y;
            let mut pairs = a.iter().zip(b);
            if left > x0 {
                left = left.min(x0 + pairs.clone().position(|(a, b)| a != b)?);
            }
            if right < x1 - 1 {
                right = right.max(x0 + pairs.rposition(|(a, b)| a != b)?);
            }
        }
        (top <= bottom).then(|| Rect {
            left: r.left + xs.partition_point(|p| (p.hi as usize) < left) as i32,
            right: r.left + xs.partition_point(|p| (p.lo as usize) <= right) as i32,
            top: r.top + ys.partition_point(|p| (p.hi as usize) < top) as i32,
            bottom: r.top + ys.partition_point(|p| (p.lo as usize) <= bottom) as i32,
        })
    }
}

pub(super) struct Row<'a> {
    left: i32,
    x: &'a [Tap],
    first: usize,
    data: &'a [u64],
}

// One 16-bit lane per channel (A,G,R,B). The largest weighted sum is
// 255*256+128, so no lane carries. Keep these lanes through interpolation
// and source-over rather than unpacking the same texel for every pixel.
const LANES: u64 = 0x00ff_00ff_00ff_00ff;
const HALF: u64 = 0x0080_0080_0080_0080;

fn widen(p: u32) -> u64 {
    let p = u64::from(p);
    (p | p << 24) & LANES
}

fn pack(p: u64) -> u32 {
    (p | p >> 24) as u32
}

impl Row<'_> {
    #[inline]
    fn interpolate(&self, p: Tap) -> u64 {
        let a = self.data[p.lo as usize - self.first];
        let b = self.data[p.hi as usize - self.first];
        let t = u64::from(p.t);
        ((a * (256 - t) + b * t + HALF) >> 8) & LANES
    }

    #[inline]
    pub(super) fn sample(&self, x: i32) -> u32 {
        pack(self.interpolate(self.x[(x - self.left) as usize]))
    }

    // Fully transmitted light in the flat interior. A lower layer
    // (including its fractional shadow) is still in front.
    pub(super) fn composite(
        &self,
        left: i32,
        dst: &mut [u32],
        layer: &[u32],
        tint: u32,
        clear: u32,
    ) {
        let taps = &self.x[(left - self.left) as usize..];
        for ((d, &pixel), &tap) in dst.iter_mut().zip(layer).zip(taps) {
            let src = if pixel == 0 { tint } else { over(tint, pixel) };
            if *d == clear {
                let v = self.interpolate(tap) * u64::from(255 - (src >> 24)) + HALF;
                // Same rounded /255 as raster::fade, not a /256 approximation.
                let rest = ((v + ((v >> 8) & LANES)) >> 8) & LANES;
                *d = src.wrapping_add(pack(rest));
            } else {
                let behind = if *d >> 24 == 255 {
                    *d
                } else {
                    over(pack(self.interpolate(tap)), *d)
                };
                *d = over(behind, src);
            }
        }
    }
}

#[cfg(test)]
mod viewport_tests {
    use super::*;

    #[test]
    fn wide_rows_match_scalar_sampling_and_over_at_every_phase_and_alpha() {
        let taps = (0..256)
            .map(|t| Tap { lo: 5, hi: 6, t })
            .collect::<Vec<_>>();
        for (a, b) in [
            (0xff00ffff, 0xffff0000),
            (0xffff00fd, 0xff004200),
            (0, u32::MAX),
        ] {
            let row = Row {
                left: -85,
                x: &taps,
                first: 5,
                data: &[widen(a), widen(b)],
            };
            for tint in [0, 0x94287365] {
                for alpha in 0..256 {
                    let src = crate::raster::fade(0xffd90801, alpha);
                    let mut dst = [0x01000000; 256];
                    dst[37] = 0x82113612;
                    dst[149] = 0xffc2763e;
                    let original = dst;
                    row.composite(row.left, &mut dst, &[src; 256], tint, 0x01000000);
                    for (t, d) in dst.into_iter().enumerate() {
                        let light = mix(a, b, t as u32);
                        assert_eq!(row.sample(row.left + t as i32), light);
                        let behind = match original[t] {
                            0x01000000 => light,
                            pixel => over(light, pixel),
                        };
                        assert_eq!(d, over(behind, over(tint, src)), "phase={t} alpha={alpha}");
                    }
                }
            }
        }
    }

    #[test]
    fn moving_viewport_keeps_the_full_frames_filter_and_phase() {
        let area = Rect {
            left: -581,
            top: -147,
            right: 522,
            bottom: 369,
        };
        let pixels = (0..137 * 64)
            .map(|i| 0xff000000 | ((i % 137) << 16) | ((i / 137) * 3))
            .collect();
        let frame = Texture::new(area, 137, 64, pixels).unwrap();
        let view = Rect {
            left: -603,
            top: -150,
            right: 100,
            bottom: 172,
        };
        let crop = frame.viewport(view).unwrap();
        assert!(Arc::ptr_eq(&frame.data, &crop.data));
        assert!(crop.changed_in(&frame, crop.bounds));
        for y in [0, 3, 19, 244, 321] {
            let mut whole = Vec::new();
            let mut local = Vec::new();
            let a = frame.row((view.top + y).max(area.top), area, &mut whole);
            let b = crop.row(y, crop.bounds, &mut local);
            for x in 0..crop.bounds.right {
                assert_eq!(a.sample((view.left + x).max(area.left)), b.sample(x));
            }
        }
        let other = frame
            .viewport(Rect {
                left: view.left + 1,
                right: view.right + 1,
                ..view
            })
            .unwrap();
        assert_eq!(other.changed(&crop, crop.bounds), Some(crop.bounds));
        assert_eq!(
            frame.viewport(view).unwrap().changed(&crop, crop.bounds),
            None
        );
        assert!(
            frame
                .viewport(Rect {
                    right: area.left,
                    ..view
                })
                .is_none()
        );
        assert!(
            frame
                .viewport(Rect {
                    left: i32::MIN,
                    right: i32::MAX,
                    ..view
                })
                .is_none()
        );
    }
}

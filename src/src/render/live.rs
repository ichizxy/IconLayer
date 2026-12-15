//! A live frame is a single immutable, already area-reduced desktop.
//! The producer handles the filter. The UI only expands visible glass.
use super::{Arc, Canvas, Rect, Scene, backdrop, intersection, mix, over};

pub(crate) struct Wallpaper {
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

impl Wallpaper {
    pub(crate) fn new(
        bounds: Rect,
        width: usize,
        height: usize,
        mut pixels: Vec<u32>,
    ) -> Option<Self> {
        let w = usize::try_from(bounds.right.checked_sub(bounds.left)?).ok()?;
        let h = usize::try_from(bounds.bottom.checked_sub(bounds.top)?).ok()?;
        if w > 32768
            || h > 32768
            || w * h > 1 << 27
            || !(1..=w.min(4096)).contains(&width)
            || !(1..=h.min(4096)).contains(&height)
            || width * height > 1 << 21
            || pixels.len() != width * height
            || pixels.iter().any(|p| p >> 24 != 255)
        {
            return None;
        }
        backdrop::blur(&mut pixels, width, height);
        Some(Self {
            bounds,
            width,
            data: Arc::new(pixels),
            x: axis(w, width),
            y: axis(h, height),
        })
    }

    /// Compare both full frames at the same physical position, before cropping.
    pub(crate) fn changed_in(&self, older: &Self, screen: Rect) -> bool {
        let clip = intersection(self.bounds, screen);
        clip != intersection(older.bounds, screen)
            || clip.is_some_and(|r| self.changed(older, r).is_some())
    }

    /// Rebase a physical screen rectangle to a zero-origin canvas. Keep the
    /// full filter halo and exact sample phase; only copy the two tap spans.
    /// Offscreen margins clamp to the nearest edge, never stretch the crop.
    pub(crate) fn viewport(&self, screen: Rect) -> Option<Arc<Self>> {
        intersection(self.bounds, screen)?;
        let crop = |axis: &[Tap], origin: i32, start: i32, len: i32| {
            (0..len)
                .map(|i| {
                    let at = (start + i).saturating_sub(origin);
                    axis[at.clamp(0, axis.len() as i32 - 1) as usize]
                })
                .collect()
        };
        let w = screen.right.checked_sub(screen.left)?;
        let h = screen.bottom.checked_sub(screen.top)?;
        if w > 32768 || h > 32768 || w * h > 1 << 27 {
            return None;
        }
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

    // Compare the filtered texels (including the interpolation halo) under
    // this pane. A moving object on another monitor needn't redraw this one.
    fn changed(&self, older: &Self, r: Rect) -> Option<Rect> {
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

    // Fully transmitted light in the flat interior. A lower pane or
    // desktop icon (including its fractional shadow) is still in front.
    pub(super) fn composite(&self, left: i32, dst: &mut [u32], layer: &[u32], tint: u32) {
        let taps = &self.x[(left - self.left) as usize..];
        for ((d, &pixel), &tap) in dst.iter_mut().zip(layer).zip(taps) {
            let src = if pixel == 0 { tint } else { over(tint, pixel) };
            if *d == 0x01000000 {
                let v = self.interpolate(tap) * u64::from(255 - (src >> 24)) + HALF;
                // Same rounded /255 as pixels::fade, not a /256 approximation.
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

fn change(before: Option<&Wallpaper>, after: Option<&Wallpaper>, clip: Rect) -> Option<Rect> {
    match (before, after) {
        (Some(a), Some(b)) if std::ptr::eq(a, b) => None,
        (Some(a), Some(b)) => b.changed(a, clip),
        (None, None) => None,
        _ => Some(clip),
    }
}

impl Scene {
    pub(super) fn wallpaper_damage(&self, old: &Self, bounds: Rect, dirty: &mut Vec<Rect>) {
        if self.wallpaper.is_none() && old.wallpaper.is_none() {
            return;
        }
        for pane in self.panels.glass(bounds) {
            if !dirty.iter().any(|&r| intersection(r, pane) == Some(pane))
                && let Some(clip) =
                    change(old.wallpaper.as_deref(), self.wallpaper.as_deref(), pane)
            {
                // Keep distant panes separate even on a crowded desktop.
                dirty.push(clip);
            }
        }
    }
}

impl Canvas {
    pub(crate) fn wallpaper_bounds(&self) -> Option<Rect> {
        self.desktop_theme.as_ref()?;
        let scene = self.previous.as_ref()?;
        (self.contrast.is_none()
            && scene.contrast.is_none()
            && scene.panels.glass(self.bounds).next().is_some())
        .then_some(self.bounds)
    }

    pub(crate) fn set_wallpaper(&mut self, frame: Option<Arc<Wallpaper>>) -> bool {
        if frame.as_ref().is_some_and(|f| {
            f.bounds != self.bounds
                || self.desktop_theme.is_none()
                || self.contrast.is_some()
                || self.previous.is_some() && self.wallpaper_bounds().is_none()
        }) {
            return false;
        }
        let old = std::mem::replace(&mut self.wallpaper, frame);
        // Keep the latest texture even when every visible pane is unchanged:
        // a subsequent move can expose pixels outside the current footprints.
        if let Some(scene) = &self.previous {
            scene
                .panels
                .glass(self.bounds)
                .any(|r| change(old.as_deref(), self.wallpaper.as_deref(), r).is_some())
        } else {
            change(old.as_deref(), self.wallpaper.as_deref(), self.bounds).is_some()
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
                    let src = super::super::fade(0xffd90801, alpha);
                    let mut dst = [0x01000000; 256];
                    dst[37] = 0x82113612;
                    dst[149] = 0xffc2763e;
                    let original = dst;
                    row.composite(row.left, &mut dst, &[src; 256], tint);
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
            .map(|i| 0xff000000 | ((i % 137) << 16) | (i / 137) * 3)
            .collect();
        let frame = Wallpaper::new(area, 137, 64, pixels).unwrap();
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

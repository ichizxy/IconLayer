//! One uniform grid over the entire virtual rectangle. Round bin boundaries
//! once in desktop coordinates, then clip at leaf edges. A bin straddling two
//! players therefore includes the right number of pixels from each.
use super::Frame;
use std::ops::Range;
use ui_core::{
    Rect,
    budget::{DESKTOP, SCALE},
};
use windows::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, RECT},
    core::Result,
};

pub(super) struct Desktop {
    width: usize,
    expected: usize,
    sums: Vec<u64>,
}

impl Desktop {
    pub(super) fn new(bounds: RECT) -> Result<Self> {
        let (width, height) = DESKTOP
            .capture_grid(Rect {
                left: bounds.left,
                top: bounds.top,
                right: bounds.right,
                bottom: bounds.bottom,
            })
            .ok_or(E_INVALIDARG)?;
        Ok(Self {
            width,
            expected: ((bounds.right - bounds.left) * (bounds.bottom - bounds.top)) as usize,
            sums: vec![0; width * height],
        })
    }

    pub(super) fn frame(&self) -> Result<Frame> {
        let mut pixels = Vec::with_capacity(self.sums.len());
        let mut sampled = 0;
        for &sum in &self.sums {
            let n = (sum >> 48) as u32;
            if n == 0 {
                return Err(E_FAIL.into());
            }
            sampled += n as usize;
            let mean = |v: u16| (u32::from(v) + n / 2) / n;
            pixels.push(
                0xff00_0000
                    | (mean((sum >> 16) as u16) << 16)
                    | (mean((sum >> 32) as u16) << 8)
                    | mean(sum as u16),
            );
        }
        if sampled != self.expected {
            return Err(E_FAIL.into());
        }
        Ok(Frame {
            width: self.width,
            height: pixels.len() / self.width,
            pixels,
        })
    }
}

struct Axis {
    offset: usize,
    spans: Vec<Range<usize>>,
}

fn axis(origin: i32, end: i32, start: i32, stop: i32) -> Axis {
    let len = (end - origin) as usize;
    let n = len / SCALE;
    let left = (start - origin) as usize;
    let right = (stop - origin) as usize;
    let edge = |i| (i * len + n / 2) / n;
    let offset = (0..n).take_while(|i| edge(i + 1) <= left).count();
    let spans = (offset..n)
        .take_while(|&i| edge(i) < right)
        .map(|i| edge(i).max(left) - left..edge(i + 1).min(right) - left)
        .collect();
    Axis { offset, spans }
}

pub(super) struct Tile {
    stride: usize,
    x: Axis,
    y: Axis,
    previous: Vec<u64>,
}

impl Tile {
    pub(super) fn new(bounds: RECT, rect: RECT) -> Self {
        let x = axis(bounds.left, bounds.right, rect.left, rect.right);
        let y = axis(bounds.top, bounds.bottom, rect.top, rect.bottom);
        let previous = vec![0; x.spans.len() * y.spans.len()];
        Self {
            stride: (rect.right - rect.left) as usize,
            x,
            y,
            previous,
        }
    }

    pub(super) fn update(&mut self, pixels: &[u32], desktop: &mut Desktop) -> bool {
        let mut dirty = false;
        let mut previous = self.previous.iter_mut();
        for (iy, rows) in self.y.spans.iter().enumerate() {
            let base = (self.y.offset + iy) * desktop.width + self.x.offset;
            for (ix, cols) in self.x.spans.iter().enumerate() {
                // Max 15 x 15 pixels per bin, so each channel sum fits in
                // 16 bits. Pack [count, green, red, blue]; no cross-lane carry.
                let mut rb = 0u32;
                let mut g = 0u32;
                for y in rows.clone() {
                    let j = y * self.stride;
                    let line = &pixels[j + cols.start..j + cols.end];
                    let add = |p: u32| {
                        rb = rb.wrapping_add(p & 0xff00ff);
                        g = g.wrapping_add(p & 0x00ff00);
                    };
                    // Expose the common constant width to the vectorizer.
                    if let Ok(chunk) = <&[u32; SCALE]>::try_from(line) {
                        chunk.iter().copied().for_each(add);
                    } else {
                        line.iter().copied().for_each(add);
                    }
                }
                let count = (rows.len() * cols.len()) as u64;
                let sum = (count << 48) | ((g as u64) << 24) | rb as u64;
                let old = previous.next().unwrap();
                if *old != sum {
                    desktop.sums[base + ix] = desktop.sums[base + ix] - *old + sum;
                    *old = sum;
                    dirty = true;
                }
            }
        }
        dirty
    }
}

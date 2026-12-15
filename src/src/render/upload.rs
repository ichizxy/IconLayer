//! Optional upload plan for a single, purely photographic change.
use super::{LayerFrame, Rect, enclosing};
use std::sync::atomic::{AtomicU64, Ordering};

// Windows can recycle a DC handle after nested display changes. Receipts
// must identify the actual raster even across replacement canvases.
pub(super) fn next_raster() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

const LIMIT: usize = 4;

#[derive(Clone, Copy)]
pub(super) struct Patches {
    areas: [Rect; LIMIT],
    len: usize,
}

impl Patches {
    pub(super) fn separated(areas: &[Rect]) -> Option<Self> {
        if !(2..=LIMIT).contains(&areas.len()) {
            return None;
        }
        // Multiple ULWs aren't atomic. Never split a pane, adjacent
        // glass, or any movement of foreground content between calls.
        for (i, a) in areas.iter().enumerate() {
            if areas[..i].iter().any(|b| {
                a.left.max(b.left) - a.right.min(b.right) < 64
                    && a.top.max(b.top) - a.bottom.min(b.bottom) < 64
            }) {
                return None;
            }
        }
        let pixels = |r: Rect| i64::from(r.right - r.left) * i64::from(r.bottom - r.top);
        let span = pixels(areas.iter().copied().reduce(enclosing)?);
        // Keep small and dense updates on the single-call path.
        if span < 1024 * 1024 || areas.iter().copied().map(pixels).sum::<i64>() * 2 > span {
            return None;
        }
        let mut patches = Self {
            areas: [Rect::default(); LIMIT],
            len: areas.len(),
        };
        patches.areas[..areas.len()].copy_from_slice(areas);
        Some(patches)
    }
}

impl LayerFrame {
    /// Empty means a complete upload, including invalidations without
    /// raster changes. The public damage envelope remains authoritative.
    pub(crate) fn patches(&self) -> &[Rect] {
        if self.dirty == Some(self.bounds) {
            &[]
        } else if let Some(p) = &self.sparse {
            &p.areas[..p.len]
        } else {
            self.dirty.as_slice()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_nearby_or_excessive_patches_stay_together() {
        let a = Rect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 800,
        };
        let b = Rect {
            left: 2400,
            right: 3200,
            ..a
        };
        assert!(Patches::separated(&[a, b]).is_some());
        let dense = Rect {
            left: 900,
            right: 1700,
            ..a
        };
        assert!(Patches::separated(&[a, dense]).is_none());
        let near = Rect {
            left: 805,
            right: 810,
            ..a
        };
        assert!(Patches::separated(&[a, near, b]).is_none());
        let small = [a, b].map(|r| Rect { bottom: 100, ..r });
        assert!(Patches::separated(&small).is_none());
        let many = [0, 1, 2, 3, 4].map(|i| Rect {
            left: i * 2400,
            right: i * 2400 + 800,
            ..a
        });
        assert!(Patches::separated(&many).is_none());
    }
}

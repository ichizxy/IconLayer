//! Physical repaint regions for one retained frame. Painting a patch restores
//! its background first; submitting several patches need not be atomic.
use crate::Rect;

// Bound scene traversals during a reflow or a burst of texture updates.
const MAX_FOREGROUND_PATCHES: usize = 16;
// Split only large, sparse photographic updates with well separated panes.
const MAX_UPLOAD_PATCHES: usize = 4;
const MIN_GAP_PX: i32 = 64;
const MIN_SPAN_PIXELS: u64 = 1024 * 1024;

fn pixels(r: Rect) -> u64 {
    u64::from(r.right.abs_diff(r.left)) * u64::from(r.bottom.abs_diff(r.top))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Band {
    pub rect: Rect,
    pub fill: u32,
    pub edge: u32,
}

pub enum GlassChange {
    /// The backdrop appeared or disappeared. Repaint the entire pane.
    Source,
    /// Only these pixels of the existing photograph changed.
    Photo(Rect),
}

pub struct Damage {
    bounds: Rect,
    areas: Vec<Rect>,
    photo_only: bool,
}

impl Damage {
    pub fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            areas: Vec::new(),
            photo_only: true,
        }
    }

    /// Keep distant ghosts and perpendicular marquee strips separate.
    /// Merge consecutive patches when that costs no extra pixel visits.
    pub fn include(&mut self, rect: Rect) {
        let Some(clip) = self.bounds.intersection(rect) else {
            return;
        };
        self.photo_only = false;
        if let Some(last) = self.areas.last_mut() {
            let both = last.enclosing(clip);
            if pixels(both) <= pixels(*last).saturating_add(pixels(clip)) {
                *last = both;
                return;
            }
        }
        if self.areas.len() >= MAX_FOREGROUND_PATCHES {
            let all = self.areas.drain(..).fold(clip, Rect::enclosing);
            self.areas.push(all);
        } else {
            self.areas.push(clip);
        }
    }

    pub fn band(&mut self, old: Option<Band>, new: Option<Band>) {
        if old == new {
            return;
        }
        if let Some((a, b)) = old.zip(new)
            && a.fill == b.fill
            && a.edge == b.edge
            && a.rect.overlaps(b.rect)
        {
            // The common interior has the desired blend. Sweep each moving
            // one-pixel edge, including its old and new positions.
            let (a, b) = (a.rect, b.rect);
            let span = a.enclosing(b);
            for (from, to) in [(a.left, b.left), (a.right, b.right)] {
                if from != to {
                    self.include(Rect {
                        left: from.min(to).saturating_sub(1),
                        right: from.max(to).saturating_add(1),
                        ..span
                    });
                }
            }
            for (from, to) in [(a.top, b.top), (a.bottom, b.bottom)] {
                if from != to {
                    self.include(Rect {
                        top: from.min(to).saturating_sub(1),
                        bottom: from.max(to).saturating_add(1),
                        ..span
                    });
                }
            }
        } else {
            // Zero-width/height marquees still paint their two edges.
            for Band { rect, .. } in [old, new].into_iter().flatten() {
                self.include(Rect {
                    left: rect.left.saturating_sub(1),
                    top: rect.top.saturating_sub(1),
                    right: rect.right.saturating_add(1),
                    bottom: rect.bottom.saturating_add(1),
                });
            }
        }
    }

    /// After foreground damage, compare only visible, uncovered panes. Keep
    /// individual clips even when there are too many for a sparse upload.
    pub fn glass(&mut self, pane: Rect, change: impl FnOnce(Rect) -> Option<GlassChange>) {
        let Some(pane) = pane.intersection(self.bounds) else {
            return;
        };
        if self
            .areas
            .iter()
            .any(|r| r.intersection(pane) == Some(pane))
        {
            return;
        }
        match change(pane) {
            Some(GlassChange::Source) => {
                self.photo_only = false;
                self.areas.push(pane);
            }
            Some(GlassChange::Photo(r)) => self.areas.extend(pane.intersection(r)),
            None => {}
        }
    }

    /// All clips must be painted. A previous unsubmitted raster forces a
    /// single upload of the accumulated envelope, even for a new photo.
    pub fn finish(self, pending: Option<Rect>) -> (Vec<Rect>, Option<Sparse>) {
        let sparse = if self.photo_only && pending.is_none() {
            Sparse::separated(&self.areas)
        } else {
            None
        };
        (self.areas, sparse)
    }
}

#[derive(Clone, Copy)]
pub struct Sparse {
    areas: [Rect; MAX_UPLOAD_PATCHES],
    len: usize,
}

impl Sparse {
    fn separated(areas: &[Rect]) -> Option<Self> {
        if !(2..=MAX_UPLOAD_PATCHES).contains(&areas.len()) {
            return None;
        }
        for (i, a) in areas.iter().enumerate() {
            if areas[..i].iter().any(|b| {
                a.left.max(b.left).saturating_sub(a.right.min(b.right)) < MIN_GAP_PX
                    && a.top.max(b.top).saturating_sub(a.bottom.min(b.bottom)) < MIN_GAP_PX
            }) {
                return None;
            }
        }
        let span = pixels(areas.iter().copied().reduce(Rect::enclosing)?);
        // A split must save at least half the transferred pixels.
        if span < MIN_SPAN_PIXELS || areas.iter().copied().map(pixels).sum::<u64>() > span / 2 {
            return None;
        }
        let mut patches = Self {
            areas: [Rect::default(); MAX_UPLOAD_PATCHES],
            len: areas.len(),
        };
        patches.areas[..areas.len()].copy_from_slice(areas);
        Some(patches)
    }
}

/// Empty means a complete upload, including an explicit request without
/// raster changes. The overall damage envelope remains authoritative.
pub fn upload<'a>(bounds: Rect, dirty: &'a Option<Rect>, sparse: Option<&'a Sparse>) -> &'a [Rect] {
    match (dirty, sparse) {
        (Some(r), _) if *r == bounds => &[],
        (Some(_), Some(p)) => &p.areas[..p.len],
        _ => dirty.as_slice(),
    }
}

#[cfg(test)]
mod tests;

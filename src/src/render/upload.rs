//! Associate the platform-independent upload plan with a concrete raster.
use super::LayerFrame;
use std::sync::atomic::{AtomicU64, Ordering};

// Windows can recycle a DC handle after nested display changes. Receipts
// must identify the actual raster even across replacement canvases.
pub(super) fn next_raster() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl LayerFrame {
    pub(crate) fn patches(&self) -> &[super::Rect] {
        ui_core::damage::upload(self.bounds, &self.dirty, self.sparse.as_ref())
    }
}

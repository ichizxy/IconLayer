//! Target-local D2D uploads. Retaining the immutable Rc prevents pointer reuse
//! and Rc::get_mut edits; replacement rasters always receive a different key.
use super::color;
use crate::application::{AppResult, ports::IconImage};
use std::{collections::BTreeMap, rc::Rc};
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    Dxgi::Common::*,
};

const BUDGET: usize = 2 * 1024 * 1024;
const LIMIT: usize = 128;
type Key = (usize, bool);
struct Entry {
    source: Rc<IconImage>,
    bitmap: ID2D1Bitmap,
    bytes: usize,
    used: u64,
}
pub(super) struct BitmapCache {
    entries: BTreeMap<Key, Entry>,
    bytes: usize,
    budget: usize,
    clock: u64,
    pub uploads: u64,
    pub hits: u64,
}
impl Default for BitmapCache {
    fn default() -> Self {
        Self::new(BUDGET)
    }
}
impl BitmapCache {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            bytes: 0,
            budget,
            clock: 0,
            uploads: 0,
            hits: 0,
        }
    }
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes;
        }
    }
    /// A frame starts before any drawing borrows an image. Release rasters that
    /// no longer have an owner outside this cache (including normal/gray pairs).
    pub fn retire_unowned(&mut self) {
        let mut counts = BTreeMap::<usize, usize>::new();
        for (pointer, _) in self.entries.keys() {
            *counts.entry(*pointer).or_default() += 1;
        }
        let retired: Vec<_> = self
            .entries
            .iter()
            .filter(|(key, e)| Rc::strong_count(&e.source) == counts[&key.0])
            .map(|(key, _)| *key)
            .collect();
        for key in retired {
            self.remove(&key);
        }
    }
    pub fn get(
        &mut self,
        target: &ID2D1DCRenderTarget,
        source: &Rc<IconImage>,
        gray: bool,
    ) -> AppResult<ID2D1Bitmap> {
        if self.clock == u64::MAX {
            self.entries.clear();
            self.bytes = 0;
            self.clock = 0;
        }
        self.clock += 1;
        let key = (Rc::as_ptr(source) as usize, gray);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.used = self.clock;
            self.hits = self.hits.saturating_add(1);
            return Ok(entry.bitmap.clone());
        }
        let muted;
        let pixels = if gray {
            muted = source
                .pixels
                .iter()
                .map(|p| {
                    let g =
                        (((p >> 16) & 255) * 77 + ((p >> 8) & 255) * 150 + (p & 255) * 29) / 256;
                    color(g, g, g, 255) & 0x00ffffff | (p & 0xff000000)
                })
                .collect::<Vec<_>>();
            &muted
        } else {
            &source.pixels
        };
        // The caller validates square dimensions before reaching this adapter.
        let bitmap = unsafe {
            target.CreateBitmap(
                D2D_SIZE_U {
                    width: source.size,
                    height: source.size,
                },
                Some(pixels.as_ptr().cast()),
                source.size * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                },
            )?
        };
        self.uploads = self.uploads.saturating_add(1);
        // Conservatively charge both retained source capacity and native pixels.
        // A gray pair may double-charge a shared source but cannot exceed budget.
        let bytes = source
            .pixels
            .capacity()
            .saturating_add(source.pixels.len())
            .saturating_mul(4);
        if bytes <= self.budget {
            while self.bytes.saturating_add(bytes) > self.budget || self.entries.len() >= LIMIT {
                let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, e)| e.used)
                    .map(|(k, _)| *k)
                else {
                    break;
                };
                self.remove(&oldest);
            }
            self.entries.insert(
                key,
                Entry {
                    source: source.clone(),
                    bitmap: bitmap.clone(),
                    bytes,
                    used: self.clock,
                },
            );
            self.bytes += bytes;
        }
        Ok(bitmap)
    }
    pub fn usage(&self) -> (usize, usize) {
        (self.entries.len(), self.bytes)
    }
    pub fn metrics(&self) -> super::BitmapMetrics {
        let (entries, charged_bytes) = self.usage();
        super::BitmapMetrics {
            uploads: self.uploads,
            hits: self.hits,
            entries,
            charged_bytes,
        }
    }
}

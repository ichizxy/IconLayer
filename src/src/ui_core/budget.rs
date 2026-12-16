//! One visual budget per surface. Fixed reservations let the UI and producers
//! decide independently without locking, and a full background cache cannot
//! evict interactive content. Count pixel payloads (one reduced wallpaper
//! plane), not capture buffers, frames in flight, metadata or process RSS.
use crate::Rect;
use std::time::Duration;

#[cfg(test)]
mod tests;

const MIB: usize = 1 << 20;
const PIXEL: usize = size_of::<u32>();

/// A bin spans at most 2 * SCALE - 1 pixels on either axis. The capture
/// accumulator must hold the full sum of each channel in a 16-bit lane.
pub const SCALE: usize = 8;
const _: () = assert!((2 * SCALE - 1).pow(2) * 255 <= u16::MAX as usize);
const MAX_AXIS: usize = 32768;
const MAX_AREA: usize = 1 << 27;
const MIN_HZ: u32 = 24;
const MAX_HZ: u32 = 480;

#[derive(Clone, Copy, Debug)]
pub struct Cache {
    pub bytes: usize,
    pub entries: usize,
}

pub struct Insertion {
    pub clear: bool,
    pub bytes: usize,
}

impl Cache {
    pub fn replacing(self, used: usize, old: usize, incoming: usize) -> Option<usize> {
        used.checked_sub(old)?
            .checked_add(incoming)
            .filter(|&n| n <= self.bytes)
    }

    /// Text banks flush together. An individually oversized mask is drawn
    /// once without discarding the warm bank.
    pub fn insert_mask(self, used: usize, entries: usize, pixels: usize) -> Option<Insertion> {
        let cost = pixels.checked_mul(PIXEL)?;
        if cost > self.bytes || self.entries == 0 {
            return None;
        }
        if entries < self.entries
            && let Some(bytes) = self.replacing(used, 0, cost)
        {
            return Some(Insertion {
                clear: false,
                bytes,
            });
        }
        Some(Insertion {
            clear: true,
            bytes: cost,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub images: Cache,
    pub image_jobs: usize,
    pub labels: Cache,
    pub glyphs: Cache,
    pub foreground_bytes: usize,
    pub wallpaper_bytes: usize,
    pub animation_max_hz: u32,
    /// Slower profiles can reduce background work independently of motion.
    pub capture_min_interval: Duration,
}

#[derive(Clone, Copy, Debug)]
pub struct Budget(Limits);

pub const DESKTOP: Budget = Budget::reserve(
    124 * MIB,
    Limits {
        images: Cache {
            bytes: 64 * MIB,
            entries: 8192,
        },
        image_jobs: 256,
        labels: Cache {
            bytes: 32 * MIB,
            entries: 8192,
        },
        glyphs: Cache {
            bytes: 12 * MIB,
            entries: 4096,
        },
        foreground_bytes: 8 * MIB,
        wallpaper_bytes: 8 * MIB,
        animation_max_hz: MAX_HZ,
        capture_min_interval: ACTIVE,
    },
)
.expect("invalid desktop visual budget");

impl Budget {
    /// Validate the complete split before any consumer starts. Subtraction
    /// also rejects a proposed sum that would wrap around usize.
    pub const fn reserve(mut bytes: usize, limits: Limits) -> Option<Self> {
        if limits.image_jobs == 0
            || limits.image_jobs > limits.images.entries
            || limits.animation_max_hz < MIN_HZ
            || limits.animation_max_hz > MAX_HZ
            || limits.capture_min_interval.as_nanos() < ACTIVE.as_nanos()
            || limits.capture_min_interval.as_nanos() > IDLE.as_nanos()
        {
            return None;
        }
        let amounts = [
            limits.images.bytes,
            limits.labels.bytes,
            limits.glyphs.bytes,
            limits.foreground_bytes,
            limits.wallpaper_bytes,
        ];
        let mut i = 0;
        while i < amounts.len() {
            if amounts[i] > bytes {
                return None;
            }
            bytes -= amounts[i];
            i += 1;
        }
        Some(Self(limits))
    }

    pub const fn limits(&self) -> &Limits {
        &self.0
    }

    pub fn retain_foreground(&self, used_pixels: usize, bounds: Rect) -> Option<usize> {
        let (w, h) = dimensions(bounds)?;
        let pixels = used_pixels.checked_add(w.checked_mul(h)?)?;
        (pixels <= self.0.foreground_bytes / PIXEL).then_some(pixels)
    }

    /// Capture and delivery agree on the *exact* reduced grid, including
    /// fractional terminal bins. Generic textures need not have this ratio.
    pub fn capture_grid(&self, bounds: Rect) -> Option<(usize, usize)> {
        let (w, h) = physical_size(bounds)?;
        let grid = (w / SCALE, h / SCALE);
        self.accepts_plane(w, h, grid.0, grid.1).then_some(grid)
    }

    pub(crate) fn accepts_plane(&self, w: usize, h: usize, width: usize, height: usize) -> bool {
        (1..=w.min(MAX_AXIS / SCALE)).contains(&width)
            && (1..=h.min(MAX_AXIS / SCALE)).contains(&height)
            && width * height <= (MAX_AREA / SCALE / SCALE).min(self.0.wallpaper_bytes / PIXEL)
    }

    /// Only the host interprets missing/virtual display readings. Cadence
    /// itself continues to follow the supplied rate without rounding it.
    pub fn animation_hz(&self, detected: u32) -> u32 {
        let hz = if detected == 0 { 60 } else { detected };
        hz.clamp(MIN_HZ, self.0.animation_max_hz)
    }

    /// A 15 fps player normally repeats at a 30 Hz sample rate. After a
    /// pause, back off faster for a still image than for a moving source.
    pub fn capture_interval(&self, quiet: Duration, seen_motion: bool) -> Duration {
        let interval = match (quiet.as_millis(), seen_motion) {
            (..100, _) => ACTIVE,
            (..300, false) => Duration::from_millis(200),
            (_, false) => IDLE,
            (..300, true) => ACTIVE * 2,
            (..1400, true) => Duration::from_millis(100),
            (..2500, true) => IDLE / 2,
            _ => IDLE,
        };
        interval.max(self.0.capture_min_interval)
    }
}

fn dimensions(bounds: Rect) -> Option<(usize, usize)> {
    let w = usize::try_from(bounds.right.checked_sub(bounds.left)?).ok()?;
    let h = usize::try_from(bounds.bottom.checked_sub(bounds.top)?).ok()?;
    (w != 0 && h != 0).then_some((w, h))
}

pub(crate) fn physical_size(bounds: Rect) -> Option<(usize, usize)> {
    let (w, h) = dimensions(bounds)?;
    (w <= MAX_AXIS && h <= MAX_AXIS && w * h <= MAX_AREA).then_some((w, h))
}

pub(crate) const RATE_RECHECK: Duration = Duration::from_secs(1);
pub const ACTIVE: Duration = Duration::from_millis(33);
pub const IDLE: Duration = Duration::from_millis(500);

/// Reserve at least a third of a slow capture cycle for the player. Missed
/// deadlines are skipped, never replayed in a burst.
pub fn capture_rest(work: Duration, until_due: Duration) -> Duration {
    until_due.max(work / 2)
}

/// Yield a replaceable texture to an already armed motion sample. The
/// mailbox decides atomically whether the value can wait: a withdrawal
/// always passes. No motion means no extra lock and no additional wake.
pub fn admit_wallpaper(animation_armed: bool, defer_frame: impl FnOnce() -> bool) -> bool {
    !animation_armed || !defer_frame()
}

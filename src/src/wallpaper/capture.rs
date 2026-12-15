//! Worker-thread only. PrintWindow is synchronous and cannot be cancelled
//! mid-call. Never queue requests or wait for this worker from the UI.
use super::source::Source;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            E_ACCESSDENIED, E_FAIL, E_INVALIDARG, ERROR_SUCCESS, GetLastError, SetLastError,
        },
        UI::WindowsAndMessaging::*,
    },
    core::Result,
};

mod area;
mod dib;

pub(super) struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

// Affinity is a top-level property, and its getter needs a layered window.
// The host is metadata only; the only content targets are its player leaves.
fn validate(source: &Source) -> Result<()> {
    if !source.is_current() {
        return Err(E_FAIL.into());
    }
    unsafe {
        SetLastError(ERROR_SUCCESS);
        let style = GetWindowLongW(source.hwnd(), GWL_EXSTYLE) as u32;
        if style == 0 && GetLastError() != ERROR_SUCCESS {
            return Err(E_FAIL.into());
        }
        if style & WS_EX_LAYERED.0 != 0 {
            let mut affinity = u32::MAX;
            GetWindowDisplayAffinity(source.hwnd(), &mut affinity)?;
            if affinity != WDA_NONE.0 {
                return Err(E_ACCESSDENIED.into());
            }
        }
        if source
            .tiles()
            .any(|(h, _)| GetWindowLongW(h, GWL_STYLE) as u32 & WS_CHILD.0 == 0)
        {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}

struct Tile {
    buffer: dib::Buffer,
    area: area::Tile,
    due: Instant,
    cadence: Cadence,
}

const ACTIVE: Duration = Duration::from_millis(33);
const IDLE: Duration = Duration::from_millis(500);

#[derive(Default)]
struct Cadence {
    last_change: Option<Instant>,
    seen_motion: bool,
}

impl Cadence {
    fn interval(&mut self, start: Instant, changed: bool) -> Duration {
        if changed {
            // The first image establishes a baseline, not motion.
            self.seen_motion = self.last_change.replace(start).is_some();
            return ACTIVE;
        }
        let quiet_ms = start
            .duration_since(*self.last_change.get_or_insert(start))
            .as_millis();
        if quiet_ms < 100 {
            // A 15 fps player normally repeats at a 30 Hz sample rate.
            return ACTIVE;
        }
        if !self.seen_motion {
            return if quiet_ms < 300 {
                Duration::from_millis(200)
            } else {
                IDLE
            };
        }
        // Keep a short pause responsive, but leave a stopped player at 2 Hz.
        match quiet_ms {
            ..300 => ACTIVE * 2,
            300..1400 => Duration::from_millis(100),
            1400..2500 => IDLE / 2,
            _ => IDLE,
        }
    }
}

impl Tile {
    fn schedule(&mut self, start: Instant, changed: bool) {
        self.due = start + self.cadence.interval(start, changed);
    }
}

fn read_if_current(
    cancelled: impl Fn() -> bool,
    authorize: impl FnOnce() -> Result<()>,
    read: impl FnOnce() -> Result<bool>,
) -> Result<Option<bool>> {
    if cancelled() {
        return Ok(None);
    }
    authorize()?;
    // The window/process walk may outlive the request. Recheck at the
    // boundary of the non-interruptible PrintWindow call.
    if cancelled() {
        return Ok(None);
    }
    read().map(Some)
}

pub(super) fn stream(
    source: &Source,
    cancelled: impl Fn() -> bool,
    mut offer: impl FnMut(Frame),
) -> Result<()> {
    let bounds = source.bounds();
    let mut desktop = area::Desktop::new(bounds)?;
    let mut tiles = Vec::new();
    let now = Instant::now();
    for (leaf, rect) in source.tiles() {
        if cancelled() {
            return Ok(());
        }
        tiles.push(Tile {
            buffer: dib::Buffer::new(leaf, rect)?,
            area: area::Tile::new(bounds, rect),
            due: now,
            cadence: Cadence::default(),
        });
    }
    let mut previous = Vec::new();
    while !cancelled() {
        let start = Instant::now();
        let mut dirty = false;
        for tile in tiles.iter_mut().filter(|t| t.due <= start) {
            let Some(changed) = read_if_current(
                &cancelled,
                || validate(source),
                || {
                    tile.buffer
                        .read(|pixels| tile.area.update(pixels, &mut desktop))
                },
            )?
            else {
                return Ok(());
            };
            if cancelled() {
                return Ok(());
            }
            validate(source)?;
            tile.schedule(start, changed);
            dirty |= changed;
        }
        if dirty {
            let frame = desktop.frame()?;
            if previous != frame.pixels && !cancelled() {
                previous.clone_from(&frame.pixels);
                offer(frame);
            }
        }

        // Budget at least a third of every slow cycle for the player. Missed
        // deadlines are skipped, never replayed in a burst.
        let due = tiles.iter().map(|t| t.due).min().ok_or(E_INVALIDARG)?;
        let wake = due.max(Instant::now() + start.elapsed() / 2);
        while !cancelled() && Instant::now() < wake {
            thread::park_timeout(
                wake.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

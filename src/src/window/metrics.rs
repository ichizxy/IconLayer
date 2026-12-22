//! Per-STA observations of completed scans and submitted pressure frames.
//! The UI records them; only the measuring thread consumes its own samples.
use crate::AppResult;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Gdi::{GetCurrentObject, HDC, OBJ_BITMAP};

#[derive(Clone, Copy)]
pub(crate) struct Frame {
    pub id: u64,
    pub bitmap: usize,
    pub generation: u64,
    pub draw: Instant,
    pub submit: Instant,
    pub at: Instant,
}

thread_local! {
    static LAST: Cell<Option<Frame>> = const { Cell::new(None) };
    static SCANS: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
}

pub(super) fn scanned(event: bool, elapsed: Duration) {
    let mut totals = SCANS.get();
    totals[usize::from(event)] += 1;
    totals[2] += us(elapsed);
    SCANS.set(totals);
}

// Only a successful UpdateLayeredWindow on the isolated pressure HWND
// reports a frame. Neither WM_PRINTCLIENT nor InvalidateRect can signal it.
pub(super) fn submitted(draw: Instant, submit: Instant, generation: u64, dc: HDC) {
    let at = Instant::now();
    let bitmap = unsafe { GetCurrentObject(dc, OBJ_BITMAP) }.0 as usize;
    let id = LAST.get().map_or(1, |f| f.id + 1);
    LAST.set(Some(Frame {
        id,
        bitmap,
        generation,
        draw,
        submit,
        at,
    }));
}

pub(crate) fn frame() -> AppResult<Frame> {
    LAST.get().ok_or_else(|| "图层尚未提交".into())
}

pub(crate) fn us(d: Duration) -> u64 {
    d.as_nanos().div_ceil(1000) as u64
}

pub(crate) fn reset_scans() {
    SCANS.set([0; 3]);
}

pub(crate) fn scans() -> [u64; 3] {
    SCANS.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_counts_and_submitted_bitmap_belong_to_this_thread() -> AppResult<()> {
        crate::session::isolate();
        scanned(false, Duration::from_nanos(1));
        scanned(true, Duration::from_nanos(1001));
        assert_eq!(scans(), [1, 1, 3]);
        let dib = crate::pixels::Dib::new(4, 4)?;
        assert!(frame().is_err());
        let draw = Instant::now();
        let submit = Instant::now();
        submitted(draw, submit, 42, dib.dc);
        let first = frame()?;
        assert_eq!((first.id, first.generation), (1, 42));
        assert_eq!(first.bitmap, dib.bitmap.0 as usize);
        assert_eq!((first.draw, first.submit), (draw, submit));
        assert!(first.at >= submit);
        submitted(draw, submit, 43, dib.dc);
        assert_eq!(frame()?.id, 2);
        std::thread::spawn(|| {
            assert!(frame().is_err());
            assert_eq!(scans(), [0; 3]);
        })
        .join()
        .unwrap();
        assert_eq!(scans(), [1, 1, 3]);
        reset_scans();
        assert_eq!(scans(), [0; 3]);
        Ok(())
    }
}

//! Geometry follows the control's logical state, never the other way around.
//! Sample all springs in a window at one Instant, including the final paint.
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
pub(crate) use ui_core::Spring;
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

pub(crate) mod clock;
pub(crate) mod grid;
pub(crate) use clock::FrameClock;

/// Input outranks WM_PAINT. Coalesce captured moves normally, but if another
/// move is always waiting, leave time to draw and upload within a 144 Hz frame.
/// Clear the first outstanding move on WM_PAINT (not printing) or capture end.
pub(crate) fn drag_paint_due(first: &Cell<Option<Instant>>) -> bool {
    if let Some(since) = first.get() {
        since.elapsed() >= Duration::from_millis(3)
    } else {
        first.set(Some(Instant::now()));
        false
    }
}

/// Read at creation and on WM_SETTINGCHANGE, not on every frame.
pub(crate) fn motion_enabled() -> bool {
    let mut enabled = 0i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && enabled != 0
    }
}

#[cfg(test)]
mod tests;

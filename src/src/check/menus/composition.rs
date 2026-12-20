//! One submission boundary per successful private worker, after its windows
//! and apartment have been torn down. Never warm up a probe or block the
//! launcher: the existing child watchdog covers this synchronous call.
use std::time::Instant;
use windows::Win32::Graphics::{Dwm::DwmFlush, Gdi::GdiFlush};

pub(super) fn retire() {
    println!(r#"{{"unit":"composition_begin"}}"#);
    let start = Instant::now();
    let gdi = unsafe { GdiFlush() }.as_bool();
    let submitted = Instant::now();
    // Composition is optional for many tests. Report an unavailable
    // compositor, but do not make it a new prerequisite for those tests.
    let dwm = unsafe { DwmFlush() };
    let dwm_us = submitted.elapsed().as_micros();
    let hr = dwm.err().map_or(0, |e| e.code().0);
    println!(
        r#"{{"unit":"composition_end","gdi_ok":{gdi},"gdi_us":{},"dwm_hr":{hr},"dwm_us":{dwm_us}}}"#,
        (submitted - start).as_micros()
    );
}

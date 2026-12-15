use super::*;
use crate::animation::clock::Cadence;
use std::time::Instant;
use windows::Win32::{
    Graphics::Gdi::{InvalidateRect, ValidateRect},
    UI::WindowsAndMessaging::{GetMessageW, MSG, SW_SHOWNORMAL, ShowWindow},
};

#[test]
fn dispatch_jitter_does_not_accumulate() {
    let start = Instant::now();
    for hz in [24, 59, 60, 90, 120, 144, 165, 240, 360, 480] {
        let mut c = Cadence::next(None, start, || hz);
        let period = Duration::from_secs_f64(1. / f64::from(hz));
        let mut probes = 0;
        for frame in 1..=hz * 4 {
            assert_eq!(c.due, start + period * frame);
            let now = c.due + Duration::from_micros(u64::from(frame * 137 % 900));
            c = Cadence::next(Some(c), now, || {
                probes += 1;
                hz
            });
        }
        assert!((3..=4).contains(&probes), "{hz} Hz: {probes} probes");
    }
}

#[test]
fn stalls_and_mode_changes_restart_without_catch_up() {
    let start = Instant::now();
    let c = Cadence::next(None, start, || 144);
    for late in [c.period * 3 / 4, c.period * 10, Duration::from_secs(60)] {
        let now = c.due + late;
        let next = Cadence::next(Some(c), now, || 144);
        assert_eq!(next.due, now + c.period);
    }
    let now = start + Duration::from_secs(1);
    let next = Cadence::next(Some(c), now, || 240);
    assert_eq!(next.due, now + Duration::from_secs_f64(1. / 240.));
}

fn wake(hwnd: HWND) {
    let mut msg = MSG::default();
    assert!(unsafe { GetMessageW(&mut msg, Some(hwnd), SHELF_WAKE, SHELF_WAKE).0 > 0 });
    assert_eq!(msg.wParam.0, FRAME_TIMER);
}

#[test]
fn pending_takeover_paint_gets_only_one_turn() -> crate::AppResult<()> {
    crate::check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("host-retarget")?;
        let app = sample_window(&dir)?;
        let pulse = &app.shelf_pulse;
        unsafe {
            let _ = ShowWindow(app.hwnd, SW_SHOWNORMAL);
            assert!(InvalidateRect(Some(app.hwnd), None, false).as_bool());
        }
        assert!(pulse.arm(Duration::ZERO));
        if !pulse.timer.fallback().get() {
            wake(app.hwnd);
            assert!(!pulse.take(), "old wake overtook first paint");
            wake(app.hwnd);
            assert!(pulse.take(), "pending paint starved the clock");
        }
        pulse.stop();
        app.check_error()
    })
}

/// Set ICON_LAYER_SHELF_FRAMES=1 to sample the real alarm and HWND queue
/// at several requested rates. No paint, DWM presentation or mode switch.
#[test]
fn alarm_intervals() -> crate::AppResult<()> {
    if std::env::var("ICON_LAYER_SHELF_FRAMES").as_deref() != Ok("1") {
        return Ok(());
    }
    crate::fixture::project_target()?;
    crate::check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("host-cadence")?;
        let app = sample_window(&dir)?;
        let pulse = &app.shelf_pulse;
        assert!(unsafe { ValidateRect(Some(app.hwnd), None) }.as_bool());
        let probe = Instant::now();
        let detected = crate::screens::animation_hz(app.hwnd);
        println!(
            "preview_hz={detected} query_us={}",
            probe.elapsed().as_micros()
        );
        for hz in [60, 120, 144, 240, 360] {
            let mut intervals = [0u128; 48];
            let start = Instant::now();
            // Seed just the mode cache. Exercise the production rearming,
            // threadpool wait, message delivery and single-slot consumption.
            pulse.timer.cadence().set(Some(Cadence {
                due: start,
                ..Cadence::next(None, start, || hz)
            }));
            let mut last = start;
            for interval in &mut intervals {
                assert!(pulse.arm(Duration::ZERO));
                if pulse.timer.fallback().get() {
                    pulse.stop();
                    return Err("high-resolution timer unavailable".into());
                }
                wake(app.hwnd);
                assert!(pulse.take());
                let now = Instant::now();
                *interval = (now - last).as_micros();
                last = now;
            }
            pulse.stop();
            assert!(!pulse.timer.on_cadence());
            intervals.sort_unstable();
            println!(
                "requested_hz={hz} n={} mean_hz={:.2} min_us={} p50_us={} p95_us={} max_us={}",
                intervals.len(),
                intervals.len() as f64 / (last - start).as_secs_f64(),
                intervals[0],
                intervals[24],
                intervals[45],
                intervals[47],
            );
        }
        app.check_error()
    })
}

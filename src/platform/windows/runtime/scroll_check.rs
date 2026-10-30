//! Measures the real message loop and layered-window submissions, not display
//! scanout or perceived smoothness. Only sends input to this program's own box.
use super::*;
use crate::domain::preferences::FrameRate;
use std::time::{Duration, Instant};

pub(super) fn run(cell: &RefCell<State>) -> AppResult<()> {
    let (layout, rate, position) = {
        let state = cell.borrow();
        (
            state.app.layout.clone(),
            state.config.preferences.animation_fps,
            state.app.scroll_position(),
        )
    };
    {
        let mut state = cell.borrow_mut();
        state.app.layout.rect.width = 580;
        state.app.layout.rect.height = 650;
        if let Some(monitor) = desktop::monitors().last() {
            state.app.layout.rect.x = monitor.work.x + 260;
            state.app.layout.rect.y = monitor.work.y + 440;
        }
        state.app.layout.collapsed = false;
        state.app.layout.pass_blank = true;
        state.update_display(false);
        state.set_shown(true);
    }
    let result = (|| -> AppResult<()> {
        let baseline = measure(cell, None)?;
        let mut rates = Vec::new();
        for rate in FrameRate::ALL {
            rates.push(measure(cell, Some(rate))?);
        }
        let lifecycle = check_lifecycle(cell)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "scroll_frame_check": "passed", "box_pixels": [580,650],
                "monitor": cell.borrow().app.layout.monitor,
                "legacy_set_timer_16ms": baseline, "animation_rates": rates,
            "clock_lifecycle": lifecycle,
                "measurement": "UI frame dispatch and layered upload; not display scanout",
                "system_icons_changed": false, "global_input_injected": false
            }))?
        );
        Ok(())
    })();
    let mut state = cell.borrow_mut();
    state.stop_scroll();
    state.app.layout = layout;
    state.set_animation_fps(rate);
    state.app.set_scroll_position(position);
    state.update_display(false);
    state.redraw();
    result
}

fn check_lifecycle(cell: &RefCell<State>) -> AppResult<serde_json::Value> {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    fn handles() -> AppResult<u32> {
        let mut count = 0;
        if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(count)
    }
    let window = cell.borrow().front;
    let before = handles()?;
    for _ in 0..24 {
        cell.borrow_mut().app.set_scroll_position(0.0);
        unsafe {
            SendMessageW(window, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
        }
        cell.borrow_mut().stop_scroll();
    }
    let after = handles()?;
    if before != after {
        return Err(format!("动画时钟句柄未释放：{before}→{after}").into());
    }
    // Flush cancelled generations, then deliberately delay this test's own UI
    // for 60ms. Only one outstanding frame is allowed even at 120fps.
    let mut message: MSG = unsafe { zeroed() };
    unsafe { while PeekMessageW(&mut message, window, FRAME_READY, FRAME_READY, PM_REMOVE) != 0 {} }
    unsafe {
        SendMessageW(window, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
    }
    let old_epoch = cell.borrow().scroll_epoch;
    std::thread::sleep(Duration::from_millis(60));
    let mut queued = 0;
    unsafe {
        while PeekMessageW(&mut message, window, FRAME_READY, FRAME_READY, PM_REMOVE) != 0 {
            queued += 1;
        }
    }
    if queued != 1 {
        return Err(format!("动画消息未正确合并：{queued}").into());
    }
    cell.borrow_mut().stop_scroll();
    unsafe {
        SendMessageW(window, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
    }
    let new_epoch = cell.borrow().scroll_epoch;
    let position = cell.borrow().app.scroll_position();
    unsafe {
        SendMessageW(window, FRAME_READY, old_epoch, 0);
    }
    if new_epoch == old_epoch || cell.borrow().app.scroll_position() != position {
        return Err("过期帧影响了新动画".into());
    }
    cell.borrow_mut().set_shown(false);
    unsafe {
        SendMessageW(window, FRAME_READY, new_epoch, 0);
    }
    if cell.borrow().scroll_clock.is_some() || cell.borrow().scroll_motion.active() {
        return Err("隐藏盒子未停止动画".into());
    }
    cell.borrow_mut().set_shown(true);
    // Drain any already queued cancelled frames; no later frame may be posted.
    unsafe { while PeekMessageW(&mut message, window, FRAME_READY, FRAME_READY, PM_REMOVE) != 0 {} }
    std::thread::sleep(Duration::from_millis(50));
    if unsafe { PeekMessageW(&mut message, window, FRAME_READY, FRAME_READY, PM_REMOVE) } != 0 {
        return Err("静止后仍然投递动画帧".into());
    }
    Ok(
        serde_json::json!({"cancel_cycles": 24, "handles_before": before, "handles_after": after,
        "single_pending_frame": true, "stale_frame_ignored": true, "hide_stops_clock": true, "no_idle_frames": true}),
    )
}

fn measure(cell: &RefCell<State>, rate: Option<FrameRate>) -> AppResult<serde_json::Value> {
    const LEGACY: usize = 99;
    let window = cell.borrow().front;
    {
        let mut state = cell.borrow_mut();
        state.stop_scroll();
        state.app.set_scroll_position(0.0);
        if let Some(rate) = rate {
            state.set_animation_fps(rate);
        }
    }
    // The watchdog also bounds a failed scheduler without spinning the UI.
    unsafe {
        if rate.is_none() && SetTimer(window, LEGACY, 16, None) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    let started = Instant::now();
    let mut previous = started;
    let mut wheel_due = started;
    let mut intervals = Vec::new();
    let mut render_times = Vec::new();
    let mut high_resolution = false;
    let result = (|| -> AppResult<serde_json::Value> {
        loop {
            let now = Instant::now();
            if now >= wheel_due && started.elapsed() < Duration::from_millis(1000) {
                if rate.is_some() {
                    unsafe {
                        SendMessageW(window, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
                    }
                    high_resolution = cell
                        .borrow()
                        .scroll_clock
                        .as_ref()
                        .is_some_and(|c| c.high_resolution);
                } else {
                    let mut state = cell.borrow_mut();
                    let current = state.app.scroll_position();
                    let maximum = state.view.maximum_scroll(&state.app);
                    state.scroll_motion.wheel(current, maximum, -120);
                }
                wheel_due = now + Duration::from_millis(80);
            }
            if !cell.borrow().scroll_motion.active()
                && started.elapsed() > Duration::from_millis(1000)
            {
                break;
            }
            if started.elapsed() > Duration::from_secs(4) {
                return Err("动画未按时结束".into());
            }
            unsafe {
                MsgWaitForMultipleObjectsEx(0, null(), 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut message: MSG = zeroed();
                // Bounded batches also let the test feed repeated wheel input.
                for _ in 0..64 {
                    if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                        break;
                    }
                    if message.message == WM_QUIT {
                        return Err("帧间隔检查被退出请求中断".into());
                    }
                    let before = cell.borrow().app.scroll_position();
                    let frame_start = Instant::now();
                    if message.hwnd == window
                        && message.message == WM_TIMER
                        && message.wParam == LEGACY
                    {
                        cell.borrow_mut()
                            .advance_scroll(frame_start.duration_since(previous));
                    } else {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    if cell.borrow().app.scroll_position() != before {
                        intervals.push(frame_start.duration_since(previous).as_secs_f64() * 1000.0);
                        render_times.push(frame_start.elapsed().as_secs_f64() * 1000.0);
                        previous = frame_start;
                    }
                }
            }
        }
        if intervals.len() < 3
            || cell.borrow().scroll_clock.is_some()
            || cell.borrow().scroll_tick.is_some()
        {
            return Err("动画未产生足够帧或未释放时钟".into());
        }
        let mean = intervals.iter().sum::<f64>() / intervals.len() as f64;
        let mut sorted = intervals.clone();
        sorted.sort_by(f64::total_cmp);
        render_times.sort_by(f64::total_cmp);
        Ok(serde_json::json!({
            "requested_fps": rate.map(FrameRate::fps), "high_resolution": high_resolution,
            "frames": intervals.len(), "mean_interval_ms": mean, "mean_submission_fps": 1000.0 / mean,
            "p95_interval_ms": sorted[(sorted.len() * 95 / 100).min(sorted.len()-1)],
            "max_interval_ms": sorted.last(), "p95_render_ms": render_times[(render_times.len()*95/100).min(render_times.len()-1)],
            "clock_released_at_rest": true
        }))
    })();
    unsafe {
        KillTimer(window, LEGACY);
    }
    cell.borrow_mut().stop_scroll();
    result
}

use super::*;
use std::{cell::Cell, os::windows::io::AsRawHandle};
use windows::{
    Win32::{
        Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM},
        Graphics::Gdi::*,
        System::{
            LibraryLoader::GetModuleHandleW,
            StationsAndDesktops::{GetThreadDesktop, HDESK, SetThreadDesktop},
            Threading::{
                GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetCurrentThreadId,
                GetGuiResources, INFINITE,
            },
        },
        UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
    },
    core::w,
};

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

#[test]
fn revoked_during_authorization_never_starts_a_read() -> Result<()> {
    let revoked = std::cell::Cell::new(false);
    let result = read_if_current(
        || revoked.get(),
        || {
            revoked.set(true);
            Ok(())
        },
        || panic!("revoked leaf read"),
    )?;
    assert_eq!(result, None);
    let denied = read_if_current(
        || false,
        || Err(E_ACCESSDENIED.into()),
        || panic!("unauthorized leaf read"),
    );
    assert_eq!(denied.unwrap_err().code(), E_ACCESSDENIED);
    assert_eq!(
        read_if_current(|| false, || Ok(()), || Ok(true))?,
        Some(true)
    );
    Ok(())
}

#[test]
fn cadence_keeps_low_rate_video_active_while_static_tile_backs_off() {
    let start = Instant::now();
    let mut video = Cadence::default();
    let mut still = Cadence::default();
    let mut previous = None;
    for i in 0..100 {
        let at = start + ACTIVE * i;
        let frame = (at - start).as_millis() / 63;
        let changed = previous.replace(frame) != Some(frame);
        assert_eq!(video.interval(at, changed), ACTIVE);
    }
    let mut at = start;
    for ms in [33, 33, 33, 33, 200, 500, 500] {
        let wait = still.interval(at, at == start);
        assert_eq!(wait, Duration::from_millis(ms));
        at += wait;
    }
    assert_eq!(still.interval(at, true), ACTIVE);
}

#[test]
fn cadence_detects_short_resume_then_idles_after_long_pause() {
    let mut cadence = Cadence::default();
    let mut at = Instant::now();
    for _ in 0..4 {
        assert_eq!(cadence.interval(at, true), ACTIVE);
        at += ACTIVE * 2;
    }
    let pause = at - ACTIVE * 2;
    let resume = pause + Duration::from_millis(1050);
    while at < resume {
        let wait = cadence.interval(at, false);
        assert!((ACTIVE..=Duration::from_millis(100)).contains(&wait));
        at += wait;
    }
    assert_eq!(at - resume, Duration::from_millis(80));
    assert_eq!(cadence.interval(at, true), ACTIVE);
    let stop = at;
    at += ACTIVE;
    let mut stages = Vec::new();
    let mut previous = None;
    for _ in 0..32 {
        let wait = cadence.interval(at, false);
        if previous.replace(wait) != Some(wait) {
            stages.push(((at - stop).as_millis(), wait.as_millis()));
        }
        at += wait;
        if wait == IDLE {
            break;
        }
    }
    assert_eq!(
        stages,
        [(33, 33), (132, 66), (330, 100), (1430, 250), (2680, 500)]
    );
    assert_eq!(cadence.interval(at, false), IDLE);
    assert_eq!(cadence.interval(at + IDLE, true), ACTIVE);
}

#[test]
fn split_bins_follow_virtual_coordinates_and_preserve_every_pixel() {
    let bounds = rect(-13, -12, 5, 5);
    let mut desktop = area::Desktop::new(bounds).unwrap();
    let mut left = area::Tile::new(bounds, rect(-13, -12, -3, 5));
    let mut right = area::Tile::new(bounds, rect(-3, -12, 5, 5));
    let mut pixels = [0x00ff0000; 10 * 17];
    // Eight white columns and one black column in the first bin.
    for line in pixels.chunks_exact_mut(10) {
        line[..8].fill(0xffffffff);
        line[8] = 0;
    }
    assert!(left.update(&pixels, &mut desktop));
    assert!(desktop.frame().is_err());
    assert!(right.update(&[0x000000ff; 8 * 17], &mut desktop));
    let frame = desktop.frame().unwrap();
    assert_eq!((frame.width, frame.height), (2, 2));
    assert_eq!(
        frame.pixels,
        [0xffe3e3e3, 0xff1c00e3, 0xffe3e3e3, 0xff1c00e3]
    );
    assert!(!left.update(&pixels.map(|p| p ^ 0xff000000), &mut desktop));
    // Bottom right physical pixel contributes, even with fractional scaling.
    let mut changed = [0x000000ff; 8 * 17];
    *changed.last_mut().unwrap() = 0x0000ff00;
    assert!(right.update(&changed, &mut desktop));
    assert_eq!(desktop.frame().unwrap().pixels[3], 0xff1c04df);
}

#[test]
fn grid_rejects_invalid_sizes_and_handles_largest_single_bin() {
    for (w, h) in [(7, 8), (8, 0), (32769, 16), (32768, 32768)] {
        assert!(area::Desktop::new(rect(0, 0, w, h)).is_err());
    }
    let b = rect(0, 0, 15, 15);
    let mut desktop = area::Desktop::new(b).unwrap();
    area::Tile::new(b, b).update(&[u32::MAX; 225], &mut desktop);
    assert_eq!(desktop.frame().unwrap().pixels, [u32::MAX]);
}

// A test-owned child draws two bands on request. No shell, selector,
// interactive desktop, screen DC or global input is involved.
const SIDE: i32 = 17;
const SPLIT: i32 = (SIDE + 1) / 2;
const DRAW_BANDS: u32 = WM_APP + 1;

thread_local! {
    static FIRST_MESSAGE: Cell<Option<(HWND, u32, Instant)>> = const { Cell::new(None) };
    static FIRST_CHILD_MESSAGE: Cell<Option<(u32, Instant)>> = const { Cell::new(None) };
    static PAINTED: Cell<Option<isize>> = const { Cell::new(None) };
    static PAINTS: Cell<u32> = const { Cell::new(0) };
    static PRINTS: Cell<u32> = const { Cell::new(0) };
    static CLIENT_PRINTS: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "system" fn paint(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some((parent, _, _)) = FIRST_MESSAGE.get() {
        if h != parent && FIRST_CHILD_MESSAGE.get().is_none() {
            FIRST_CHILD_MESSAGE.set(Some((msg, Instant::now())));
        }
    } else {
        FIRST_MESSAGE.set(Some((h, msg, Instant::now())));
    }
    unsafe {
        if msg == DRAW_BANDS {
            let mode = wp.0 as isize;
            PAINTED.set(None);
            SetWindowLongPtrW(h, GWLP_USERDATA, mode);
            let ok = RedrawWindow(Some(h), None, None, RDW_UPDATENOW | RDW_INVALIDATE).as_bool()
                && PAINTED.take() == Some(mode)
                && GdiFlush().as_bool();
            return LRESULT(ok as isize);
        }
        if matches!(msg, WM_PRINT | WM_PRINTCLIENT | WM_PAINT)
            && GetWindowLongW(h, GWL_STYLE) as u32 & WS_CHILD.0 != 0
        {
            let mut ps = PAINTSTRUCT::default();
            let dc = if msg == WM_PAINT {
                BeginPaint(h, &mut ps)
            } else {
                HDC(wp.0 as _)
            };
            let mode = GetWindowLongPtrW(h, GWLP_USERDATA);
            let upper = if mode == 1 { BLACKNESS } else { WHITENESS };
            let lower = if mode == 0 { BLACKNESS } else { WHITENESS };
            let top = PatBlt(dc, 0, 0, SIDE, SPLIT, upper).as_bool();
            let bottom = PatBlt(dc, 0, SPLIT, SIDE, SIDE - SPLIT, lower).as_bool();
            // Finish both bands on this thread before releasing the paint DC
            // or returning the print DC to the caller.
            let flushed = GdiFlush().as_bool();
            let painted = (top && bottom && flushed).then_some(mode);
            if msg == WM_PAINT {
                let ended = EndPaint(h, &ps).as_bool();
                PAINTED.set(if ended { painted } else { None });
                PAINTS.set(PAINTS.get() + 1);
            } else if msg == WM_PRINT {
                PRINTS.set(PRINTS.get() + 1);
            } else {
                CLIENT_PRINTS.set(CLIENT_PRINTS.get() + 1);
            }
            return LRESULT(0);
        }
        DefWindowProcW(h, msg, wp, lp)
    }
}

fn paint_player(leaf: HWND, mode: isize) {
    // Only the owner may paint. This acknowledges WM_PAINT, not capture.
    assert_eq!(
        unsafe { SendMessageW(leaf, DRAW_BANDS, Some(WPARAM(mode as usize)), None) }.0,
        1,
        "player did not paint both bands"
    );
}

fn wait_for_bands(
    leaf: HWND,
    bounds: RECT,
    phase: &str,
    mode: isize,
    limit: Duration,
    start: Instant,
) -> Result<()> {
    let mut probe = dib::Buffer::new(leaf, bounds)?;
    let deadline = start + limit;
    let upper = if mode == 1 { 0 } else { 0x00ff_ffff };
    let mut attempts = 0;
    loop {
        attempts += 1;
        let paint_at = Instant::now();
        paint_player(leaf, mode);
        let read_at = Instant::now();
        assert!(read_at < deadline, "{phase} timed out before PrintWindow");
        let ready = probe.read(|pixels| {
            let (top, bottom) = pixels.split_at((SIDE * SPLIT) as usize);
            top.iter().all(|p| p & 0x00ff_ffff == upper)
                && bottom
                    .iter()
                    .all(|p| p & 0x00ff_ffff == (upper ^ 0x00ff_ffff))
        });
        let done = Instant::now();
        if attempts == 1 || matches!(ready, Ok(true)) || done >= deadline {
            let s = &probe.sample;
            eprintln!(
                r#"{{"wallpaper":"probe","phase":"{phase}","attempt":{attempts},"paint_us":{},"print_us":{},"read_us":{},"elapsed_us":{},"printed":{},"unwritten":{},"uniform_rgb":{},"bands":{}}}"#,
                (read_at - paint_at).as_micros(),
                s.elapsed.as_micros(),
                (done - read_at).as_micros(),
                (done - start).as_micros(),
                s.printed,
                s.unwritten,
                s.uniform,
                matches!(ready, Ok(true))
            );
        }
        // A synchronous PrintWindow can return correct pixels too late.
        assert!(done < deadline, "{phase} exceeded {limit:?}: {ready:?}");
        if matches!(ready, Ok(true)) {
            return Ok(());
        }
        // Rate-limit only rejected readiness probes, never the first call
        // or the cadence samples. This time counts against the same budget.
        thread::sleep(Duration::from_millis(16).min(deadline - done));
        assert!(Instant::now() < deadline, "{phase} timed out: {ready:?}");
    }
}

const CLASS: windows::core::PCWSTR = w!("IconLayer.Test.PrintLeaf");

fn gui_objects() -> (i64, i64) {
    unsafe {
        let process = GetCurrentProcess();
        (
            GetGuiResources(process, GR_GDIOBJECTS) as i64,
            GetGuiResources(process, GR_USEROBJECTS) as i64,
        )
    }
}

fn physical_pixels() {
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    assert!(!previous.0.is_null());
}

// Mirror the production boundary: PrintWindow is synchronous, but the
// player must keep servicing paints and sent messages until it returns.
// Neither the DIB nor its DC crosses threads. The private STA owns both
// HWNDs and the desktop stays alive through the worker join.
fn capture(leaf: HWND, run: impl FnOnce(HWND) -> Result<()> + Send + 'static) -> Result<()> {
    let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId())? }.0 as usize;
    let window = leaf.0 as usize;
    let worker = thread::spawn(move || {
        unsafe { SetThreadDesktop(HDESK(desktop as _))? };
        physical_pixels();
        run(HWND(window as _))
    });
    let handles = [HANDLE(worker.as_raw_handle())];
    let mut wait_failed = false;
    while !worker.is_finished() {
        unsafe {
            if wait_failed {
                // Even if the handle wait failed, service the worker's
                // synchronous messages until it can be joined.
                let _ = MsgWaitForMultipleObjectsEx(None, 50, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            } else {
                let wake = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    INFINITE,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if wake == WAIT_OBJECT_0 {
                    break;
                }
                wait_failed = wake.0 != WAIT_OBJECT_0.0 + 1;
            }
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }
    let result = worker.join();
    assert!(!wait_failed, "private player wait failed");
    // A worker assertion already emitted the original failure. Propagate
    // it after the join without skipping HWND and class teardown.
    result.unwrap_or_else(|_| Err(E_FAIL.into()))
}

fn with_surface(
    instance: HINSTANCE,
    phase: &'static str,
    mode: isize,
    limit: Duration,
    run: fn(HWND, RECT) -> Result<()>,
) -> Result<()> {
    struct Parent(HWND);
    impl Drop for Parent {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }
    // PrintWindow may copy the redirected surface instead of sending
    // WM_PRINT. Keep it paintable even on the private desktop.
    let (gdi, user) = gui_objects();
    FIRST_MESSAGE.set(None);
    FIRST_CHILD_MESSAGE.set(None);
    let start = Instant::now();
    let parent = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            CLASS,
            None,
            WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            SIDE,
            SIDE,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    let owner = Parent(parent);
    let (_, first, first_at) = FIRST_MESSAGE.get().expect("parent window message");
    let child_at = Instant::now();
    let leaf = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            None,
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            SIDE,
            SIDE,
            Some(parent),
            None,
            Some(instance),
            None,
        )?
    };
    let (leaf_first, leaf_first_at) = FIRST_CHILD_MESSAGE.get().expect("player window message");
    let redraw_at = Instant::now();
    unsafe {
        SetWindowLongPtrW(leaf, GWLP_USERDATA, mode);
        assert!(
            RedrawWindow(
                Some(parent),
                None,
                None,
                RDW_UPDATENOW | RDW_INVALIDATE | RDW_ALLCHILDREN
            )
            .as_bool()
        );
    }
    let redraw_us = redraw_at.elapsed().as_micros();
    let (live_gdi, live_user) = gui_objects();
    eprintln!(
        r#"{{"wallpaper":"created","phase":"{phase}","parent_us":{},"leaf_us":{},"first_message":{first},"first_message_us":{},"leaf_message":{leaf_first},"leaf_message_us":{},"redraw_us":{redraw_us},"gdi":{live_gdi},"user":{live_user}}}"#,
        (child_at - start).as_micros(),
        (redraw_at - child_at).as_micros(),
        (first_at - start).as_micros(),
        (leaf_first_at - child_at).as_micros()
    );
    let b = rect(-13, -12, -13 + SIDE, -12 + SIDE);
    let result = capture(leaf, move |leaf| {
        wait_for_bands(leaf, b, phase, mode, limit, redraw_at)?;
        run(leaf, b)
    });
    let destroy_at = Instant::now();
    drop(owner);
    let destroy_us = destroy_at.elapsed().as_micros();
    let (end_gdi, end_user) = gui_objects();
    eprintln!(
        r#"{{"wallpaper":"destroyed","phase":"{phase}","destroy_us":{destroy_us},"elapsed_us":{},"wm_paint":{},"wm_print":{},"wm_printclient":{},"gdi":{end_gdi},"user":{end_user},"gdi_delta":{},"user_delta":{}}}"#,
        start.elapsed().as_micros(),
        PAINTS.take(),
        PRINTS.take(),
        CLIENT_PRINTS.take(),
        end_gdi - gdi,
        end_user - user
    );
    assert!(!unsafe { IsWindow(Some(parent)).as_bool() });
    assert!(!unsafe { IsWindow(Some(leaf)).as_bool() });
    result
}

fn exercise() -> Result<()> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(paint),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    };
    assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
    // Cold PrintWindow can stall on a private desktop. Require real pixels
    // before destroying this fixture; the child process bounds a hung call.
    let result = std::panic::catch_unwind(|| {
        with_surface(
            instance,
            "cold PrintWindow",
            0,
            Duration::from_secs(20),
            |_, _| Ok(()),
        )?;
        with_surface(
            instance,
            "player first frame",
            1,
            Duration::from_secs(2),
            exercise_player,
        )
    });
    unsafe { UnregisterClassW(CLASS, Some(instance))? };
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn exercise_player(leaf: HWND, b: RECT) -> Result<()> {
    let mut desktop = area::Desktop::new(b)?;
    let mut t = Tile {
        buffer: dib::Buffer::new(leaf, b).expect("create player capture DIB"),
        area: area::Tile::new(b, b),
        due: Instant::now(),
        cadence: Cadence::default(),
    };
    let mut frame_no = 0;
    let mut sample = |t: &mut Tile, mode| -> Result<(bool, u32)> {
        frame_no += 1;
        let start = Instant::now();
        paint_player(leaf, mode);
        let read_at = Instant::now();
        let read = t.buffer.read(|p| t.area.update(p, &mut desktop));
        let s = &t.buffer.sample;
        eprintln!(
            r#"{{"wallpaper":"sample","frame":{frame_no},"mode":{mode},"paint_us":{},"print_us":{},"elapsed_us":{},"printed":{},"unwritten":{},"uniform_rgb":{},"accepted":{},"changed":{}}}"#,
            (read_at - start).as_micros(),
            s.elapsed.as_micros(),
            start.elapsed().as_micros(),
            s.printed,
            s.unwritten,
            s.uniform,
            read.is_ok(),
            matches!(read, Ok(true))
        );
        let changed = read?;
        // Advance along the scheduled deadlines without sleeping the test.
        t.schedule(t.due, changed);
        let frame = desktop.frame().expect("reduce full player grid");
        assert_eq!(frame.pixels[2], frame.pixels[0] ^ 0x00ff_ffff);
        Ok((changed, frame.pixels[0]))
    };
    assert_eq!(sample(&mut t, 0).expect("initial print"), (true, u32::MAX));
    for _ in 0..4 {
        assert_eq!(sample(&mut t, 0).expect("still print"), (false, u32::MAX));
    }
    let fifth = t.due;
    assert_eq!(sample(&mut t, 0).expect("idle print"), (false, u32::MAX));
    assert_eq!(t.due - fifth, IDLE);
    let resume = t.due;
    assert_eq!(
        sample(&mut t, 1).expect("resumed print"),
        (true, 0xff000000)
    );
    assert_eq!(t.due - resume, ACTIVE);
    assert!(sample(&mut t, 2).is_err()); // Solid white.
    let rejected = &t.buffer.sample;
    assert!(rejected.printed && rejected.white && rejected.unwritten == 0);
    Ok(())
}

#[test]
fn private_player_print_changes_then_backs_off_and_rejects_stale_content() -> crate::AppResult<()> {
    // A hung PrintWindow is not cancellable, even for a test-owned HWND.
    // Always keep the worker and its message pump under the child watchdog.
    crate::check::menus::process::private_test(|| {
        // Keep the private player's bands and the capture DIB in physical
        // pixels. A virtualized 17px surface blends the band boundary.
        physical_pixels();
        exercise().map_err(crate::shell::error)
    })
}

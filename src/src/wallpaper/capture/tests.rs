use super::*;
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{Com::CoCreateGuid, LibraryLoader::GetModuleHandleW, StationsAndDesktops::*},
    },
    core::{HSTRING, w},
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
unsafe extern "system" fn paint(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(msg, WM_PRINT | WM_PAINT)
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
            let _ = PatBlt(dc, 0, 0, 17, 9, upper);
            let _ = PatBlt(dc, 0, 9, 17, 8, lower);
            if msg == WM_PAINT {
                let _ = EndPaint(h, &ps);
            }
            return LRESULT(0);
        }
        DefWindowProcW(h, msg, wp, lp)
    }
}

fn exercise() -> Result<()> {
    let class = w!("IconLayer.Test.PrintLeaf");
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(paint),
        hInstance: instance,
        lpszClassName: class,
        ..Default::default()
    };
    assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
    let parent = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            class,
            None,
            WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            17,
            17,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    let leaf = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            None,
            WS_CHILD | WS_VISIBLE,
            0,
            0,
            17,
            17,
            Some(parent),
            None,
            Some(instance),
            None,
        )?
    };
    let b = rect(-13, -12, 4, 5);
    unsafe {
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
    let mut desktop = area::Desktop::new(b)?;
    let mut t = Tile {
        buffer: dib::Buffer::new(leaf, b)?,
        area: area::Tile::new(b, b),
        due: Instant::now(),
        cadence: Cadence::default(),
    };
    let mut sample = |t: &mut Tile, mode| -> Result<(bool, u32)> {
        unsafe {
            SetWindowLongPtrW(leaf, GWLP_USERDATA, mode);
            assert!(RedrawWindow(Some(leaf), None, None, RDW_UPDATENOW | RDW_INVALIDATE).as_bool());
            assert!(GdiFlush().as_bool());
            // Full-content printing may use the composed surface rather
            // than WM_PRINT. Wait for our test's own WM_PAINT to land.
            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
        }
        let changed = t.buffer.read(|p| t.area.update(p, &mut desktop))?;
        // Advance along the scheduled deadlines without sleeping the test.
        t.schedule(t.due, changed);
        Ok((changed, desktop.frame()?.pixels[0]))
    };
    assert_eq!(sample(&mut t, 0)?, (true, u32::MAX));
    for _ in 0..4 {
        assert_eq!(sample(&mut t, 0)?, (false, u32::MAX));
    }
    let fifth = t.due;
    assert_eq!(sample(&mut t, 0)?, (false, u32::MAX));
    assert_eq!(t.due - fifth, IDLE);
    let resume = t.due;
    assert_eq!(sample(&mut t, 1)?, (true, 0xff000000));
    assert_eq!(t.due - resume, ACTIVE);
    assert!(sample(&mut t, 2).is_err()); // Solid white.
    unsafe {
        DestroyWindow(parent)?;
        UnregisterClassW(class, Some(instance))?;
    }
    assert!(!unsafe { IsWindow(Some(leaf)).as_bool() });
    Ok(())
}

#[test]
fn private_player_print_changes_then_backs_off_and_rejects_stale_content() -> Result<()> {
    let name = HSTRING::from(format!("IconLayer-Print-{:?}", unsafe { CoCreateGuid()? }));
    let flags = DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0;
    let desktop =
        unsafe { CreateDesktopW(&name, None, None, DESKTOP_CONTROL_FLAGS(0), flags, None)? };
    let handle = desktop.0 as usize;
    let result = thread::spawn(move || {
        unsafe { SetThreadDesktop(HDESK(handle as _))? };
        exercise()
    })
    .join();
    unsafe { CloseDesktop(desktop)? };
    result.unwrap()
}

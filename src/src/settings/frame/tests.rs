//! Real modal pumps and capture on a non-input desktop. The burst test
//! uses the actual frame clock and no cursor override. Geometry tests
//! supply screen samples one frame apart to exercise every waypoint.
use super::*;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::*,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const SAMPLE: u32 = WM_APP + 0x279;

struct Trace<'a> {
    hwnd: HWND,
    drag: &'a CaptionDrag,
    motion: &'a Controls,
    sampled: Cell<Instant>,
    moves: RefCell<Vec<((i32, i32), u128)>>,
    system_move: Cell<bool>,
    closed: Cell<bool>,
    release: Cell<Option<POINT>>,
}

impl Drop for Trace<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(observe), 1);
        }
    }
}

unsafe extern "system" fn observe(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let t = &*(data as *const Trace);
        match msg {
            SAMPLE => {
                t.drag.frame(hwnd, t.motion);
                t.drag.test_point.set(Some(POINT {
                    x: w.0 as i32,
                    y: l.0 as i32,
                }));
                t.sampled.set(Instant::now());
                return LRESULT(0);
            }
            WM_WINDOWPOSCHANGING if let Some(mut up) = t.release.take() => {
                let _ = ScreenToClient(hwnd, &mut up);
                SendMessageW(hwnd, WM_LBUTTONUP, None, Some(LPARAM(xy(up.x, up.y))));
            }
            WM_COMMAND if w.0 == CLOSE as usize => t.closed.set(true),
            WM_MOVE => {
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                t.moves
                    .borrow_mut()
                    .push(((r.left, r.top), t.sampled.get().elapsed().as_micros()));
            }
            WM_SYSCOMMAND if w.0 & 0xfff0 == SC_MOVE as usize => {
                t.system_move.set(true);
                return LRESULT(0);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

fn xy(x: i32, y: i32) -> isize {
    (x as u16 as u32 | ((y as u16 as u32) << 16)) as isize
}

// Repeated messages with one fixed cursor sample don't catch flooding DWM.
// Feed distinct points within a frame and across frames. On the private
// desktop the driver supplies signed client coordinates, not a live cursor.
fn burst(t: &Trace, start: RECT, (gx, gy): (i32, i32)) -> AppResult<()> {
    use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{RDW_ALLCHILDREN, RDW_UPDATENOW, RedrawWindow};

    let h = t.hwnd;
    assert!(t.drag.test_point.get().is_none());
    t.motion.test_clock(true, false);
    unsafe {
        let send = |msg, w, dx| {
            let mut p = POINT {
                x: start.left + gx + dx,
                y: start.top + gy,
            };
            if msg != WM_NCLBUTTONDOWN {
                assert!(ScreenToClient(h, &mut p).as_bool());
            }
            SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(xy(p.x, p.y))));
        };
        let bounds = |phase: &str| -> AppResult<RECT> {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).map_err(error)?;
            println!(
                r#"{{"caption":"dwm_begin","phase":"{phase}","hwnd_origin":[{},{}]}}"#,
                r.left, r.top
            );
            let query = Instant::now();
            DwmGetWindowAttribute(
                h,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut r).cast(),
                size_of::<RECT>() as _,
            )
            .map_err(error)?;
            println!(
                r#"{{"caption":"dwm_end","phase":"{phase}","query_us":{},"dwm_origin":[{},{}]}}"#,
                query.elapsed().as_micros(),
                r.left,
                r.top
            );
            Ok(r)
        };
        // The two synchronous DPI changes have not yielded to a message
        // pump yet. Finish pending paints before asking DWM for a baseline.
        println!(r#"{{"caption":"paint_after_dpi"}}"#);
        RedrawWindow(Some(h), None, None, RDW_ALLCHILDREN | RDW_UPDATENOW)
            .ok()
            .map_err(error)?;
        assert_eq!(bounds("initial")?, start);
        send(WM_NCLBUTTONDOWN, HTCAPTION as _, 0);
        assert_eq!(GetCapture(), h);
        for dx in (1..=192).chain((17..192).rev()) {
            send(WM_MOUSEMOVE, 1, dx);
        }
        assert_eq!(
            t.moves.borrow().len(),
            1,
            "only the first move is immediate"
        );
        let pump = || {
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        let now = Instant::now();
        while t.moves.borrow().len() < 2 {
            assert!(now.elapsed() < Duration::from_secs(2), "no trailing frame");
            pump();
        }
        let waited = Instant::now();
        let composed = bounds("trailing_frame")?;
        assert_eq!((composed.left, composed.top), (start.left + 17, start.top));
        println!(
            "367 distinct MOVE including reversal: 2 HWND moves, DWM bounds in {:?}",
            waited.elapsed()
        );

        // Keep moving during the same press, reversing after three real
        // updates. The clock, not a prerecorded endpoint, sets each stride.
        let mut dx = 17;
        let mut expected = vec![1, dx];
        for direction in [1, 1, 1, -1, -1, -1] {
            let now = Instant::now();
            while t.moves.borrow().len() == expected.len() {
                assert!(now.elapsed() < Duration::from_secs(2), "drag clock stalled");
                // Stay on odd offsets so neither the pending MOVE (80)
                // nor the release (0) can coincide with the last frame.
                dx += 2 * direction;
                send(WM_MOUSEMOVE, 1, dx);
                assert_eq!(t.moves.borrow().len(), expected.len(), "unpaced MOVE");
                pump();
            }
            assert_eq!(GetCapture(), h);
            assert_eq!(
                t.moves.borrow().last().unwrap().0,
                (start.left + dx, start.top)
            );
            expected.push(dx);
        }

        // Release before the next wake; the last held point must not replay.
        send(WM_MOUSEMOVE, 1, 80);
        assert_eq!(t.moves.borrow().len(), expected.len(), "unpaced final MOVE");
        send(WM_LBUTTONUP, 0, 0);
        assert!(GetCapture().is_invalid());
        let released = Instant::now();
        while released.elapsed() < Duration::from_millis(100) {
            pump();
        }
        assert_eq!(bounds("release")?, start);
        let offsets: Vec<_> = t
            .moves
            .take()
            .iter()
            .map(|((x, _), _)| x - start.left)
            .collect();
        expected.push(0);
        assert_eq!(offsets, expected);
        println!("continuous drag HWND offsets including release: {offsets:?}; no replay");
    }
    Ok(())
}

/// Use an actual display boundary, simulating 144 DPI on the left and 96
/// on the right. The monitor nearest a 1008 px window can differ from that
/// of the 672 px window that would replace it under the very same grip.
pub(in crate::settings) fn mixed_seam(
    hwnd: HWND,
    drag: &CaptionDrag,
    motion: &Controls,
) -> AppResult<()> {
    unsafe {
        let seam = GetSystemMetrics(SM_CXSCREEN);
        let monitor = |x| MonitorFromPoint(POINT { x, y: 150 }, MONITOR_DEFAULTTONEAREST);
        if monitor(seam - 10) == monitor(seam + 10) {
            println!("no adjacent right monitor; two-screen seam not exercised");
            return Ok(());
        }
        let send = |msg, w, l| SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l)));
        let rect = || {
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r).unwrap();
            r
        };
        let press = || {
            let r = rect();
            send(
                WM_NCLBUTTONDOWN,
                HTCAPTION as _,
                xy(r.left + 12, r.top + 30),
            );
            assert_eq!(GetCapture(), hwnd);
        };
        let dpi = |value: i32, left| {
            let area = RECT {
                left,
                top: 80,
                right: left + 672,
                bottom: 712,
            };
            send(
                WM_DPICHANGED,
                xy(value, value) as _,
                (&raw const area) as isize,
            );
        };
        let step = |x| {
            drag.frame(hwnd, motion);
            drag.test_point.set(Some(POINT { x, y: 130 }));
            send(WM_MOUSEMOVE, 1, xy(1, 1));
            let r = rect();
            let width = r.right - r.left;
            let (gx, gy) = match width {
                1008 => (12, 30),
                672 => (8, 20),
                _ => panic!("unexpected seam width {width}"),
            };
            assert_eq!((r.left + gx, r.top + gy), (x, 130));
            width
        };
        let gap = seam - 480;
        press();
        step(gap);
        for proposed_left in [seam + 10, gap - 12] {
            dpi(96, proposed_left);
            assert_eq!(rect().left, gap - 12);
        }
        for x in [gap + 1, gap - 1, gap] {
            assert_eq!(step(x), 1008);
        }
        send(WM_LBUTTONUP, 0, xy(13, 30));
        let dropped = rect();
        assert_eq!(dropped.left, gap + 1 - 12);
        assert!(GetCapture().is_invalid());
        // Re-grab in the unstable interval. No second WM_DPICHANGED is
        // needed to apply the pending layout once the grip clears it.
        press();
        for x in gap + 2..=seam - 323 {
            step(x);
        }
        assert_eq!(rect().right - rect().left, 672);
        step(seam - 330);
        dpi(144, seam - 1080);
        assert_eq!(rect().left, seam - 330 - 8);
        for x in (seam - 497..seam - 330).rev() {
            step(x);
        }
        assert_eq!(rect().right - rect().left, 1008);
        assert!(drag.filter(
            hwnd,
            &MSG {
                hwnd,
                message: WM_KEYDOWN,
                wParam: WPARAM(VK_ESCAPE.0 as _),
                ..Default::default()
            }
        ));
        assert_eq!(rect(), dropped);
        assert!(GetCapture().is_invalid());
        println!(
            "seam={seam}: grip x={gap}, 1008→672→1008, 1 px steps, release/re-grab and Esc OK"
        );
        Ok(())
    }
}

pub(in crate::settings) fn track(
    hwnd: HWND,
    drag: &CaptionDrag,
    motion: &Controls,
    edit: HWND,
    grab: (i32, i32),
    run: impl FnOnce() -> AppResult<bool>,
) -> AppResult<()> {
    assert!(crate::session::isolated());
    println!(r#"{{"caption":"capture_and_dpi"}}"#);
    let mut r = RECT::default();
    let (gx, gy) = grab;
    let post =
        |h, msg, w, l| unsafe { PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l)) }.map_err(error);
    let sample = |x: i32, y: i32| post(hwnd, SAMPLE, (x + gx) as usize, (y + gy) as isize);
    let trace = Trace {
        hwnd,
        drag,
        motion,
        sampled: Cell::new(Instant::now()),
        moves: RefCell::default(),
        system_move: Cell::default(),
        closed: Cell::default(),
        release: Cell::default(),
    };
    unsafe {
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        let _ = SetFocus(Some(edit));
        assert_eq!(GetFocus(), edit);
        let down = xy(r.left + gx, r.top + gy);
        let send = |msg, w, l| SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0;
        assert_eq!(send(WM_NCHITTEST, 0, down), HTCAPTION as isize);
        // A child already owns capture; do not steal it for a caption press.
        SetCapture(edit);
        send(WM_NCLBUTTONDOWN, HTCAPTION as _, down);
        assert_eq!(GetCapture(), edit);
        ReleaseCapture().map_err(error)?;
        for msg in [WM_CANCELMODE, WM_ACTIVATE, WM_KILLFOCUS, WM_CAPTURECHANGED] {
            send(WM_NCLBUTTONDOWN, HTCAPTION as _, down);
            assert_eq!(GetCapture(), hwnd);
            if msg == WM_CAPTURECHANGED {
                SetCapture(edit);
                assert_eq!(GetCapture(), edit);
                ReleaseCapture().map_err(error)?;
            } else {
                send(msg, 0, 0);
            }
            assert!(GetCapture().is_invalid());
            send(WM_MOUSEMOVE, 1, xy(1100, 100));
        }
        // Synchronous DPI reflow must keep the grip and not accumulate drift.
        send(WM_NCLBUTTONDOWN, HTCAPTION as _, down);
        for dpi in [96i32, 144] {
            send(
                WM_DPICHANGED,
                xy(dpi, dpi) as usize,
                (&raw const r) as isize,
            );
            let mut scaled = RECT::default();
            GetWindowRect(hwnd, &mut scaled).map_err(error)?;
            assert_eq!(GetCapture(), hwnd);
            let x = gx * (scaled.right - scaled.left) / (r.right - r.left);
            assert_eq!(
                (scaled.left + x, scaled.top + gy * dpi / 144),
                (r.left + gx, r.top + gy)
            );
        }
        send(WM_CANCELMODE, 0, 0);
        SetWindowSubclass(hwnd, Some(observe), 1, (&raw const trace) as usize)
            .ok()
            .map_err(error)?;
        burst(&trace, r, grab)?;
        // A nested UP during a synchronous move must beat that older move.
        send(WM_NCLBUTTONDOWN, HTCAPTION as _, down);
        trace.release.set(Some(POINT {
            x: r.left + gx + 10,
            y: r.top + gy + 12,
        }));
        drag.test_point.set(Some(POINT {
            x: r.left + gx + 65,
            y: r.top + gy + 48,
        }));
        send(WM_MOUSEMOVE, 1, xy(10, 10));
        assert!(GetCapture().is_invalid());
        assert_eq!(
            trace.moves.take().last().unwrap().0,
            (r.left + 10, r.top + 12)
        );
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        let down = xy(r.left + gx, r.top + gy);
        assert_eq!(GetFocus(), edit);
        post(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as _, down)?;
        // 1920x1080 recording of a 2560x1440 desktop, relative to (510,294).
        // The pointer is already at (1404,349) as the old moves arrive.
        let dx = |x| (x - 510) * 4 / 3;
        let dy = |y| (y - 294) * 4 / 3;
        let far = (r.left + dx(1404), r.top + dy(349));
        let back = (r.left + dx(1198), r.top + dy(512));
        sample(far.0, far.1)?;
        for key in [VK_UP, VK_RETURN] {
            post(edit, WM_KEYDOWN, key.0 as _, 0)?;
            post(edit, WM_KEYUP, key.0 as _, 0)?;
        }
        post(edit, WM_CHAR, '9' as _, 0)?;
        for _ in 0..48 {
            for (x, y) in [(543, 294), (642, 294), (848, 300), (1049, 306), (1178, 319)] {
                post(hwnd, WM_MOUSEMOVE, 1, xy(gx + dx(x), gy + dy(y)))?;
            }
        }
        let left = (-gx - 98, 42);
        let across = (GetSystemMetrics(SM_CXSCREEN) + 80, 84);
        let monitor = |x| MonitorFromPoint(POINT { x, y: 100 }, MONITOR_DEFAULTTONEAREST);
        println!(
            "caption: 144→96→144, nested release, capture transfer and cancellation OK; 240 stale MOVE, cross-monitor={}",
            monitor(80) != monitor(across.0)
        );
        for (x, y) in [across, back, left] {
            sample(x, y)?;
            post(hwnd, WM_MOUSEMOVE, 1, xy(2000, 10))?;
        }
        // The current sample has already moved on by the time the queued UP
        // arrives. Read its actual private-queue screen point without removal.
        sample(far.0, far.1)?;
        post(hwnd, WM_LBUTTONUP, 0, xy(-380, 500))?;
        let mut up = MSG::default();
        assert!(
            PeekMessageW(&mut up, Some(hwnd), WM_LBUTTONUP, WM_LBUTTONUP, PM_NOREMOVE).as_bool()
        );
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromPoint(up.pt, MONITOR_DEFAULTTONEAREST), &mut info)
            .ok()
            .map_err(error)?;
        let work = info.rcWork;
        // Even an off-screen UP leaves a 48 DIP grip plus the close area.
        let header = px(HEADER, 144);
        let min_left = work.left + 2 * header - (r.right - r.left);
        let end = (
            (up.pt.x - gx).clamp(min_left, work.right - header),
            (up.pt.y - gy).clamp(work.top, work.bottom - header),
        );
        assert_ne!(end, far);
        println!(
            "queued UP {:?}, expected reachable origin {end:?}, current sample already at {far:?}",
            up.pt
        );
        sample(far.0, far.1)?;
        post(hwnd, WM_MOUSEMOVE, 1, xy(2000, 10))?;
        // Escape and its key repeat cancel the second drag, not the edit.
        post(
            hwnd,
            WM_NCLBUTTONDOWN,
            HTCAPTION as _,
            xy(end.0 + gx, end.1 + gy),
        )?;
        post(hwnd, WM_MOUSEMOVE, 1, xy(-300, 200))?;
        for flags in [0, 1 << 30] {
            post(edit, WM_KEYDOWN, VK_ESCAPE.0 as _, flags)?;
        }
        post(edit, WM_KEYUP, VK_ESCAPE.0 as _, 0)?;
        post(hwnd, WM_LBUTTONUP, 0, xy(50, 50))?;
        post(
            hwnd,
            WM_COMMAND,
            CLOSE as _,
            GetDlgItem(Some(hwnd), CLOSE).map_err(error)?.0 as _,
        )?;
        println!(r#"{{"caption":"modal_pump"}}"#);
        assert!(run()?);
        let moves = trace.moves.take();
        println!(
            "caption (screen origin, sample-to-GetWindowRect us): {moves:?}; SC_MOVE={}",
            trace.system_move.get()
        );
        assert!(!trace.system_move.get());
        assert!(
            trace.closed.get(),
            "Esc must leave the editor open for Close"
        );
        assert_eq!(
            moves.iter().map(|m| m.0).collect::<Vec<_>>(),
            [far, across, back, left, end, far, end]
        );
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        assert_eq!((r.left, r.top), end);
        assert_eq!(GetFocus(), edit);
        assert!(GetCapture().is_invalid());
    }
    Ok(())
}

//! Reproduce the real controls on the existing private non-input desktop.
//! Set ICON_LAYER_CONTAINERS_CAPTURE to an empty directory; additionally
//! set ICON_LAYER_PALETTE_FRAMES to render the 120 Hz sequence palette-%03d.
use super::super::tests::{capture, fixture, isolated, open, open_with, post};
use super::*;
use std::time::Duration;

mod hit;
mod scene;
mod trigger;

fn manual(d: &Dialog, enabled: bool) {
    d.motion.test_clock(enabled, true);
    d.palette.enabled.set(enabled);
    d.look.borrow_mut().contrast = false;
    d.palette.now.set(Some(Instant::now()));
}

// Synthetic messages do not update the system's last-input modality.
// Set the cue on both private window trees before mounting a parked page
// or lifting the palette. Never move focus to make a screenshot.
fn keyboard_cues(d: &Dialog, visible: bool) {
    let focus = unsafe { GetFocus() };
    let action = if visible { UIS_CLEAR } else { UIS_SET };
    for host in [d.hwnd, d.inactive] {
        send(
            host,
            WM_CHANGEUISTATE,
            (action | (UISF_HIDEFOCUS << 16)) as _,
            0,
        );
    }
    assert_eq!(unsafe { GetFocus() }, focus);
    for h in [d.hwnd, d.inactive, focus] {
        assert_eq!(
            send(h, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0,
            visible
        );
    }
}

fn pointer_sequence(d: &Dialog) {
    manual(d, true);
    keyboard_cues(d, false);
}

fn step(d: &Dialog, micros: u64) -> AppResult<()> {
    let t = d.palette.now.get().unwrap() + Duration::from_micros(micros);
    d.palette.now.set(Some(t));
    d.motion.test_elapsed((micros + 500) / 1000);
    d.palette_frame(t)?;
    // The manual clock has no message pump. Present a real frame before
    // subsequent pointer events; a WM_PRINT screenshot is not a paint.
    unsafe { UpdateWindow(d.child(QUICK)).ok().map_err(error)? };
    assert!(d.failure.borrow().is_none(), "{:?}", d.failure.borrow());
    Ok(())
}

fn key(d: &Dialog, key: VIRTUAL_KEY) -> AppResult<()> {
    let h = unsafe { GetFocus() };
    assert!(d.key(&MSG {
        hwnd: h,
        message: WM_KEYDOWN,
        wParam: WPARAM(key.0 as _),
        ..Default::default()
    })?);
    Ok(())
}

fn coords(x: i32, y: i32) -> isize {
    (((y as u16 as u32) << 16) | (x as u16 as u32)) as isize
}

fn pointer(d: &Dialog, id: i32, msg: u32, x: i32, y: i32) {
    let unit = d.look.borrow().scale.dpi;
    send(
        d.quick(id),
        msg,
        usize::from(msg != WM_LBUTTONUP),
        coords(x * unit / 96, y * unit / 96),
    );
}

fn click(d: &Dialog, id: i32) {
    pointer(d, id, WM_LBUTTONDOWN, 16, 16);
    pointer(d, id, WM_LBUTTONUP, 16, 16);
}

// The new layouts use the same edit transaction and native notification
// paths. Check the relationship between what is drawn and what gets focus.
#[test]
fn design_sessions() -> AppResult<()> {
    isolated(|owner| {
        for design in Design::ALL {
            design_session(owner, design)?;
        }
        Ok(())
    })
}

fn design_session(owner: HWND, design: Design) -> AppResult<()> {
    let (w, id) = fixture()?;
    let original = w.clone();
    let name = design.id();
    let d = open_with(owner, &w, id, false, design)?;
    let shot = |suffix: &str| capture(&d, &format!("{name}-{suffix}"));
    pointer_sequence(&d);
    assert_eq!(d.colors().design, design);
    assert_eq!(*d.current(), w);
    let scale = d.look.borrow().scale;
    assert_eq!(
        scale.side(),
        matches!(design, Design::Index | Design::Frost | Design::Liquid)
    );
    assert_eq!(scale.channels(), design == Design::Deck);
    shot("layout")?;
    if scale.side() {
        let first = d.widget(PAGE).unwrap().area;
        let next = d.widget(PAGE + 1).unwrap().area;
        assert_eq!(first.bottom, next.top);
        assert_eq!(first.left, next.left);
        key(&d, VK_DOWN)?;
        assert_eq!(unsafe { GetFocus() }, d.child(PAGE + 1));
        step(&d, 36_000)?;
        let mark = d.motion.side_indicator(PAGE, native(first));
        assert!(mark.velocity > 0. && mark.center > mark.width / 2.);
        shot("indexing")?;
        key(&d, VK_END)?;
        assert_eq!(d.page.get(), LAST_PAGE);
        key(&d, VK_HOME)?;
        assert_eq!(d.page.get(), PAGE);
    }
    for (page, suffix) in [
        (PAGE + 2, "icons"),
        (LAST_PAGE, "motion"),
        (PAGE + 1, "appearance"),
    ] {
        send(d.child(page), BM_CLICK, 0, 0);
        assert_eq!(d.page.get(), page);
        step(&d, 700_000)?;
        shot(suffix)?;
    }
    assert_eq!(*d.current(), w);
    let slider = d.child(ALPHA + TRACK);
    let mut r = RECT::default();
    send(slider, TBM_GETTHUMBRECT, 0, (&raw mut r) as isize);
    let start = coords((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    send(slider, WM_LBUTTONDOWN, 1, start);
    send(slider, WM_MOUSEMOVE, 1, start + scale.px(64) as isize);
    send(slider, WM_LBUTTONUP, 0, start + scale.px(64) as isize);
    let n = send(slider, GET_POS, 0, 0) as i32;
    assert!(n > w.panel(id).unwrap().style.transparency);
    assert_eq!(d.palette_style().transparency, n);
    assert_eq!(read(d.child(ALPHA)), n.to_string());
    click(&d, TRIGGER);
    step(&d, 52_000)?;
    shot("opening")?;
    let before = d.palette.motion.get().unfold;
    assert!(before.active());
    click(&d, TRIGGER);
    assert_eq!(d.palette.motion.get().unfold.velocity(), before.velocity());
    step(&d, 75_000)?;
    assert!(d.palette.motion.get().unfold.velocity() < 0.);
    click(&d, TRIGGER);
    step(&d, 700_000)?;
    assert!(!unsafe { IsWindowVisible(d.quick(RAIL)) }.as_bool());
    assert!(d.palette.presented.get().rail.is_none());
    shot("tools")?;
    for i in [3, 0, 1, 2] {
        click(&d, SWATCH + i);
        assert_eq!(
            d.palette_style(),
            RECIPES[i as usize].apply(w.panel(id).unwrap().style)
        );
    }
    step(&d, 700_000)?;
    shot("night")?;
    key(&d, VK_TAB)?;
    assert_eq!(unsafe { GetFocus() }, slider);
    key(&d, VK_RIGHT)?;
    assert_eq!(read(d.child(ALPHA)), "23");
    key(&d, VK_LEFT)?;
    assert_eq!(read(d.child(ALPHA)), "22");
    if design == Design::Deck {
        deck_precision(&d);
    }
    key(&d, VK_ESCAPE)?;
    step(&d, 700_000)?;
    assert!(!d.palette.lifted());
    shot("dark")?;
    let expected = d.current();
    post(d.child(SAVE), BM_CLICK, 0, 0)?;
    let mut seen = 0;
    let saved = d.run(owner, &mut |candidate| {
        assert_eq!(candidate, expected.as_ref());
        seen += 1;
        Ok(())
    })?;
    assert_eq!(saved.as_ref(), Some(expected.as_ref()));
    assert_eq!(seen, 1);
    drop(d);
    let reopened = open_with(owner, saved.as_ref().unwrap(), id, false, design)?;
    manual(&reopened, false);
    click(&reopened, TRIGGER);
    assert_eq!(reopened.palette_style(), expected.panel(id).unwrap().style);
    assert_eq!(send(reopened.quick(SWATCH + 2), BM_GETCHECK, 0, 0), 1);
    assert_eq!(
        send(reopened.quick(RAIL), GET_POS, 0, 0),
        reopened.palette_style().transparency as isize
    );
    drop(reopened);
    let d = open_with(owner, &w, id, true, design)?;
    pointer_sequence(&d);
    assert!(!d.look.borrow().scale.side());
    assert_eq!(
        d.widget(PAGE).unwrap().area.right,
        d.widget(PAGE + 1).unwrap().area.left
    );
    send(d.child(LAST_PAGE), BM_CLICK, 0, 0);
    write(d.child(DURATION), "0")?;
    send(d.child(PAGE + 1), BM_CLICK, 0, 0);
    assert!(!d.motion.running());
    capture(&d, &format!("{name}-compact"))?;
    click(&d, TRIGGER);
    assert!(!d.palette.motion.get().moving());
    key(&d, VK_ESCAPE)?;
    assert!(!d.palette.lifted());
    d.look.borrow_mut().contrast = true;
    d.motion.preferences(true);
    click(&d, TRIGGER);
    click(&d, SWATCH + 1);
    assert!(!d.palette.motion.get().moving());
    capture(&d, &format!("{name}-contrast"))?;
    post(d.quick(SWATCH + 1), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
    post(d.quick(TRIGGER), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
    let mut seen = 0;
    let cancelled = d.run(owner, &mut |candidate| {
        assert_eq!(
            candidate.panel(id).unwrap().style.transparency,
            RECIPES[1].transparency
        );
        seen += 1;
        Ok(())
    })?;
    assert!(cancelled.is_none());
    assert_eq!(seen, 1);
    assert_eq!(w, original);
    Ok(())
}

// Use the actual native thumb position for both the full and compact
// trackbars. Coordinates stay in client pixels even at fractional DPI.
fn stroke(h: HWND) -> impl Fn(u32, i32) {
    let rail = Rail::read(h, RECT::default());
    let x = (rail.thumb.left + rail.thumb.right) / 2;
    let y = (rail.thumb.top + rail.thumb.bottom) / 2;
    move |msg, delta| {
        let dx = (delta as f64 * rail.span() as f64 / 100.).round() as i32;
        send(h, msg, usize::from(msg != WM_LBUTTONUP), coords(x + dx, y));
    }
}

fn deck_precision(d: &Dialog) {
    use windows::Win32::System::SystemServices::MK_CONTROL;
    let rail = d.child(ALPHA + TRACK);
    let ctrl = MK_CONTROL.0 as usize | 1;
    let drag = stroke(rail);
    drag(WM_LBUTTONDOWN, 0);
    drag(WM_MOUSEMOVE, 20);
    assert_eq!(d.palette_style().transparency, 42);
    let r = Rail::read(rail, RECT::default());
    let at = |n| {
        coords(
            (r.thumb.left + r.thumb.right) / 2 + n,
            (r.thumb.top + r.thumb.bottom) / 2,
        )
    };
    send(rail, WM_MOUSEMOVE, ctrl, at(0));
    assert_eq!(d.palette_style().transparency, 42);
    send(rail, WM_MOUSEMOVE, ctrl, at(r.span() / 5));
    assert_eq!(d.palette_style().transparency, 46);
    drag(WM_MOUSEMOVE, 40);
    drag(WM_LBUTTONUP, 40);
    let screen = input::map(
        POINT {
            x: r.thumb.left,
            y: r.thumb.top,
        },
        Some(rail),
        None,
    );
    for expected in [46, 47] {
        send(rail, WM_MOUSEWHEEL, 60 << 16, coords(screen.x, screen.y));
        assert_eq!(d.palette_style().transparency, expected);
        assert_eq!(send(rail, GET_POS, 0, 0), expected as isize);
    }
}

#[test]
fn parent_click_protects_only_the_visible_main_track() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, false);
        let track = d.widget(ALPHA_TRACK).unwrap();
        let at = track.area.middle();
        let down = |x, y| send(d.hwnd, WM_PARENTNOTIFY, WM_LBUTTONDOWN as _, coords(x, y));
        for page in [PAGE, track.page] {
            d.focus_page(page)?;
            click(&d, TRIGGER);
            let host = d.geometry().host;
            down(host.left, host.top);
            assert!(d.palette.open());
            down(at.x, at.y);
            assert_eq!(d.palette.open(), page == track.page);
        }
        down(track.area.right, at.y);
        assert!(!d.palette.open());
        assert_eq!(*d.current(), w);
        Ok(())
    })
}

#[test]
fn palette_private() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let original = w.clone();
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        let trigger = d.quick(TRIGGER);
        let rail = d.quick(RAIL);
        let tools: Vec<_> = (RAIL..=LAST).map(|id| (id, d.quick(id))).collect();
        let mounted = |raised| {
            assert!(unsafe { IsChild(d.hwnd, trigger) }.as_bool());
            for &(id, h) in &tools {
                assert!(!h.is_invalid() && d.quick(id) == h);
                assert_eq!(unsafe { IsChild(d.hwnd, h) }.as_bool(), raised);
                assert_eq!(unsafe { IsChild(d.child(QUICK), h) }.as_bool(), raised);
            }
        };
        mounted(false);
        assert_eq!(read(trigger), "快速样式");
        let next = |hwnd| unsafe { GetNextDlgTabItem(d.hwnd, Some(hwnd), false) }.unwrap();
        assert_eq!(next(d.child(RESET)), trigger);
        assert_eq!(next(trigger), d.child(SAVE));
        capture(&d, "quick-closed")?;
        click(&d, TRIGGER);
        let p = &d.palette;
        assert!(p.open() && p.lifted.get());
        mounted(true);
        step(&d, 52_000)?;
        capture(&d, "quick-pill")?;
        step(&d, 40_000)?;
        capture(&d, "quick-grow")?;
        let moving = p.motion.get().unfold;
        assert!(moving.value() > 0.3 && moving.value() < 0.9 && moving.velocity() > 0.);
        click(&d, TRIGGER);
        assert_eq!(moving.value(), p.motion.get().unfold.value());
        assert_eq!(moving.velocity(), p.motion.get().unfold.velocity());
        step(&d, 65_000)?;
        assert!(p.motion.get().unfold.velocity() < 0.);
        mounted(true);
        click(&d, TRIGGER);
        step(&d, 700_000)?;
        assert!(!p.motion.get().moving());
        // Real input routing must match the composited scene.
        let g = d.geometry();
        for (id, r) in [
            (TRIGGER, g.button),
            (RAIL, g.rail.unwrap()),
            (SWATCH, g.swatches[0]),
        ] {
            let p = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let at = POINT {
                x: g.host.left + p.x,
                y: g.host.top + p.y,
            };
            unsafe {
                assert_eq!(
                    ChildWindowFromPointEx(d.hwnd, at, CWP_SKIPINVISIBLE),
                    d.child(QUICK)
                );
                assert_eq!(
                    ChildWindowFromPointEx(d.child(QUICK), p, CWP_SKIPINVISIBLE),
                    d.quick(id)
                );
            }
        }
        capture(&d, "quick-light")?;
        assert_eq!(send(trigger, BM_GETCHECK, 0, 0), 1);
        assert_eq!(send(d.quick(SWATCH), BM_GETCHECK, 0, 0), 1);
        assert_eq!(unsafe { GetFocus() }, trigger);
        key(&d, VK_TAB)?;
        assert_eq!(unsafe { GetFocus() }, d.quick(SWATCH));
        key(&d, VK_RIGHT)?;
        assert_eq!(
            d.palette_style(),
            RECIPES[1].apply(w.panel(id).unwrap().style)
        );
        step(&d, 57_000)?;
        capture(&d, "quick-flip")?;
        key(&d, VK_TAB)?;
        assert_eq!(unsafe { GetFocus() }, rail);
        key(&d, VK_HOME)?;
        key(&d, VK_PRIOR)?;
        key(&d, VK_UP)?;
        assert_eq!(send(rail, GET_POS, 0, 0), 11);
        assert_eq!(d.palette_style().transparency, 11);
        step(&d, 0)?;
        let before = d.palette.presented.get().rail.unwrap();
        let drag = stroke(rail);
        drag(WM_LBUTTONDOWN, 0);
        drag(WM_MOUSEMOVE, 40);
        assert_eq!(d.palette_style().transparency, 51);
        step(&d, 45_000)?;
        let after = d.palette.presented.get().rail.unwrap();
        println!(
            "quick 11 -> 51: {:?}, {:?}, channel {:?}",
            before.thumb, after.thumb, after.channel
        );
        assert!(after.thumb.left > before.thumb.left);
        assert!(
            (after.pos(after.area.left + (after.thumb.left + after.thumb.right) / 2) - 51).abs()
                <= 1
        );
        capture(&d, "quick-slide")?;
        drag(WM_LBUTTONUP, 40);
        assert!(p.drag.get().is_none());
        let drag = stroke(rail);
        drag(WM_LBUTTONDOWN, 0);
        drag(WM_MOUSEMOVE, -1);
        assert_eq!(d.palette_style().transparency, 50);
        send(rail, WM_CANCELMODE, 0, 0);
        assert!(p.drag.get().is_none() && unsafe { GetCapture() } != rail);
        key(&d, VK_ESCAPE)?;
        assert_eq!(unsafe { GetFocus() }, trigger);
        assert!(!p.open() && d.answer.get().is_none());
        assert!(!d.palette_key(trigger, VK_TAB, false)?);
        assert!(!p.lifted.get());
        mounted(false);
        assert_eq!(next(d.child(RESET)), trigger);
        assert_eq!(next(trigger), d.child(SAVE));
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        assert_eq!(read(d.child(ALPHA)), "50");
        send(trigger, BM_CLICK, 0, 0);
        step(&d, 700_000)?;
        assert!(p.open());
        mounted(true);
        let g = d.geometry();
        let r = g.swatches[1];
        pointer(&d, SWATCH + 1, WM_LBUTTONDOWN, 20, 20);
        let s = g.swatches[2];
        send(
            d.quick(SWATCH + 1),
            WM_MOUSEMOVE,
            1,
            coords(s.left - r.left + 20, s.top - r.top + 20),
        );
        send(d.quick(SWATCH + 1), WM_LBUTTONUP, 0, 0);
        step(&d, 600_000)?;
        assert_eq!(
            d.palette_style(),
            RECIPES[2].apply(w.panel(id).unwrap().style)
        );
        assert_eq!(read(d.child(ACCENT)), "#AB9AFF");
        // Use the native destination, not a rounded 30% of the surrounding
        // channel (the OS can inset its draggable thumb at each end).
        let track = d.child(ALPHA + TRACK);
        let current = send(track, GET_POS, 0, 0);
        let thumb_at = |n| {
            send(track, TBM_SETPOS, 1, n);
            let r = Rail::read(track, RECT::default()).thumb;
            coords((r.left + r.right) / 2, (r.top + r.bottom) / 2)
        };
        let target = thumb_at(52);
        let start = thumb_at(current);
        send(track, WM_LBUTTONDOWN, 1, start);
        send(track, WM_MOUSEMOVE, 1, target);
        send(track, WM_LBUTTONUP, 0, target);
        step(&d, 600_000)?;
        assert_eq!(read(d.child(ALPHA)), "52");
        assert_eq!(send(d.child(ALPHA + TRACK), GET_POS, 0, 0), 52);
        capture(&d, "quick-dark")?;
        unsafe {
            SetFocus(Some(d.child(ALPHA))).map_err(error)?;
        }
        assert!(!p.open());
        step(&d, 700_000)?;
        write(d.child(ALPHA), "68")?;
        send(d.child(SAVE), BM_CLICK, 0, 0);
        let mut calls = 0;
        let saved = d
            .run(owner, &mut |ws| {
                calls += 1;
                assert_eq!(ws.panel(id).unwrap().style.transparency, 68);
                Ok(())
            })?
            .ok_or("未保存样式")?;
        assert_eq!(calls, 1);
        assert!(saved.panel(id).unwrap().style.dark);
        assert_eq!(original, w);
        Ok(())
    })
}

#[test]
fn reduced_and_cancel() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        w.convert(id, Layout::Dock)?;
        let p = w.panel_mut(id).unwrap();
        p.locked = true;
        p.style.edge = Edge::Top;
        p.style.zoom = 52;
        p.style.duration_ms = 0;
        let original = w.clone();
        let d = open(owner, &w, id, true)?;
        manual(&d, true);
        click(&d, TRIGGER);
        click(&d, LAST);
        assert!(d.palette.open());
        assert!(!d.palette.motion.get().moving());
        let mut expected = w.clone();
        expected.panel_mut(id).unwrap().style = RECIPES[3].apply(w.panel(id).unwrap().style);
        assert_eq!(*d.current(), expected);
        capture(&d, "quick-compact")?;
        key(&d, VK_ESCAPE)?;
        assert!(!d.palette.lifted.get());
        d.look.borrow_mut().contrast = true;
        click(&d, TRIGGER);
        click(&d, SWATCH + 2);
        assert!(d.palette.open());
        assert!(!d.palette.motion.get().moving());
        capture(&d, "quick-contrast")?;
        let mut calls = 0;
        post(d.quick(SWATCH + 2), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        post(d.quick(TRIGGER), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        post(d.hwnd, WM_CLOSE, 0, 0)?;
        assert!(
            d.run(owner, &mut |_| {
                calls += 1;
                Ok(())
            })?
            .is_none()
        );
        assert_eq!(calls, 1);
        assert_eq!(original, w);
        drop(d);
        w.panel_mut(id).unwrap().style.duration_ms = 200;
        let d = open(owner, &w, id, true)?;
        manual(&d, false);
        write(d.child(NAME), "")?;
        assert!(!unsafe { IsWindowVisible(d.child(QUICK)) }.as_bool());
        write(d.child(NAME), "模板")?;
        click(&d, TRIGGER);
        click(&d, SWATCH + 1);
        assert!(d.palette.open() && !d.palette.motion.get().moving());
        let e = d.run(owner, &mut |_| Err("预览回退".into())).unwrap_err();
        assert!(e.contains("预览回退"));
        assert!(w.panel(id).unwrap().style.tint != RECIPES[1].tint);
        Ok(())
    })
}

#[test]
fn palette_live_clock() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        d.motion.test_clock(true, false);
        d.palette.enabled.set(true);
        d.look.borrow_mut().contrast = false;
        click(&d, TRIGGER);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut changes = 0;
        // Dispatch only messages for this dialog and its children. Exercise
        // the production frame clock rather than the PNG sampler's clock.
        while d.palette.motion.get().moving() && Instant::now() < deadline {
            let mut msg = MSG::default();
            if unsafe { PeekMessageW(&mut msg, Some(d.hwnd), 0, 0, PM_REMOVE) }.as_bool() {
                let before = d.palette.motion.get().unfold.value();
                unsafe {
                    DispatchMessageW(&msg);
                }
                changes += usize::from(d.palette.motion.get().unfold.value() != before);
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(d.palette.motion.get().unfold.value(), 1.);
        assert!(changes > 0);
        manual(&d, true);
        let r = d.geometry().host;
        let mut out = Dib::new(r.right - r.left, r.bottom - r.top)?;
        let mut times = [0u128; 120];
        for (i, measurement) in times.iter_mut().enumerate() {
            d.set_transparency(i as i32 % 101)?;
            step(&d, 8333)?;
            let start = Instant::now();
            send(
                d.child(QUICK),
                WM_PRINTCLIENT,
                out.dc.0 as _,
                PRF_CLIENT as _,
            );
            let _ = out.pixels();
            *measurement = start.elapsed().as_micros();
        }
        times.sort_unstable();
        println!(
            "clock changes={changes}; {}×{} WM_PRINTCLIENT 120 samples (µs): median={} p95={}",
            out.w, out.h, times[59], times[113]
        );
        send(d.hwnd, WM_LBUTTONDOWN, 1, coords(2, 2));
        assert!(!d.palette.open());
        step(&d, 1_000_000)?;
        click(&d, TRIGGER);
        step(&d, 700_000)?;
        stroke(d.quick(RAIL))(WM_LBUTTONDOWN, 0);
        let rail = d.quick(RAIL);
        assert_eq!(unsafe { GetCapture() }, rail);
        unsafe {
            DestroyWindow(owner).map_err(error)?;
        }
        assert_ne!(unsafe { GetCapture() }, rail);
        assert!(
            d.run(owner, &mut |_| Err("宿主销毁后不应预览".into()))?
                .is_none()
        );
        Ok(())
    })
}

#[test]
fn palette_frames() -> AppResult<()> {
    if std::env::var_os("ICON_LAYER_PALETTE_FRAMES").is_none() {
        return Ok(());
    }
    isolated(|owner| {
        let design = crate::check::motion_design()?;
        let (w, id) = fixture()?;
        let d = open_with(owner, &w, id, false, design)?;
        pointer_sequence(&d);
        let mut drag = None;
        for i in 0..360 {
            match i {
                12 | 24 | 33 | 315 => click(&d, TRIGGER),
                85 => click(&d, SWATCH + 1),
                139 => {
                    drag = Some(stroke(d.quick(RAIL)));
                    drag.as_ref().unwrap()(WM_LBUTTONDOWN, 0);
                }
                140..=182 => drag.as_ref().unwrap()(WM_MOUSEMOVE, (i - 139) * 2),
                183..=205 => drag.as_ref().unwrap()(WM_MOUSEMOVE, 86 - 2 * (i - 182)),
                206 => drag.as_ref().unwrap()(WM_LBUTTONUP, 40),
                235 => click(&d, SWATCH + 2),
                _ => {}
            }
            step(&d, 8333)?;
            let expected = match i {
                85 | 139 => Some(10),
                182 => Some(96),
                183 => Some(94),
                206 => Some(50),
                235 => Some(22),
                _ => None,
            };
            if let Some(n) = expected {
                assert_eq!(d.palette_style().transparency, n);
                assert_eq!(send(d.quick(RAIL), GET_POS, 0, 0), n as isize);
            }
            capture(&d, &format!("palette-{i:03}"))?;
        }
        Ok(())
    })
}

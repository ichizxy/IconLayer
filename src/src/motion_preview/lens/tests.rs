use super::*;

#[test]
fn explicit_choice_only() -> AppResult<()> {
    let flag = OsString::from("--preview-wallpaper");
    assert!(requested(std::slice::from_ref(&flag))?);
    assert!(!permitted());
    assert!(!requested(&[])?);
    for other in [
        "--preview-motion",
        "--preview",
        "--restore",
        "--check",
        "--test-desktop",
        "--watch",
        "--preview-wallpaper",
    ] {
        let other = OsString::from(other);
        assert!(requested(&[flag.clone(), other.clone()]).is_err());
        assert!(requested(&[other, flag.clone()]).is_err());
    }
    Ok(())
}

fn light(phase: i32) -> Arc<Wallpaper> {
    let bounds = Rect {
        left: -768,
        top: -128,
        right: 768,
        bottom: 640,
    };
    let pixels = (0..192 * 96)
        .map(|i| {
            let x = i % 192;
            let y = i / 192;
            match ((x + y / 2 + phase) / 30) % 4 {
                0 => 0xff114676,
                1 => 0xff65d2c2,
                2 => 0xffea9183,
                _ => 0xff465abd,
            }
        })
        .collect();
    Arc::new(Wallpaper::new(bounds, 192, 96, pixels).unwrap())
}

#[test]
fn failed_watchdog_blocks_sampling_and_allows_reconnect() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (r, dpi) = fit(theme::rect(0, 0, 840, 640), 96, None);
        let window = Preview::create(r, dpi, true)?;
        let hwnd = window.hwnd;
        let mut lens = Lens::new(hwnd);
        let t = Instant::now();
        lens.region.set(Some(sample::layout(dpi).bounds));
        lens.receive(Some(light(0)), t);
        lens.receive(Some(light(20)), t);
        assert!(lens.changed.get().is_some());
        lens.connect(hwnd, 0, || panic!("sampling without a watchdog"));
        assert!(lens.enabled.get() && lens.missing.get());
        assert!(!lens.feed.active() && lens.frame.borrow().is_none());
        assert!(lens.changed.get().is_none());
        {
            let mut stage = window.stage.borrow_mut();
            if stage.canvas.contrast.is_none() {
                assert_eq!(
                    lens.project(&mut stage, POINT::default(), false)?,
                    State::Missing
                );
            }
        }

        let arm = || unsafe { SetTimer(Some(hwnd), WAIT, 2000, None) };
        // A successful timer must also be released if the worker cannot start.
        let timer = arm();
        assert_ne!(timer, 0);
        lens.connect(hwnd, timer, || {});
        assert!(lens.missing.get());
        assert!(unsafe { KillTimer(Some(hwnd), WAIT) }.is_err());

        let bounds = Rect {
            left: 0,
            top: 0,
            right: 64,
            bottom: 64,
        };
        let (feed, push) = crate::wallpaper::tests::synthetic(hwnd, bounds);
        lens.feed = feed;
        lens.connect(hwnd, arm(), || push(8, 8, vec![0xff263651; 64]));
        assert!(lens.feed.active() && !lens.missing.get());
        let frame = lens.feed.take(true).unwrap();
        lens.receive(frame, t);
        assert!(lens.frame.borrow().is_some() && lens.changed.get().is_none());
        lens.stop(hwnd);
        assert!(!lens.feed.active());
        assert!(unsafe { KillTimer(Some(hwnd), WAIT) }.is_err());
        Ok(())
    })
}

#[test]
fn only_motion_under_the_lens_wakes_the_preview() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (r, dpi) = fit(theme::rect(0, 0, 840, 640), 96, None);
        let window = Preview::create(r, dpi, true)?;
        let hwnd = window.hwnd;
        let bounds = Rect {
            left: -1024,
            top: 0,
            right: 1024,
            bottom: 768,
        };
        let (feed, push) = crate::wallpaper::tests::synthetic(hwnd, bounds);
        let mut lens = Lens::new(hwnd);
        lens.feed = feed;
        window.stage.borrow_mut().canvas.contrast = None;
        window.stage.borrow_mut().draw(false, 0)?;
        let project = |x, expected| -> AppResult<Vec<u32>> {
            let mut stage = window.stage.borrow_mut();
            let state = lens.project(&mut stage, POINT { x, y: 160 }, false)?;
            assert_eq!(state, expected);
            unsafe {
                let _ = ValidateRect(Some(hwnd), None);
            }
            lens.painted();
            Ok(stage.canvas.dib.pixels().to_vec())
        };
        let update = |left, right| -> AppResult<bool> {
            let pixels = (0..256 * 96)
                .map(|i| if i % 256 < 128 { left } else { right })
                .collect();
            push(256, 96, pixels);
            let mut msg = MSG::default();
            assert!(
                unsafe { PeekMessageW(&mut msg, Some(hwnd), READY, READY, PM_REMOVE) }.as_bool()
            );
            lens.message(&window, msg.message, msg.wParam, msg.lParam)?;
            Ok(unsafe { GetUpdateRect(hwnd, None, false) }.as_bool())
        };

        let (left, right) = (-896, 192);
        let (blue, red, green) = (0xff004fce, 0xffed3418, 0xff00cd70);
        project(left, State::Waiting)?;
        assert!(update(blue, blue)?);
        let first = project(left, State::Connected)?;
        assert!(!update(blue, red)?);
        assert!(lens.changed.get().is_none());
        // No intervening paint: a local change must still get a READY.
        assert!(update(green, red)?);
        assert!(project(left, State::Live)? != first);
        let stamp = lens.changed.get();
        assert!(!update(green, blue)?);
        assert_eq!(lens.changed.get(), stamp);
        // Drag onto the just-updated screen, without another delivery.
        assert!(project(right, State::Connected)? == first);
        assert!(!update(red, blue)?);
        assert!(update(red, green)?);
        assert!(project(right, State::Live)? != first);
        lens.stop(hwnd);
        Ok(())
    })
}

#[test]
fn private_window_tracks_light_and_releases_it_on_toggle() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (r, dpi) = fit(theme::rect(0, 0, 840, 640), 96, None);
        let window = Preview::create(r, dpi, true)?;
        let lens = window.lens.as_ref().unwrap();
        assert!(lens.output.borrow().is_some());
        assert!(!lens.feed.active());
        assert!(window.failure.borrow().is_none());
        let sample = |x, expected| -> AppResult<Vec<u32>> {
            let mut stage = window.stage.borrow_mut();
            let mut output = None;
            let at = POINT {
                x,
                y: -64 + window.rail.height(),
            };
            let state = lens.project(&mut stage, at, false)?;
            assert_eq!(state, expected);
            let dib = lens.compose(&window, &mut stage, &mut output, state)?;
            let blank = (dib.w * window.rail.height()) as usize;
            assert_eq!(dib.pixels()[blank], 0);
            Ok(dib.pixels()[blank..].to_vec())
        };
        if window.stage.borrow().canvas.contrast.is_none() {
            sample(-250, State::Waiting)?;
            let t = Instant::now();
            lens.receive(Some(light(0)), t);
            let first = sample(-250, State::Connected)?;
            assert!(first != sample(-61, State::Connected)?);
            lens.receive(Some(light(0)), t);
            assert!(first == sample(-250, State::Connected)?);
            lens.receive(Some(light(20)), t);
            assert!(first != sample(-250, State::Live)?);
            assert!(lens.expire(t + Duration::from_secs(3)));
            sample(-250, State::Connected)?;
            lens.receive(None, t);
            let fallback = sample(-250, State::Missing)?;
            lens.receive(Some(light(0)), t);
            unsafe {
                SendMessageW(
                    window.hwnd,
                    WM_KEYDOWN,
                    Some(WPARAM(VK_SPACE.0 as usize)),
                    None,
                );
            }
            assert!(lens.frame.borrow().is_none());
            assert!(fallback == sample(-250, State::Off)?);
            let p = LPARAM(372 | (24 << 16));
            unsafe {
                SendMessageW(window.hwnd, WM_LBUTTONDOWN, Some(WPARAM(1)), Some(p));
                SendMessageW(window.hwnd, WM_LBUTTONUP, None, Some(p));
            }
            assert!(lens.enabled.get());
            lens.receive(Some(light(10)), t);
            unsafe {
                SendMessageW(
                    window.hwnd,
                    WM_SIZE,
                    Some(WPARAM(SIZE_MINIMIZED as usize)),
                    None,
                );
            }
            assert!(lens.frame.borrow().is_none());
            {
                let mut stage = window.stage.borrow_mut();
                stage.canvas.contrast = Some(crate::render::Contrast {
                    window: 0xff000000,
                    text: 0xffffffff,
                    highlight: 0xff2255ff,
                    active_text: 0xffffffff,
                });
                stage.draw(false, 0)?;
                assert!(stage.canvas.wallpaper_bounds().is_none());
            }
            sample(-250, State::Contrast)?;
        } else {
            sample(-250, State::Contrast)?;
        }
        assert!(!lens.feed.active());
        assert!(window.failure.borrow().is_none());
        unsafe {
            SendMessageW(
                window.hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_ESCAPE.0 as usize)),
                None,
            );
            assert!(
                PeekMessageW(
                    &mut MSG::default(),
                    Some(window.hwnd),
                    WM_CLOSE,
                    WM_CLOSE,
                    PM_REMOVE
                )
                .as_bool()
            );
        }
        Ok(())
    })
}

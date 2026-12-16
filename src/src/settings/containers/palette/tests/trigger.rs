//! Run settings::containers::palette::tests::trigger:: with
//! ICON_LAYER_CONTAINERS_CAPTURE pointing to a new empty directory.
use super::{step as render, *};

fn center(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn bounds(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r).unwrap() };
    r
}

// Model capture: route to the same HWND even after it moves or the
// screen point leaves its client rect. Never move the system cursor.
fn at(d: &Dialog, msg: u32, screen: POINT) {
    let h = d.quick(TRIGGER);
    let pt = input::map(screen, None, Some(h));
    let held = msg != WM_LBUTTONUP && (msg == WM_LBUTTONDOWN || d.palette.drag.get().is_some());
    send(h, msg, held as usize, coords(pt.x, pt.y));
}

fn focus(h: HWND) {
    unsafe {
        let _ = SetFocus(Some(h));
        assert_eq!(GetFocus(), h);
    }
}

#[test]
fn reveal_reverse_and_tab() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        let p = &d.palette;
        let h = d.quick(TRIGGER);
        let original = bounds(h);
        let icon = center(original);
        let neighbours = || [RESET, SAVE, CANCEL].map(|id| bounds(d.child(id)));
        let fixed = neighbours();
        let stop = Design::Native.palette_style().detent;
        let axis = || p.motion.get().unfold;
        capture(&d, "trigger-00-idle")?;
        at(&d, WM_MOUSEMOVE, icon);
        render(&d, 70_000)?;
        assert!(axis().value() > 0. && axis().value() < stop);
        capture(&d, "trigger-01-stretch")?;
        render(&d, 650_000)?;
        assert!(p.wide() && !p.lifted() && !axis().active());
        assert_eq!(axis().value(), stop);
        assert_eq!(original.right, bounds(h).right);
        assert_eq!(neighbours(), fixed);
        assert!(bounds(h).left > fixed[0].right);
        assert!(p.backdrop.borrow().is_none());
        let text = POINT {
            x: (bounds(h).left + original.left) / 2,
            ..icon
        };
        let host = d.child(QUICK);
        let local = input::map(text, None, Some(host));
        assert_eq!(
            unsafe { ChildWindowFromPointEx(host, local, CWP_SKIPINVISIBLE) },
            h
        );
        at(&d, WM_MOUSEMOVE, text);
        render(&d, 2_000_000)?;
        assert_eq!(axis().value(), stop);
        assert!(!p.motion.get().moving());
        assert_eq!(send(h, BM_GETCHECK, 0, 0), 0);
        capture(&d, "trigger-02-held")?;
        send(h, WM_MOUSELEAVE, 0, 0);
        render(&d, 65_000)?;
        let back = axis();
        assert!(back.velocity() < 0.);
        capture(&d, "trigger-03-retreat")?;
        at(&d, WM_MOUSEMOVE, icon);
        assert_eq!(axis().velocity(), back.velocity());
        render(&d, 54_000)?;
        assert!(axis().velocity() > 0.);
        capture(&d, "trigger-04-return")?;
        render(&d, 650_000)?;
        at(&d, WM_LBUTTONDOWN, text);
        at(&d, WM_LBUTTONUP, text);
        assert!(p.open());
        assert_eq!(axis().value(), stop);
        render(&d, 53_000)?;
        capture(&d, "trigger-05-rise")?;
        key(&d, VK_ESCAPE)?;
        render(&d, 650_000)?;
        assert_eq!(bounds(h), original);
        focus(d.child(RESET));
        let tab = MSG {
            hwnd: d.child(RESET),
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB.0 as _),
            ..Default::default()
        };
        assert!(!d.key(&tab)?);
        assert!(unsafe { IsDialogMessageW(d.hwnd, &tab) }.as_bool());
        assert_eq!(unsafe { GetFocus() }, h);
        render(&d, 650_000)?;
        assert_eq!(axis().value(), stop);
        assert_eq!(
            unsafe { GetNextDlgTabItem(d.hwnd, Some(h), false) }.unwrap(),
            d.child(SAVE)
        );
        capture(&d, "trigger-06-tab")?;
        focus(d.child(SAVE));
        render(&d, 650_000)?;
        assert!(!p.wide());
        focus(h);
        key(&d, VK_SPACE)?;
        assert!(p.open());
        render(&d, 650_000)?;
        key(&d, VK_ESCAPE)?;
        render(&d, 650_000)?;
        at(&d, WM_LBUTTONDOWN, icon);
        at(&d, WM_LBUTTONUP, icon);
        render(&d, 53_000)?;
        assert!(p.open() && p.motion.get().legend.value() == 0.);
        capture(&d, "trigger-07-direct")?;
        key(&d, VK_ESCAPE)?;
        render(&d, 62_000)?;
        assert_eq!(p.motion.get().legend.value(), 0.);
        assert_eq!(*d.current(), w);
        Ok(())
    })
}

fn pull(d: &Dialog, start: POINT) {
    let px = |n| d.look.borrow().scale.px(n);
    at(d, WM_LBUTTONDOWN, start);
    at(
        d,
        WM_MOUSEMOVE,
        POINT {
            y: start.y - px(7),
            ..start
        },
    );
    assert!(!d.palette.open());
    at(
        d,
        WM_MOUSEMOVE,
        POINT {
            y: start.y - px(20),
            ..start
        },
    );
    assert!(d.palette.open());
    assert_eq!(unsafe { GetCapture() }, d.quick(TRIGGER));
}

#[test]
fn sweep_and_cancel() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        let h = d.quick(TRIGGER);
        let icon = center(bounds(h));
        let swatch = |i| center(bounds(d.quick(SWATCH + i)));
        let p = &d.palette;
        for abort in 0..7 {
            pull(&d, icon);
            render(&d, if abort == 0 { 45_000 } else { 680_000 })?;
            let to = swatch(2);
            at(&d, WM_MOUSEMOVE, to);
            match abort {
                0 => assert!((SWATCH..=LAST).all(|id| p.presented.get().bounds(id).is_none())),
                1 => at(&d, WM_LBUTTONUP, center(bounds(d.child(SAVE)))),
                2 => key(&d, VK_ESCAPE)?,
                3 => focus(d.child(RESET)),
                4 => {
                    send(h, WM_CANCELMODE, 0, 0);
                }
                5 => unsafe {
                    ReleaseCapture().map_err(error)?;
                },
                _ => {
                    send(d.hwnd, WM_ACTIVATE, WA_INACTIVE as _, 0);
                }
            }
            at(&d, WM_LBUTTONUP, to);
            render(&d, 680_000)?;
            assert!(!p.open() && !p.lifted() && p.drag.get().is_none());
            assert_ne!(unsafe { GetCapture() }, h);
            assert_eq!(*d.current(), w);
            assert!(!d.dirty.get() && d.answer.get().is_none());
        }
        capture(&d, "trigger-10-cancelled")?;
        // Pull from the word, not the icon, so lift changes the native
        // button origin. Cross two other recipes before releasing.
        at(&d, WM_MOUSEMOVE, icon);
        render(&d, 650_000)?;
        let word = center(bounds(h));
        assert!(word.x < icon.x - d.look.borrow().scale.px(30));
        pull(&d, word);
        render(&d, 54_000)?;
        capture(&d, "trigger-11-pull")?;
        render(&d, 650_000)?;
        for i in [3, 2, 1] {
            at(&d, WM_MOUSEMOVE, swatch(i));
            render(&d, 8333)?;
            assert_eq!(unsafe { GetCapture() }, h);
            assert!(p.presented.get().bounds(SWATCH + i).is_some());
            assert_eq!(*d.current(), w);
            assert!(!d.dirty.get());
            capture(&d, &format!("trigger-12-aim-{i}"))?;
        }
        key(&d, VK_RETURN)?;
        assert!(!d.dirty.get() && d.answer.get().is_none());
        at(&d, WM_LBUTTONUP, swatch(1));
        at(&d, WM_LBUTTONUP, swatch(3));
        render(&d, 650_000)?;
        assert!(d.dirty.get() && p.open() && p.drag.get().is_none());
        assert_ne!(unsafe { GetCapture() }, h);
        assert_eq!(
            d.palette_style(),
            RECIPES[1].apply(w.panel(id).unwrap().style)
        );
        capture(&d, "trigger-13-applied")?;
        post(d.child(CANCEL), BM_CLICK, 0, 0)?;
        let mut calls = 0;
        let cancelled = d.run(owner, &mut |candidate| {
            calls += 1;
            assert_eq!(candidate.panel(id).unwrap().style, d.palette_style());
            Ok(())
        })?;
        assert!(cancelled.is_none());
        assert_eq!(calls, 1);
        Ok(())
    })
}

#[test]
fn compact_contrast_and_stationary() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for (design, dpi) in [
            (Design::Native, 96),
            (Design::Native, 192),
            (Design::Night, 120),
            (Design::Native, 168),
        ] {
            // Keep the client near its 390 DIP lower bound. The generic
            // compact fixture can still have 84 DIP free at a reduced DPI.
            let work = rect(0, 0, 400 * dpi / 96, 460 * dpi / 96);
            let pos = Position::on(design, dpi as u32, work, POINT::default(), None)?;
            let d = Dialog::open(
                owner,
                pos,
                &w,
                id,
                vec![("first".into(), "主显示器".into())],
            )?;
            manual(&d, true);
            let h = d.quick(TRIGGER);
            let original = bounds(h);
            at(&d, WM_MOUSEMOVE, center(original));
            render(&d, 660_000)?;
            assert_eq!(bounds(h), original);
            assert!(!d.palette.wide());
            assert_eq!(read(h), "快速样式");
            assert!(original.left > bounds(d.child(RESET)).right);
            assert!(original.right < bounds(d.child(SAVE)).left);
            if design == Design::Native {
                capture(&d, &format!("trigger-20-narrow-{dpi}"))?;
            }
            click(&d, TRIGGER);
            assert!(d.palette.open());
        }
        for contrast in [true, false] {
            let d = open(owner, &w, id, false)?;
            manual(&d, contrast);
            d.look.borrow_mut().contrast = contrast;
            let h = d.quick(TRIGGER);
            focus(h);
            assert!(d.palette.wide() && !d.palette.motion.get().moving());
            capture(
                &d,
                if contrast {
                    "trigger-21-contrast"
                } else {
                    "trigger-22-still"
                },
            )?;
            pull(&d, center(bounds(h)));
            let to = center(bounds(d.quick(SWATCH + 2)));
            at(&d, WM_MOUSEMOVE, to);
            render(&d, 0)?;
            if contrast {
                capture(&d, "trigger-23-contrast-aim")?;
            }
            at(&d, WM_LBUTTONUP, to);
            assert_eq!(
                d.palette_style(),
                RECIPES[2].apply(w.panel(id).unwrap().style)
            );
            key(&d, VK_ESCAPE)?;
            assert!(!d.palette.lifted() && !d.palette.motion.get().moving());
        }
        Ok(())
    })
}

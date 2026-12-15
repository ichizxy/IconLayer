use super::*;
use windows::{
    Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible},
    core::Interface,
};

// Ask the standard provider, not the widget layout or a synthetic UIA tree.
pub(super) fn accessible(h: HWND) -> AppResult<RECT> {
    unsafe {
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(h, OBJID_CLIENT.0 as _, &IAccessible::IID, &mut raw)
            .map_err(error)?;
        assert!(!raw.is_null());
        let object = IAccessible::from_raw(raw);
        let (mut x, mut y, mut w, mut h) = (0, 0, 0, 0);
        object
            .accLocation(&mut x, &mut y, &mut w, &mut h, &0i32.into())
            .map_err(error)?;
        Ok(rect(x, y, x + w, y + h))
    }
}

fn check(d: &Dialog) -> AppResult<()> {
    let f = d.palette.presented.get();
    assert_eq!(f.face.id, QUICK);
    let origin = input::map(POINT::default(), Some(d.child(QUICK)), None);
    for id in TRIGGER..=LAST {
        let h = d.quick(id);
        let bounds = f.bounds(id);
        assert_eq!(
            unsafe { IsWindowVisible(h) }.as_bool(),
            bounds.is_some(),
            "id={id}"
        );
        assert_eq!(
            unsafe { IsWindowEnabled(h) }.as_bool(),
            bounds.is_some(),
            "id={id}"
        );
        if let Some(r) = bounds {
            assert_eq!(f.target(id).unwrap().id, id);
            let screen = rect(
                r.left + origin.x,
                r.top + origin.y,
                r.right + origin.x,
                r.bottom + origin.y,
            );
            let mut window = RECT::default();
            unsafe { GetWindowRect(h, &mut window) }.map_err(error)?;
            assert_eq!(window, screen, "HWND id={id}");
            assert_eq!(accessible(h)?, screen, "MSAA id={id}");
        }
    }
    Ok(())
}

#[test]
fn clipped_pixels_match_interaction() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        step(&d, 0)?;
        let mut f = d.palette.presented.get();
        // Move a visible key outside both the straight and rounded edges
        // of the actual 144 DPI entrance. Exercise CPU and GDI drawing.
        f.tools = true;
        f.trigger.reveal = 0.;
        let mut child = f.swatches[0];
        child.bounds = ui_core::Rect {
            left: -5,
            top: -3,
            right: 31,
            bottom: 38,
        };
        child.reveal = 1.;
        f.swatches[0] = child;
        let root = f.face.project();
        let projected = root.child(child);
        let clipped = f.bounds(SWATCH).unwrap();
        assert!(clipped.left > projected.node.bounds.left);
        let mut layer = Dib::new(80, 80)?;
        let mut out = Dib::new(80, 80)?;
        let mut b = theme::Canvas {
            image: &mut out,
            dpi: 144,
            colors: d.colors(),
        };
        b.fill(rect(0, 0, 80, 80), 0, 0);
        paint::composite(&mut b, &mut layer, &projected, |canvas| {
            canvas.fill(rect(0, 0, 80, 80), 0x91dbff, 0);
            unsafe {
                PatBlt(canvas.image.dc, 0, 0, 80, 12, WHITENESS)
                    .ok()
                    .map_err(error)?;
            }
            Ok(())
        })?;
        let pixels = out.pixels();
        let mut count = 0;
        for y in 0..80 {
            for x in 0..80 {
                let drawn = pixels[(y * 80 + x) as usize] & 0xffffff != 0;
                assert_eq!(drawn, f.hit(POINT { x, y }) == SWATCH, "at ({x}, {y})");
                count += usize::from(drawn);
            }
        }
        assert!(
            count > 0
                && count
                    < ((clipped.right - clipped.left) * (clipped.bottom - clipped.top)) as usize
        );
        Ok(())
    })
}

#[test]
fn keyboard_cue_changes_pixels_not_focus_or_hit_target() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for design in [Design::Deck, Design::Frost] {
            let d = open_with(owner, &w, id, false, design)?;
            manual(&d, false);
            keyboard_cues(&d, false);
            let scale = d.look.borrow().scale;
            if scale.side() {
                key(&d, VK_DOWN)?;
            } else {
                // Horizontal groups are navigated by the real dialog manager.
                let msg = MSG {
                    hwnd: unsafe { GetFocus() },
                    message: WM_KEYDOWN,
                    wParam: WPARAM(VK_RIGHT.0 as _),
                    ..Default::default()
                };
                assert!(unsafe { IsDialogMessageW(d.hwnd, &msg) }.as_bool());
            }
            assert_eq!(d.page.get(), APPEARANCE);
            let tab = d.widget(APPEARANCE).unwrap();
            let at = tab.area.middle();
            let target = d.child(tab.id);
            let mut client = RECT::default();
            unsafe { GetClientRect(d.hwnd, &mut client) }.map_err(error)?;
            let sample = |visible| -> AppResult<Vec<u32>> {
                keyboard_cues(&d, visible);
                assert_eq!(unsafe { GetFocus() }, target);
                let point = POINT { x: at.x, y: at.y };
                assert_eq!(
                    unsafe { ChildWindowFromPointEx(d.hwnd, point, CWP_SKIPINVISIBLE) },
                    target
                );
                let mut image = Dib::new(client.right, client.bottom)?;
                send(
                    d.hwnd,
                    WM_PRINT,
                    image.dc.0 as _,
                    (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as _,
                );
                Ok(image.pixels().to_vec())
            };
            let pointer = sample(false)?;
            let keys = sample(true)?;
            capture(&d, &format!("cue-{}-keyboard", design.id()))?;
            let mut changed = 0;
            for (i, (a, b)) in pointer.iter().zip(keys).enumerate() {
                if *a != b {
                    let x = i as i32 % client.right;
                    let y = i as i32 / client.right;
                    assert!(
                        tab.focus.contains(ui_core::Point { x, y }),
                        "outside focus: {x}, {y}"
                    );
                    changed += 1;
                }
            }
            assert!(changed > tab.area.right - tab.area.left);
            assert!(sample(false)? == pointer);
            capture(&d, &format!("cue-{}-pointer", design.id()))?;
            assert_eq!(*d.current(), w);
        }
        Ok(())
    })
}

#[test]
fn island_focus_clears_ring_and_caption() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for design in [Design::Frost, Design::Island] {
            for compact in [false, true] {
                let d = open_with(owner, &w, id, compact, design)?;
                manual(&d, false);
                d.look.borrow_mut().contrast = compact;
                click(&d, TRIGGER);
                key(&d, VK_TAB)?;
                // Synthetic keys bypass the system's last-input cue update.
                send(
                    d.hwnd,
                    WM_CHANGEUISTATE,
                    (UIS_CLEAR | (UISF_HIDEFOCUS << 16)) as _,
                    0,
                );
                for i in [1, 2] {
                    key(&d, VK_RIGHT)?;
                    let target = SWATCH + i;
                    assert_eq!(unsafe { GetFocus() }, d.quick(target));
                    let s = d.look.borrow().scale;
                    let name = format!("focus-{}-{}-{i}", design.id(), s.dpi);
                    capture(&d, &format!("{name}-key"))?;
                    pointer(&d, target, WM_MOUSEMOVE, 16, 16);
                    step(&d, 700_000)?;
                    capture(&d, &name)?;
                    let r = d.palette.presented.get().bounds(target).unwrap();
                    let g = d.geometry().host;
                    let mut img = Dib::new(g.right - g.left, g.bottom - g.top)?;
                    send(
                        d.child(QUICK),
                        WM_PRINTCLIENT,
                        img.dc.0 as _,
                        PRF_CLIENT as _,
                    );
                    // Scan the central strip, excluding the vertical strokes.
                    let x = (r.left + r.right) / 2;
                    let stride = img.w;
                    let pixels = img.pixels();
                    let row = |y| {
                        let mid = y * stride + x;
                        &pixels[(mid - s.px(16)) as usize..(mid + s.px(16)) as usize]
                    };
                    let paper = row(r.top + 1)[0] & 0xffffff;
                    let blank = |y| row(y).iter().all(|p| p & 0xffffff == paper);
                    assert!(!blank(r.top) && blank(r.top + 1), "{name}: top");
                    assert!(
                        blank(r.bottom - 2) && !blank(r.bottom - 1),
                        "{name}: bottom"
                    );
                    assert!(
                        (r.top + s.px(42)..r.top + s.px(46)).any(blank),
                        "{name}: gap"
                    );
                }
            }
        }
        Ok(())
    })
}

#[test]
fn reverse_with_a_visible_rail() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open_with(owner, &w, id, false, Design::Frost)?;
        manual(&d, true);
        click(&d, TRIGGER);
        step(&d, 700_000)?;
        let f = || d.palette.presented.get();
        let open = f().rail.unwrap();
        key(&d, VK_ESCAPE)?;
        step(&d, 9_000)?;
        let closing = f().rail.unwrap();
        assert_eq!(closing.channel, open.channel);
        assert_eq!(closing.thumb, open.thumb);
        assert!(!d.exposed(RAIL));
        key(&d, VK_RETURN)?;
        step(&d, 0)?;
        check(&d)?;
        assert!(d.exposed(RAIL));
        let reopening = f().rail.unwrap();
        assert_eq!(reopening.channel, open.channel);
        assert_eq!(reopening.thumb, open.thumb);
        Ok(())
    })
}

#[test]
fn native_projection() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for design in Design::ALL {
            let d = open_with(owner, &w, id, false, design)?;
            manual(&d, true);
            let trigger = d.quick(TRIGGER);
            let checked = |suffix: &str| -> AppResult<()> {
                check(&d)?;
                assert_eq!(trigger, d.quick(TRIGGER));
                if design == Design::Frost {
                    let f = d.palette.presented.get();
                    println!(
                        "Frost {suffix}: face={:?} radius={} trigger={:?} swatch={:?} rail={:?}",
                        f.face.bounds,
                        f.face.radius,
                        f.bounds(TRIGGER),
                        f.bounds(SWATCH),
                        f.bounds(RAIL)
                    );
                    capture(&d, &format!("scene-{suffix}"))?;
                }
                Ok(())
            };
            step(&d, 0)?;
            checked("00-circle")?;
            pointer(&d, TRIGGER, WM_MOUSEMOVE, 16, 16);
            step(&d, 72_000)?;
            checked("01-stretch")?;
            step(&d, 700_000)?;
            checked("02-pill")?;
            send(trigger, BM_CLICK, 0, 0);
            step(&d, 66_000)?;
            checked("03-opening")?;
            let before = d.palette.motion.get().unfold;
            assert!(before.active() && before.velocity() > 0.);
            let hidden = d.quick(SWATCH + 1);
            send(hidden, BM_CLICK, 0, 0);
            send(d.child(QUICK), WM_COMMAND, (SWATCH + 1) as _, hidden.0 as _);
            send(d.child(QUICK), WM_HSCROLL, 0, d.quick(RAIL).0 as _);
            assert!(d.palette_key(hidden, VK_RETURN, false)?);
            assert_eq!(*d.current(), w);
            assert_eq!(unsafe { GetFocus() }, trigger);
            key(&d, VK_ESCAPE)?;
            let axis = || d.palette.motion.get().unfold;
            assert_eq!(
                (before.value(), before.velocity()),
                (axis().value(), axis().velocity())
            );
            step(&d, 58_000)?;
            checked("04-reverse")?;
            let retreat = axis();
            assert!(retreat.velocity() < 0.);
            key(&d, VK_RETURN)?;
            assert_eq!(
                (retreat.value(), retreat.velocity()),
                (axis().value(), axis().velocity())
            );
            let mut partial = false;
            let mut moving_rail = false;
            for _ in 0..240 {
                step(&d, 1_000)?;
                let f = d.palette.presented.get();
                if !partial && (SWATCH..=LAST).any(|i| f.bounds(i).is_some()) {
                    assert!((SWATCH..=LAST).any(|i| f.bounds(i).is_none()));
                    checked("05-keys")?;
                    partial = true;
                }
                if f.bounds(RAIL).is_some() {
                    assert!(f.track.reveal < 1.);
                    checked("06-track")?;
                    moving_rail = true;
                    break;
                }
            }
            assert!(partial && moving_rail);
            step(&d, 700_000)?;
            checked("07-panel")?;
            key(&d, VK_TAB)?;
            assert_eq!(unsafe { GetFocus() }, d.quick(SWATCH));
            key(&d, VK_TAB)?;
            assert_eq!(unsafe { GetFocus() }, d.quick(RAIL));
            send(d.hwnd, WM_CANCELMODE, 0, 0);
            assert_eq!(unsafe { GetFocus() }, trigger);
            check(&d)?;
            step(&d, 80_000)?;
            checked("08-closing")?;
            step(&d, 700_000)?;
            checked("09-closed")?;
        }
        Ok(())
    })
}

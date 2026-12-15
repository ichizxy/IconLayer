//! Hit the HWND under the pointer, not a preselected recipe. Coordinates
//! here are in the host unless the message (wheel) requires screen pixels.
use super::*;
use windows::Win32::System::SystemServices::MK_CONTROL;

fn center(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn route(d: &Dialog, msg: u32, flags: usize, at: POINT) {
    let host = d.child(QUICK);
    let mut h = unsafe { GetCapture() };
    if h.is_invalid() {
        h = unsafe { ChildWindowFromPointEx(host, at, CWP_SKIPINVISIBLE) };
    }
    assert!(!h.is_invalid());
    let to = (msg != WM_MOUSEWHEEL).then_some(h);
    let p = input::map(at, Some(host), to);
    send(h, msg, flags, coords(p.x, p.y));
}

fn tap(d: &Dialog, at: POINT) {
    route(d, WM_LBUTTONDOWN, 1, at);
    route(d, WM_LBUTTONUP, 0, at);
}

#[test]
fn lift_between_clock_and_paint() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open_with(owner, &w, id, false, Design::Frost)?;
        manual(&d, true);
        let p = &d.palette;
        let host = d.child(QUICK);
        let trigger = d.quick(TRIGGER);
        route(&d, WM_MOUSEMOVE, 0, center(d.geometry().button));
        step(&d, 0)?;
        let circle = scene::accessible(trigger)?;
        let t = p.now.get().unwrap() + Duration::from_millis(72);
        p.now.set(Some(t));
        d.palette_frame(t)?; // no UpdateWindow: the screen still shows the circle
        let incoming = p.motion.get().unfold;
        assert!(incoming.velocity() > 0.);
        assert_eq!(scene::accessible(trigger)?, circle);
        send(trigger, BM_CLICK, 0, 0);
        assert!(p.open());
        let outgoing = p.motion.get().unfold;
        assert_eq!(
            (incoming.value(), incoming.velocity()),
            (outgoing.value(), outgoing.velocity())
        );
        let g = d.geometry();
        let at = POINT {
            x: g.button.left - d.look.borrow().scale.px(14),
            y: center(g.button).y,
        };
        let lifted = scene::accessible(trigger)?;
        let print = Dib::new(g.host.right - g.host.left, g.host.bottom - g.host.top)?;
        send(host, WM_PRINTCLIENT, print.dc.0 as _, PRF_CLIENT as _);
        let printed = scene::accessible(trigger)?;
        let hit = p.presented.get().hit(at);
        tap(&d, at);
        println!(
            "at={at:?} circle={circle:?} lifted={lifted:?} printed={printed:?} hit={hit} open={}",
            p.open()
        );
        assert!(
            p.open(),
            "the unpainted extension must not toggle the palette"
        );
        assert_eq!((lifted, printed), (circle, circle));
        assert_eq!(hit, 0);
        assert_eq!(unsafe { GetFocus() }, trigger);
        step(&d, 0)?;
        let painted = scene::accessible(trigger)?;
        assert!(painted.left < circle.left);
        assert_eq!(p.presented.get().hit(at), TRIGGER);
        tap(&d, at);
        assert!(!p.open(), "the same edge is live after WM_PAINT");
        Ok(())
    })
}

#[test]
fn direct_open() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        click(&d, TRIGGER);
        step(&d, 53_000)?;
        let g = d.geometry();
        let at = POINT {
            x: center(g.swatches[2]).x,
            y: g.swatches[2].top + d.look.borrow().scale.px(21),
        };
        let mut window = RECT::default();
        unsafe { GetWindowRect(d.hwnd, &mut window) }.map_err(error)?;
        let pt = input::map(at, Some(d.child(QUICK)), None);
        println!(
            "53ms: window ({}, {})",
            pt.x - window.left,
            pt.y - window.top
        );
        capture(&d, "hit-53ms")?;
        let original = d.palette_style();
        tap(&d, at);
        assert_eq!(
            d.palette_style(),
            original,
            "the underlying form is still visible"
        );
        assert_eq!(unsafe { GetFocus() }, d.quick(TRIGGER));
        assert!(!d.dirty.get() && d.palette.open());
        // A clock wake and off-screen preview may precede WM_PAINT.
        let t = d.palette.now.get().unwrap() + Duration::from_millis(650);
        d.palette.now.set(Some(t));
        d.palette_frame(t)?;
        let img = Dib::new(g.host.right - g.host.left, g.host.bottom - g.host.top)?;
        send(
            d.child(QUICK),
            WM_PRINTCLIENT,
            img.dc.0 as _,
            PRF_CLIENT as _,
        );
        tap(&d, at);
        assert!(!d.dirty.get());
        step(&d, 0)?;
        capture(&d, "hit-ready")?;
        tap(&d, at);
        assert_eq!(d.palette_style(), RECIPES[2].apply(original));
        assert_eq!(unsafe { GetFocus() }, d.quick(SWATCH + 2));
        key(&d, VK_ESCAPE)?;
        step(&d, 53_000)?;
        click(&d, TRIGGER);
        tap(&d, center(g.swatches[1]));
        assert_eq!(d.palette_style(), RECIPES[2].apply(original));
        // Keyboard and accessibility commands do not have pointer coordinates.
        key(&d, VK_RIGHT)?;
        assert_eq!(d.palette_style(), RECIPES[0].apply(original));
        send(d.quick(SWATCH + 1), BM_CLICK, 0, 0);
        assert_eq!(d.palette_style(), RECIPES[1].apply(original));
        Ok(())
    })
}

#[test]
fn immediate_targets() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        for (enabled, contrast, duration) in
            [(false, false, 200), (true, true, 200), (true, false, 0)]
        {
            w.panel_mut(id).unwrap().style.duration_ms = duration;
            let d = open_with(owner, &w, id, false, Design::Deck)?;
            manual(&d, enabled);
            d.look.borrow_mut().contrast = contrast;
            click(&d, TRIGGER);
            let g = d.geometry();
            let original = d.palette_style();
            tap(
                &d,
                POINT {
                    x: g.rail.unwrap().left - 2,
                    y: g.rail.unwrap().top + 2,
                },
            );
            assert_eq!(d.palette_style(), original);
            tap(&d, center(g.swatches[1]));
            assert_eq!(d.palette_style(), RECIPES[1].apply(original));
            route(&d, WM_MOUSEWHEEL, 120 << 16, center(g.rail.unwrap()));
            assert_eq!(d.palette_style().transparency, RECIPES[1].transparency + 1);
            assert!(!d.palette.motion.get().moving());
        }
        Ok(())
    })
}

#[test]
fn capsule_edges() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        manual(&d, true);
        route(&d, WM_MOUSEMOVE, 0, center(d.geometry().button));
        let p = &d.palette;
        assert!(p.wide());
        let icon = center(d.geometry().button);
        let future = POINT {
            x: d.look.borrow().scale.px(16),
            ..icon
        };
        tap(&d, future);
        assert!(!p.open() && p.drag.get().is_none());
        step(&d, 650_000)?;
        send(d.quick(TRIGGER), WM_MOUSELEAVE, 0, 0);
        step(&d, 110_000)?;
        assert!(p.wide() && p.presented.get().bounds(TRIGGER).unwrap().left > future.x);
        route(&d, WM_MOUSEMOVE, 0, future);
        assert_eq!(p.motion.get().unfold.target(), 0.);
        route(&d, WM_LBUTTONDOWN, 1, icon);
        route(&d, WM_LBUTTONUP, 0, future);
        assert!(!p.open());
        tap(&d, icon);
        assert!(p.open());
        Ok(())
    })
}

#[test]
fn moving_edge_and_clipped_corner() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open_with(owner, &w, id, false, Design::Frost)?;
        manual(&d, true);
        route(&d, WM_MOUSEMOVE, 0, center(d.geometry().button));
        step(&d, 65_000)?;
        let f = d.palette.presented.get();
        let r = f.bounds(TRIGGER).unwrap();
        assert!(d.palette.motion.get().unfold.active());
        assert!(r.left > 0 && r.left < d.geometry().button.left);
        let edge = POINT {
            x: r.left,
            y: center(r).y,
        };
        tap(&d, POINT { y: r.top, ..edge });
        tap(
            &d,
            POINT {
                x: edge.x - 1,
                ..edge
            },
        );
        assert!(!d.palette.open() && d.palette.drag.get().is_none());
        tap(&d, edge);
        assert!(d.palette.open());
        key(&d, VK_TAB)?;
        assert_eq!(unsafe { GetFocus() }, d.quick(SWATCH));
        assert!(d.exposed(SWATCH));
        key(&d, VK_ESCAPE)?;
        assert_eq!(unsafe { GetFocus() }, d.quick(TRIGGER));
        Ok(())
    })
}

#[test]
fn staggered_sweep() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for design in Design::ALL {
            let d = open_with(owner, &w, id, false, design)?;
            manual(&d, true);
            click(&d, TRIGGER);
            let g = d.geometry();
            let mut keys = [None; 4];
            for _ in 0..300 {
                step(&d, 1000)?;
                keys = std::array::from_fn(|i| d.palette.presented.get().bounds(SWATCH + i as i32));
                if keys.iter().any(Option::is_some) {
                    break;
                }
            }
            let i = keys.iter().rposition(Option::is_some).unwrap();
            let j = keys.iter().rposition(Option::is_none).unwrap();
            let r = keys[i].unwrap();
            let mut at = center(r);
            if design == Design::Island {
                // The projected label is still below its final destination.
                at.y = r.bottom - 2;
                assert!(!input::contains(g.swatches[i], at));
            }
            let target = center(g.swatches[j]);
            let expected = RECIPES[i].apply(d.palette_style());
            route(&d, WM_LBUTTONDOWN, 1, at);
            assert_eq!(unsafe { GetCapture() }, d.quick(SWATCH + i as i32));
            route(&d, WM_MOUSEMOVE, 1, target);
            assert_eq!(d.palette_style(), expected);
            step(&d, 650_000)?;
            route(&d, WM_MOUSEMOVE, 1, target);
            route(&d, WM_LBUTTONUP, 0, target);
            assert_eq!(d.palette_style(), RECIPES[j].apply(expected));
        }
        Ok(())
    })
}

#[test]
fn projected_rail() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        for design in Design::ALL {
            let d = open_with(owner, &w, id, false, design)?;
            manual(&d, true);
            click(&d, TRIGGER);
            let g = d.geometry();
            let p = &d.palette;
            let future = center(g.rail.unwrap());
            let ctrl = MK_CONTROL.0 as usize | 1;
            let initial = d.palette_style().transparency;
            route(&d, WM_MOUSEWHEEL, 60 << 16, future);
            route(&d, WM_LBUTTONDOWN, ctrl, future);
            assert!(p.drag.get().is_none() && unsafe { GetCapture() }.is_invalid());
            for _ in 0..300 {
                step(&d, 2000)?;
                if p.presented.get().bounds(RAIL).is_some() {
                    break;
                }
            }
            let rail = p.presented.get().rail.unwrap();
            let r = rail.area;
            let c = center(r);
            assert!(c.y > future.y);
            tap(
                &d,
                POINT {
                    y: r.top - 1,
                    ..future
                },
            );
            assert_eq!(d.palette_style().transparency, initial);
            if design == Design::Deck {
                for expected in [initial, initial + 1] {
                    route(&d, WM_MOUSEWHEEL, 60 << 16, c);
                    assert_eq!(d.palette_style().transparency, expected);
                }
            }
            let top = POINT { y: r.top + 2, ..c };
            route(&d, WM_LBUTTONDOWN, 1, top);
            assert_eq!(unsafe { GetCapture() }, d.quick(RAIL));
            assert_eq!(d.palette_style().transparency, 50);
            let right = POINT {
                x: r.right + 25,
                ..c
            };
            route(&d, WM_MOUSEMOVE, 1, right);
            assert_eq!(d.palette_style().transparency, 100);
            step(&d, 0)?;
            let end = p.presented.get().rail.unwrap();
            assert_eq!(
                end.pos(end.area.left + (end.thumb.left + end.thumb.right) / 2),
                100
            );
            let left = POINT {
                x: r.left - 25,
                ..c
            };
            route(&d, WM_MOUSEMOVE, 1, left);
            assert_eq!(d.palette_style().transparency, 0);
            step(&d, 0)?;
            let start = p.presented.get().rail.unwrap();
            assert_eq!(
                start.pos(start.area.left + (start.thumb.left + start.thumb.right) / 2),
                0
            );
            route(&d, WM_MOUSEMOVE, 1, top);
            route(&d, WM_LBUTTONUP, 0, top);
            assert_eq!(d.palette_style().transparency, 50);
        }
        Ok(())
    })
}

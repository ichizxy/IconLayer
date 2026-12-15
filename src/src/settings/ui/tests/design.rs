use super::*;
use crate::settings::Session;

const ISLAND: i32 = FIRST_DESIGN;
const DECK: i32 = ISLAND + 1;
const INDEX: i32 = ISLAND + 2;
const FROST: i32 = ISLAND + 3;
const LIQUID: i32 = ISLAND + 4;

#[test]
fn private_wallpaper_blur() -> AppResult<()> {
    private_session(|owner| unsafe {
        let root = crate::fixture::fresh_dir("settings-wallpaper")?;
        let session = || Session::fixture(root.clone());
        let show = |s: &Session, dpi, w, h| {
            let place = Placement::on(dpi, layout::rect(0, 0, w, h), None)?;
            open(owner, &s.current(), &[], place)
        };
        let s = session();
        assert!(!s.wallpaper_blur());
        let d = show(&s, 144, 1920, 1080)?;
        let h = |id| child(d.hwnd, id);
        let toggle = h(WALLPAPER_BLUR);
        let visible = || IsWindowVisible(toggle).as_bool();
        assert!(visible() && !checked(d.hwnd, WALLPAPER_BLUR));
        let mut name = [0; 64];
        let n = GetWindowTextW(toggle, &mut name);
        assert_eq!(
            String::from_utf16_lossy(&name[..n as usize]),
            "实时模糊壁纸"
        );
        assert_eq!(
            GetNextDlgTabItem(d.hwnd, Some(toggle), false).map_err(error)?,
            h(SAVE)
        );
        let _ = SetFocus(Some(h(PLAIN)));
        let tab = MSG {
            hwnd: GetFocus(),
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB.0 as _),
            ..Default::default()
        };
        assert!(IsDialogMessageW(d.hwnd, &tab).as_bool());
        assert_eq!(GetFocus(), toggle);
        capture(d.hwnd, "wallpaper-focus")?;
        d.motion.test_clock(true, true);
        send(toggle, WM_KEYDOWN, VK_SPACE.0 as _, 1);
        send(toggle, WM_KEYUP, VK_SPACE.0 as _, 1);
        assert!(checked(d.hwnd, WALLPAPER_BLUR));
        d.motion.test_elapsed(32);
        let position = d.motion.toggle(WALLPAPER_BLUR, true, true).value();
        assert!(position > 0. && position < 1.);
        d.motion.test_clock(false, true);
        capture(d.hwnd, "wallpaper-on")?;
        click(h(MENUS));
        assert!(!visible());
        click(h(ISLAND));
        click(h(FROST));
        assert!(!visible());
        click(h(APPEAR));
        for id in [ISLAND, DECK, INDEX, LIQUID] {
            click(h(id));
            assert!(!visible());
            assert_eq!(
                GetNextDlgTabItem(d.hwnd, Some(h(PLAIN)), false).map_err(error)?,
                h(SAVE)
            );
        }
        click(h(FROST));
        assert!(visible() && checked(d.hwnd, WALLPAPER_BLUR));
        assert!(!s.wallpaper_blur());
        assert!(!s.live_wallpaper());
        click(h(CANCEL));
        assert_eq!(d.run(owner)?, None);
        drop(d);
        assert!(!session().wallpaper_blur());

        for (dpi, w, h, name) in [(96, 380, 312, "compact"), (120, 665, 750, "sidebar")] {
            let s = session();
            let d = show(&s, dpi, w, h)?;
            let on = s.wallpaper_blur();
            let toggle = child(d.hwnd, WALLPAPER_BLUR);
            assert_eq!(checked(d.hwnd, WALLPAPER_BLUR), on);
            click(toggle);
            assert_eq!(checked(d.hwnd, WALLPAPER_BLUR), !on);
            capture(d.hwnd, &format!("wallpaper-{name}"))?;
            d.look.borrow_mut().contrast = true;
            capture(d.hwnd, &format!("wallpaper-{name}-system"))?;
            click(child(d.hwnd, SAVE));
            let next = d.run(owner)?.ok_or("missing wallpaper draft")?;
            assert_eq!(s.wallpaper_blur(), on);
            s.commit(next)?;
            assert_eq!(session().wallpaper_blur(), !on);
        }
        assert_eq!(session().current(), Preferences::default());

        // Save each design with blur still enabled, including those
        // that hide the switch. Reopen from disk between switches.
        session().commit(Preferences {
            wallpaper_blur: true,
            ..Default::default()
        })?;
        for (i, design) in Design::ALL.into_iter().enumerate() {
            let s = session();
            let d = show(&s, 96, 380, 312)?;
            click(child(d.hwnd, FIRST_DESIGN + i as i32));
            let toggle = child(d.hwnd, WALLPAPER_BLUR);
            assert_eq!(
                IsWindowVisible(toggle).as_bool(),
                design.capabilities().wallpaper_blur
            );
            assert!(checked(d.hwnd, WALLPAPER_BLUR));
            click(child(d.hwnd, SAVE));
            s.commit(d.run(owner)?.ok_or("missing design draft")?)?;
            let saved = session();
            assert_eq!(saved.current().design, design);
            assert!(saved.wallpaper_blur());
            assert!(!saved.live_wallpaper());
        }
        Ok(())
    })
}

#[test]
fn private_designs() -> AppResult<()> {
    private_session(|owner| {
        let root = crate::fixture::fresh_dir("settings-design")?;
        let session = || Session::fixture(root.clone());
        let show = |p: &Preferences| {
            open(
                owner,
                p,
                &fixture(),
                Placement::on(144, layout::rect(0, 0, 1920, 1080), None)?,
            )
        };
        let s = session();
        let d = show(&s.current())?;
        let h = |id| child(d.hwnd, id);
        let initial = d.look.borrow().layout;
        let picker = |id| native(initial.bounds(id));
        assert_eq!(d.look.borrow().design, Design::Frost);
        assert!(checked(d.hwnd, FROST));
        d.motion.test_clock(false, true);
        click(h(ISLAND));
        d.motion.test_clock(true, true);
        click(h(INDEX));
        let mark = || d.motion.indicator(ISLAND, picker(ISLAND));
        let start = mark();
        d.motion.test_elapsed(32);
        let travel = mark();
        assert!(travel.center > start.center);
        capture(d.hwnd, "design-in-flight")?;
        click(h(ISLAND));
        assert!((mark().center - travel.center).abs() <= 1.);
        d.motion.test_elapsed(500);
        assert_eq!(mark().center, start.center);
        click(h(INDEX));
        let l = d.look.borrow().layout;
        assert!(l.sidebar());
        let tab = |id| d.motion.side_indicator(id, native(l.bounds(id)));
        let left = tab(APPEAR);
        click(h(MENUS));
        d.motion.test_elapsed(32);
        let middle = tab(APPEAR);
        assert!(middle.center > left.center && tab(MENUS).center < left.center);
        capture(d.hwnd, "index-side-032")?;
        click(h(APPEAR));
        assert_eq!(middle.velocity, tab(APPEAR).velocity);
        d.motion.test_clock(false, true);
        click(h(DAY + 1));
        click(h(GLASS));
        click(h(DARK));
        send(h(POINTS), CB_SETCURSEL, 3, 0);
        d.command(POINTS, CBN_SELCHANGE)?;
        let draft = d.draft.borrow().clone();
        assert!(draft.label_font.points.is_some());
        click(h(MENUS));
        let tree = h(TREE);
        unsafe { SetWindowTextW(h(SEARCH), w!("小图")) }.map_err(error)?;
        let first = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as _, 0);
        let sub = send(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as _, first);
        assert_ne!(sub, 0);
        send(tree, TVM_SELECTITEM, TVGN_CARET as _, sub);
        send(tree, WM_KEYDOWN, VK_SPACE.0 as _, 0);
        send(tree, WM_KEYUP, VK_SPACE.0 as _, 0);
        let mut expected = draft;
        expected.hidden.insert((MenuScope::Desktop, "small".into()));
        for id in [DECK, FROST, LIQUID, ISLAND, INDEX] {
            click(h(id));
            expected.design = Design::ALL[(id - FIRST_DESIGN) as usize];
            assert_eq!(*d.draft.borrow(), expected);
            assert_eq!(s.current(), Preferences::default());
            assert_eq!(unsafe { GetFocus() }, h(id));
            assert!(checked(d.hwnd, id) && checked(d.hwnd, MENUS));
            assert_eq!(send(h(SEARCH), WM_GETTEXTLENGTH, 0, 0), 2);
            assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 2);
            assert_eq!(send(tree, TVM_GETNEXTITEM, TVGN_CARET as _, 0), sub);
            assert_eq!(
                send(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as _, first),
                sub
            );
            assert!(!d.motion.running());
        }
        capture(d.hwnd, "index-filtered")?;
        d.look.borrow_mut().contrast = true;
        click(h(DECK));
        assert!(checked(d.hwnd, DECK) && checked(d.hwnd, MENUS));
        capture(d.hwnd, "deck-system-controls")?;
        click(h(CANCEL));
        assert_eq!(d.run(owner)?, None);
        drop(d);
        assert_eq!(session().current(), Preferences::default());

        for id in [LIQUID, ISLAND, DECK, INDEX, FROST, LIQUID, ISLAND] {
            let s = session();
            let mut expected = s.current();
            let d = show(&expected)?;
            let prev = (FIRST_DESIGN..=LAST_DESIGN)
                .find(|&i| checked(d.hwnd, i))
                .unwrap();
            unsafe {
                let picker = GetNextDlgTabItem(d.hwnd, Some(GetFocus()), true).map_err(error)?;
                assert_eq!(picker, child(d.hwnd, prev));
                let _ = SetFocus(Some(picker));
                let msg = MSG {
                    hwnd: GetFocus(),
                    message: WM_KEYDOWN,
                    wParam: WPARAM(VK_RIGHT.0 as _),
                    ..Default::default()
                };
                assert!(IsDialogMessageW(d.hwnd, &msg).as_bool());
                assert_eq!(GetFocus(), child(d.hwnd, id));
            }
            assert!(checked(d.hwnd, id));
            expected.design = Design::ALL[(id - FIRST_DESIGN) as usize];
            click(child(d.hwnd, SAVE));
            let answer = d.run(owner)?.ok_or("missing saved design")?;
            assert_eq!(answer, expected);
            s.commit(answer)?;
            drop(d);
            assert_eq!(session().current(), expected);
        }
        println!(
            "{}: radio keyboard cycle, filtered selection, Cancel and Save/reopen",
            crate::fixture::evidence(&root)
        );
        Ok(())
    })
}

#[test]
fn private_design_layouts() -> AppResult<()> {
    // Compare the actual visible HWNDs, not just the requested DIP rectangles.
    // A design-dependent wallpaper switch must not move other controls.
    fn geometry(d: &Dialog) -> AppResult<Vec<(i32, HWND, RECT)>> {
        let hwnd = d.hwnd;
        let layout = d.look.borrow().layout;
        let mut origin = POINT::default();
        unsafe { ClientToScreen(hwnd, &mut origin) }
            .ok()
            .map_err(error)?;
        let mut rows = Vec::new();
        for id in controls().chain([frame::CLOSE]) {
            let h = child(hwnd, id);
            if unsafe { IsWindowVisible(h) }.as_bool() {
                let mut r = RECT::default();
                unsafe { GetWindowRect(h, &mut r) }.map_err(error)?;
                // This fixture has rows and no pending notices. Combos centre
                // their system-sized face within the requested field instead.
                if !matches!(id, frame::CLOSE | FAMILY | POINTS | SCOPE) {
                    let target = layout.bounds(id);
                    assert_eq!(
                        r,
                        layout::rect(
                            target.left + origin.x,
                            target.top + origin.y,
                            target.right + origin.x,
                            target.bottom + origin.y
                        ),
                        "control {id} at {} DPI",
                        layout.dpi
                    );
                }
                if id != WALLPAPER_BLUR {
                    rows.push((id, h, r));
                }
            }
        }
        Ok(rows)
    }

    private_session(|owner| {
        for (dpi, w, h) in [
            (96, 380, 312),
            (96, 1280, 960),
            (144, 1920, 1080),
            (120, 666, 750),
            (96, 532, 410),
            (144, 600, 590),
        ] {
            let p = Placement::on(dpi, layout::rect(0, 0, w, h), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), p)?;
            d.motion.test_clock(false, true);
            let ctrl = |id| child(d.hwnd, id);
            let choose = |design: Design| {
                let index = Design::ALL.iter().position(|&d| d == design).unwrap();
                click(ctrl(FIRST_DESIGN + index as i32));
                assert_eq!(d.look.borrow().design, design);
            };
            let appearance = geometry(&d)?;
            for design in Design::ALL {
                choose(design);
                let l = d.look.borrow().layout;
                assert_eq!(appearance, geometry(&d)?, "{design:?} appearance, {w}×{h}");
                if w == 380 {
                    let mut bounds = RECT::default();
                    unsafe { GetWindowRect(d.hwnd, &mut bounds) }.map_err(error)?;
                    let x = bounds.left + (l.at(MENUS).right + l.at(ISLAND).left) / 2;
                    let y = bounds.top + frame::HEADER / 2;
                    let at = (x as u16 as isize) | ((y as u16 as isize) << 16);
                    assert_eq!(send(d.hwnd, WM_NCHITTEST, 0, at), HTCAPTION as isize);
                }
                capture(d.hwnd, &format!("{}-{w}-{dpi}", design.id()))?;
            }
            choose(Design::Frost);
            click(ctrl(MENUS));
            let tree = ctrl(TREE);
            let root = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as _, 0);
            send(tree, TVM_EXPAND, TVE_EXPAND.0 as _, root);
            let sub = send(tree, TVM_GETNEXTITEM, TVGN_CHILD as _, root);
            assert_ne!(sub, 0);
            let menu = geometry(&d)?;
            let row_height = send(tree, TVM_GETITEMHEIGHT, 0, 0);
            for design in Design::ALL {
                choose(design);
                assert_eq!(menu, geometry(&d)?, "{design:?} menu, {w}×{h}");
                assert_eq!(send(tree, TVM_GETITEMHEIGHT, 0, 0), row_height);
                assert_eq!(
                    send(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as _, root),
                    sub
                );
                capture(d.hwnd, &format!("{}-menu-{w}-{dpi}", design.id()))?;
            }
            if w == 380 {
                click(ctrl(APPEAR));
                choose(Design::Liquid);
                d.look.borrow_mut().contrast = true;
                capture(d.hwnd, "liquid-compact-system")?;
            }
            click(ctrl(CANCEL));
            assert_eq!(d.run(owner)?, None);
        }
        Ok(())
    })
}

#[test]
fn design_alignment() {
    for w in [
        380, 400, 422, 435, 436, 480, 489, 490, 500, 511, 520, 531, 532, 556, 576, 599, 600, 672,
    ] {
        for h in 312..=632 {
            let l = Layout::fit(96, w, h, frame::HEADER);
            let r = |id| l.at(id);
            for id in FIRST_DESIGN..=LAST_DESIGN {
                assert!(r(id).right - r(id).left >= label(id).chars().count() as i32 * 14 + 10);
                if id > FIRST_DESIGN {
                    assert_eq!(r(id - 1).right, r(id).left);
                }
            }
            assert!(r(MENUS).right + 12 <= r(ISLAND).left);
            assert_eq!(l.sidebar(), w >= 532);
            assert_eq!(r(SCOPE).top, l.search().top);
            assert_eq!(r(SCOPE).left, l.list().left);
            assert_eq!(r(RESET).left + 8, l.list().left);
            assert_eq!(r(CANCEL).right, l.list().right);
            if !l.sidebar() {
                for id in [APPEAR, MENUS] {
                    let glyph = if w >= 436 { 24 } else { 0 };
                    let text = label(id).chars().count() as i32 * 15;
                    assert!(r(id).right - r(id).left >= text + glyph + 6);
                }
            }
            assert!(r(LAST_DESIGN).right <= w - 52);
            assert!(r(DAY).top >= frame::HEADER);
            if l.sidebar() {
                assert_eq!(r(APPEAR).bottom, r(MENUS).top);
                assert_eq!(r(APPEAR).left, r(MENUS).left);
                assert_eq!(r(APPEAR).right, r(MENUS).right);
                assert_eq!(r(DAY).left, r(FAMILY).left);
                assert_eq!(r(DEFAULT_BG).left, r(FAMILY).left);
                assert_eq!(r(SYSTEM).left, r(FAMILY).left);
                assert!(r(BADGES).bottom < r(CHECKS).top);
                assert!(r(CHECKS).bottom < r(SHOW_LABELS).top);
                assert!(r(MENUS).bottom < l.preview().top);
                assert!(r(SCOPE).right + 12 <= r(ISLAND).left);
                assert!(r(SCOPE).right - r(SCOPE).left >= 112);
                assert!(r(SCOPE).left > r(MENUS).right);
                assert!(r(DAY).left > r(MENUS).right);
            } else {
                assert_eq!(r(APPEAR).right, r(MENUS).left);
            }
            assert!(r(DAY).bottom - r(DAY).top >= 32, "{w}×{h}");
            assert!(r(DAY).bottom < r(DEFAULT_BG).top);
            assert!(r(GLASS).bottom < l.options().top);
            assert!(r(POINTS).bottom < r(PLAIN).top);
            assert!(r(GROUP).right < r(MOVE).left);
            assert!(r(SHOW_LABELS).right - r(SHOW_LABELS).left >= 144);
            let blur = r(WALLPAPER_BLUR);
            assert_eq!(blur.left + 8, l.left());
            assert!(blur.right - blur.left >= 152);
            assert!(blur.right + 10 <= r(SAVE).left);
            assert_eq!(blur.top, r(SAVE).top);
            assert!(l.size_title().right - l.size_title().left >= 56);
            for id in controls().filter(|&id| id != SCOPE) {
                let a = r(id);
                assert!(a.left >= 0 && a.top >= 0 && a.bottom <= l.h && a.right <= l.w);
                assert!(a.left < a.right && a.top < a.bottom);
            }
        }
    }
}

#[test]
fn private_borderless_session() -> AppResult<()> {
    private_session(|owner| unsafe {
        let screen = layout::rect(-1600, -90, 0, 960);
        for (i, dpi) in [96, 120, 144, 192].into_iter().enumerate() {
            let p = Placement::on(dpi, screen, None)?;
            let d = open(owner, &Preferences::default(), &fixture(), p)?;
            let button = child(d.hwnd, frame::CLOSE);
            let mut name = [0u16; 16];
            let n = GetWindowTextW(button, &mut name);
            assert_eq!(String::from_utf16_lossy(&name[..n as usize]), "关闭");
            assert_eq!(GetWindowLongW(d.hwnd, GWL_STYLE) as u32 & WS_CAPTION.0, 0);
            assert_eq!(
                GetNextDlgTabItem(d.hwnd, Some(child(d.hwnd, CANCEL)), false).map_err(error)?,
                button
            );
            for id in [ISLAND, INDEX, DECK, LIQUID, FROST] {
                click(child(d.hwnd, id));
                let l = d.look.borrow().layout;
                let mut full = RECT::default();
                let mut client = RECT::default();
                let mut close = RECT::default();
                GetWindowRect(d.hwnd, &mut full).map_err(error)?;
                GetClientRect(d.hwnd, &mut client).map_err(error)?;
                GetWindowRect(button, &mut close).map_err(error)?;
                assert_eq!(
                    (full.right - full.left, full.bottom - full.top),
                    (client.right, client.bottom)
                );
                assert_eq!(
                    (full.right - close.right, close.right - close.left),
                    (l.px(10), l.px(36))
                );
                let hit = |x: i32, y: i32| {
                    let p = (x as u16 as isize) | ((y as u16 as isize) << 16);
                    send(d.hwnd, WM_NCHITTEST, 0, p)
                };
                assert_eq!(
                    hit(full.left + l.px(5), full.top + l.px(17)),
                    HTCAPTION as isize
                );
                assert_eq!(hit(close.left + 1, close.top + 1), HTCLIENT as isize);
                assert_eq!(
                    hit(full.left + l.px(5), full.top + l.px(frame::HEADER)),
                    HTCLIENT as isize
                );
                let picker = l.scale(l.at(id));
                assert_eq!(
                    hit(full.left + picker.left + 2, full.top + picker.top + 2),
                    HTCLIENT as isize
                );
            }
            click(child(d.hwnd, LARGE));
            assert!(checked(d.hwnd, LARGE));
            d.look.borrow_mut().contrast = i == 3;
            let _ = SetFocus(Some(button));
            send(
                d.hwnd,
                WM_CHANGEUISTATE,
                (UIS_CLEAR | (UISF_HIDEFOCUS << 16)) as _,
                0,
            );
            capture(d.hwnd, &format!("frame-{dpi}"))?;
            match i {
                1 => {
                    send(button, WM_SYSKEYDOWN, VK_F4.0 as _, 1 << 29);
                    let mut msg = MSG::default();
                    while PeekMessageW(
                        &mut msg,
                        Some(d.hwnd),
                        WM_SYSCOMMAND,
                        WM_SYSCOMMAND,
                        PM_REMOVE,
                    )
                    .as_bool()
                    {
                        DispatchMessageW(&msg);
                    }
                }
                2 => {
                    send(button, WM_KEYDOWN, VK_SPACE.0 as _, 1);
                    send(button, WM_KEYUP, VK_SPACE.0 as _, 1);
                }
                _ => click(button),
            }
            assert_eq!(d.answer.get(), Some(false));
            assert_eq!(d.run(owner)?, None);
        }
        Ok(())
    })
}

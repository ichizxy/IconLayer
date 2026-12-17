//! All window traffic stays inside one private non-input desktop. Never
//! synthesize global input, open the preference store or enumerate user files.
use super::*;
use crate::{pixels::Dib, shelf::Placement};

pub(super) fn fixture() -> AppResult<(Workspace, PanelId)> {
    let mut w = Workspace::default();
    let id = w.create(
        Layout::Grid,
        "常用",
        Placement {
            screen: "first".into(),
            x: 64,
            y: 32,
            width: 420,
            height: 280,
        },
    )?;
    w.add_tab(id, "工作资料")?;
    Ok((w, id))
}

#[test]
fn exact_limits_and_sizing() -> AppResult<()> {
    for design in Design::ALL {
        limits_and_sizing(design)?;
    }
    Ok(())
}

fn limits_and_sizing(design: Design) -> AppResult<()> {
    let (mut w, id) = fixture()?;
    for dpi in [96, 120, 144, 192] {
        for (width, height) in [(420, 390), (590, 560), (620, 468), (820, 615), (1800, 1100)] {
            let pos = Position::on(
                design,
                dpi,
                rect(0, 0, width, height),
                POINT { x: 20, y: 20 },
                None,
            )?;
            let r = pos.window;
            assert!(r.left >= 0 && r.top >= 0 && r.right <= width && r.bottom <= height);
            let form = pos.scale.project();
            let widgets = form.widgets();
            for (i, a) in widgets.iter().enumerate() {
                let r = a.area;
                assert!(
                    r.left >= 0
                        && r.top >= 0
                        && r.right <= pos.scale.px(pos.scale.w)
                        && r.bottom <= pos.scale.px(pos.scale.h)
                );
                assert!(r.left < r.right && r.top < r.bottom);
                for b in &widgets[i + 1..] {
                    assert_ne!(a.id, b.id);
                    if a.page == b.page || a.page == 0 || b.page == 0 {
                        let s = b.area;
                        assert!(
                            r.right <= s.left
                                || r.bottom <= s.top
                                || r.left >= s.right
                                || r.top >= s.bottom,
                            "{a:?} {b:?}"
                        );
                    }
                }
                if let Kind::Edit(Field::Number(field)) = a.kind {
                    let (lo, hi) = field.limits();
                    for v in [lo, lo + 1, hi - 1, hi] {
                        a.input(&mut w, id, &v.to_string())?;
                        assert_eq!(field.get(w.panel(id).unwrap()), v);
                    }
                    for v in [lo - 1, hi + 1] {
                        assert!(a.input(&mut w, id, &v.to_string()).is_err());
                        assert_eq!(field.get(w.panel(id).unwrap()), hi);
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn capture(d: &Dialog, name: &str) -> AppResult<()> {
    let mut client = RECT::default();
    unsafe { GetClientRect(d.hwnd, &mut client) }.map_err(error)?;
    for c in d.look.borrow().form.widgets() {
        if !c.visible(d.page.get()) {
            continue;
        }
        assert!(
            c.area.bottom <= client.bottom && c.area.right <= client.right,
            "{name}: {c:?} {client:?}"
        );
    }
    let Some(dir) = std::env::var_os("ICON_LAYER_CONTAINERS_CAPTURE") else {
        return Ok(());
    };
    let mut r = RECT::default();
    unsafe { GetWindowRect(d.hwnd, &mut r) }.map_err(error)?;
    let mut buffer = Dib::new(r.right - r.left, r.bottom - r.top)?;
    send(
        d.hwnd,
        WM_PRINT,
        buffer.dc.0 as usize,
        (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND | PRF_NONCLIENT) as isize,
    );
    let out = std::fs::File::create_new(std::path::Path::new(&dir).join(format!("{name}.png")))
        .map_err(|e| e.to_string())?;
    buffer.image().write(out)?;
    println!("captured {name} {} × {}", buffer.w, buffer.h);
    Ok(())
}

pub(super) fn open(
    owner: HWND,
    w: &Workspace,
    id: PanelId,
    compact: bool,
) -> AppResult<Box<Dialog>> {
    open_with(owner, w, id, compact, Design::Native)
}

pub(super) fn open_with(
    owner: HWND,
    w: &Workspace,
    id: PanelId,
    compact: bool,
    design: Design,
) -> AppResult<Box<Dialog>> {
    let (dpi, work) = if compact {
        (96, rect(0, 0, 420, 392))
    } else {
        (144, rect(0, 0, 1600, 1060))
    };
    let d = Dialog::open(
        owner,
        Position::on(design, dpi, work, POINT { x: 0, y: 200 }, None)?,
        w,
        id,
        vec![
            ("first".into(), "主显示器    2560 × 1400".into()),
            ("second".into(), "显示器 2    1920 × 1080".into()),
        ],
    )?;
    if std::env::var_os("ICON_LAYER_CONTAINERS_CAPTURE").is_some() {
        d.motion.test_clock(false, true);
    }
    Ok(d)
}

#[test]
#[ignore = "real-time HWND diagnostics; see tools/Motion.md"]
fn measure_frost_motion() -> AppResult<()> {
    use crate::check::perf::motion;
    isolated(|owner| {
        let output = motion::fastest()?;
        let work = output.work;
        let anchor = POINT {
            x: (work.left + work.right) / 2,
            y: (work.top + work.bottom) / 2,
        };
        let pos = Position::on(Design::Day, output.dpi, work, anchor, None)?;
        let (w, id) = fixture()?;
        let d = Dialog::open(owner, pos, &w, id, vec![("first".into(), "样本".into())])?;
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        let track = d.child(ALPHA + TRACK);
        let mut r = RECT::default();
        unsafe {
            GetClientRect(track, &mut r).map_err(error)?;
            let _ = UpdateWindow(track);
        }
        let mut thumb = RECT::default();
        send(track, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as isize);
        let point = |x| (((thumb.top + thumb.bottom) / 2) << 16 | x) as isize;
        let start = point((thumb.left + thumb.right) / 2);
        let ends = [point(r.right * 4 / 5), point(r.right / 5)];
        output.observe(
            "opacity_track",
            d.hwnd,
            |i| {
                if i == 0 {
                    send(track, WM_LBUTTONDOWN, 1, start);
                }
                let end = ends[i % 2];
                send(track, WM_MOUSEMOVE, 1, end);
                if i + 1 == motion::STEPS {
                    send(track, WM_LBUTTONUP, 0, end);
                }
            },
            || d.motion.travel(ALPHA + TRACK),
            || d.motion.running(),
        )?;
        let value = send(track, GET_POS, 0, 0) as i32;
        assert_eq!(read(d.child(ALPHA)), value.to_string());
        assert_eq!(d.current().panel(id).unwrap().style.transparency, value);
        assert!(d.failure.borrow().is_none());
        Ok(())
    })
}

#[test]
fn private_motion() -> AppResult<()> {
    isolated(|owner| {
        let (w, panel) = fixture()?;
        let d = open(owner, &w, panel, false)?;
        d.look.borrow_mut().contrast = false;
        d.motion.test_clock(true, true);
        let h = |id| d.child(id);
        let click = |id| {
            send(h(id), BM_CLICK, 0, 0);
        };
        let step = |id, key: VIRTUAL_KEY| {
            d.key(&MSG {
                hwnd: h(id),
                message: WM_KEYDOWN,
                wParam: WPARAM(key.0 as _),
                ..Default::default()
            })
        };
        unsafe {
            SetFocus(Some(h(WIDTH))).map_err(error)?;
            ValidateRect(Some(d.hwnd), None).ok().map_err(error)?;
        }
        assert!(step(WIDTH, VK_UP)?);
        assert_eq!(d.current().panel(panel).unwrap().placement.width, 421);
        d.motion.test_elapsed(28);
        let impulse = d.motion.impulse(WIDTH);
        assert!(impulse > 0.);
        let mut update = RECT::default();
        assert!(unsafe { GetUpdateRect(d.hwnd, Some(&mut update), false) }.as_bool());
        assert_eq!(update, native(d.widget(WIDTH).unwrap().focus));
        unsafe { UpdateWindow(d.hwnd).ok().map_err(error)? };
        capture(&d, "number-028")?;
        assert!(step(WIDTH, VK_DOWN)?);
        assert_eq!(d.motion.impulse(WIDTH), impulse);
        d.motion.test_elapsed(500);
        assert_eq!(d.motion.impulse(WIDTH), 0.);
        click(PAGE + 1);
        d.motion.test_elapsed(500);
        let slider = h(ALPHA + TRACK);
        let thumb = || {
            let mut thumb = RECT::default();
            send(slider, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as isize);
            ((thumb.top + thumb.bottom) / 2) << 16 | ((thumb.left + thumb.right) / 2)
        };
        let mut client = RECT::default();
        unsafe { GetClientRect(slider, &mut client) }.map_err(error)?;
        let snapshot = || -> AppResult<Vec<u32>> {
            let mut dib = Dib::new(client.right, client.bottom)?;
            send(slider, WM_PRINT, dib.dc.0 as _, PRF_CLIENT as _);
            Ok(dib.pixels().to_vec())
        };
        let _ = snapshot()?;
        let start = thumb() as isize;
        send(slider, WM_LBUTTONDOWN, 1, start);
        let _ = snapshot()?;
        d.motion.test_elapsed(36);
        for dx in [20, 46, 12, 84] {
            send(slider, WM_MOUSEMOVE, 1, start + dx);
            let _ = snapshot()?;
            assert!(d.pending_track.get());
            assert!(!d.motion.travel(ALPHA + TRACK).0, "drag should not trail");
        }
        d.flush_track()?;
        assert!(!d.pending_track.get());
        let pos = send(slider, GET_POS, 0, 0);
        assert_eq!(
            d.current().panel(panel).unwrap().style.transparency,
            pos as i32
        );
        assert_eq!(read(h(ALPHA)), pos.to_string());
        let dragged = snapshot()?;
        assert!(d.motion.running());
        capture(&d, "drag-036")?;
        send(slider, WM_LBUTTONUP, 0, start + 84);
        let _ = snapshot()?;
        d.motion.test_elapsed(64);
        capture(&d, "recoil-064")?;
        d.motion.test_elapsed(500);
        let resting = snapshot()?;
        assert_ne!(resting, dragged);
        assert!(!d.motion.running());
        write(h(ALPHA), "77")?;
        let _ = snapshot()?;
        assert_eq!(send(slider, GET_POS, 0, 0), 77);
        assert!(d.motion.running());
        click(THEME + 1);
        click(MATERIAL + 2);
        d.motion.test_elapsed(60);
        capture(&d, "dark-slide-060")?;
        click(PAGE + 4);
        d.motion.test_elapsed(48);
        capture(&d, "dock-tabs-048")?;
        d.motion.test_clock(false, true);
        click(AUTO);
        assert!(!d.motion.running());
        assert!(d.current().panel(panel).unwrap().style.auto_collapse);
        capture(&d, "dark-reduced-000")?;
        Ok(())
    })
}

pub(super) fn post(h: HWND, msg: u32, w: usize, l: isize) -> AppResult<()> {
    unsafe { PostMessageW(Some(h), msg, WPARAM(w), LPARAM(l)) }.map_err(error)
}

fn scenarios(owner: HWND) -> AppResult<()> {
    let (w, id) = fixture()?;
    let original = w.clone();
    {
        let d = open(owner, &w, id, false)?;
        let click = |id| {
            send(d.child(id), BM_CLICK, 0, 0);
        };
        let panel = || d.current().panel(id).unwrap().clone();
        let enabled = |id| unsafe { IsWindowEnabled(d.child(id)).as_bool() };
        capture(&d, "layout-144")?;
        assert!(!enabled(EDGE));
        assert!(!panel().style.fit_content);
        click(SIZING + 1);
        assert!(panel().style.fit_content && enabled(WIDTH));
        assert_eq!(read(d.child(WIDTH + LABEL)), "最大宽度");
        click(SIZING);
        assert_eq!(read(d.child(HEIGHT + LABEL)), "高度");
        write(d.child(NAME), "设计 · 灵感")?;
        write(d.child(WIDTH), "512")?;
        write(d.child(Y), "-12")?;
        assert_eq!(panel().active_tab().name, "设计 · 灵感");
        assert_eq!(panel().tabs[0].name, "常用");
        assert_eq!(panel().placement.y, -12);
        send(d.child(SCREEN), CB_SETCURSEL, 1, 0);
        send(
            d.hwnd,
            WM_COMMAND,
            SCREEN as usize | ((CBN_SELENDOK as usize) << 16),
            d.child(SCREEN).0 as _,
        );
        assert_eq!(panel().placement.screen, "second");
        click(LOCK);
        assert!(panel().locked && !enabled(WIDTH) && !enabled(MODE + 2) && !enabled(SIZING + 1));
        send(d.hwnd, WM_COMMAND, (MODE + 2) as usize, 0);
        assert_eq!(panel().style.layout, Layout::Grid);
        click(LOCK);
        click(MODE + 1);
        assert_eq!(panel().style.layout, Layout::List);
        click(MODE + 2);
        assert_eq!(panel().style.layout, Layout::Dock);
        assert!(panel().style.fit_content);
        assert_eq!(read(d.child(HEIGHT + LABEL)), "最大高度");
        let wide = panel().placement;
        assert!(!enabled(Y) && enabled(X));
        click(MODE + 3);
        assert_eq!(panel().style.edge, Edge::Right);
        assert_eq!(send(d.child(EDGE + 4), BM_GETCHECK, 0, 0), 1);
        assert_eq!(panel().placement.height, wide.width);
        assert_eq!(panel().placement.width, wide.height);
        assert!(enabled(Y) && !enabled(X));
        click(EDGE + 3);
        assert_eq!(panel().placement.height, wide.width);
        capture(&d, "dock-vertical-144")?;
        click(EDGE + 1);
        assert_eq!(panel().placement, wide);
        assert_eq!(send(d.child(MODE + 2), BM_GETCHECK, 0, 0), 1);
        click(EDGE + 3);
        click(PAGE + 1);
        click(MATERIAL + 1);
        let track = d.child(ALPHA + TRACK);
        let mut thumb = RECT::default();
        send(track, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as isize);
        let start =
            (((thumb.top + thumb.bottom) / 2) << 16 | ((thumb.left + thumb.right) / 2)) as isize;
        send(track, WM_LBUTTONDOWN, 1, start);
        send(track, WM_MOUSEMOVE, 1, start + 36);
        send(track, WM_LBUTTONUP, 0, start + 36);
        assert!(panel().style.transparency > Style::new(Layout::Grid).transparency);
        for n in [0, 50, 100] {
            // The sample is the only part of the parent that needs repaint.
            unsafe {
                ValidateRect(Some(d.hwnd), None).ok().map_err(error)?;
            }
            send(track, TBM_SETPOS, 1, n);
            send(d.hwnd, WM_HSCROLL, 0, track.0 as _);
            let mut update = RECT::default();
            assert!(unsafe { GetUpdateRect(d.hwnd, Some(&mut update), false) }.as_bool());
            assert_eq!(Some(update), d.sample_area());
            assert_eq!(panel().style.transparency, n as i32);
            assert_eq!(read(d.child(ALPHA)), n.to_string());
        }
        write(d.child(ALPHA), "101")?;
        assert!(!enabled(SAVE));
        click(PAGE);
        assert_eq!(d.page.get(), PAGE + 1);
        assert_eq!(read(d.child(ALPHA)), "101");
        write(d.child(ALPHA), "50")?;
        assert!(enabled(SAVE));
        assert_eq!(send(d.child(ALPHA + TRACK), GET_POS, 0, 0), 50);
        click(TINT + 3);
        assert_eq!(panel().style.tint, 0xe8f6f2);
        capture(&d, "color-144")?;
        click(THEME + 1);
        write(d.child(ACCENT), "#DC719A")?;
        assert_eq!(panel().style.accent, 0xdc719a);
        capture(&d, "dark-144")?;
        click(RESET);
        assert_eq!(
            panel().style,
            Style {
                edge: Edge::Left,
                ..Style::new(Layout::Dock)
            }
        );
        assert_eq!(panel().placement.height, wide.width);
        click(THEME + 1);
        click(PAGE + 2);
        assert!(!enabled(HEAD_SIZE) && enabled(FONT));
        assert!(panel().style.hover_labels && !panel().style.labels);
        click(LABELS + 2);
        assert!(!enabled(FONT) && !panel().style.hover_labels && !panel().style.labels);
        click(LABELS + 1);
        assert!(enabled(FONT) && panel().style.hover_labels);
        click(HEADER + 2);
        click(LABELS);
        assert!(panel().style.labels && !panel().style.hover_labels);
        assert!(enabled(HEAD_SIZE) && enabled(FONT));
        write(d.child(FONT), "16")?;
        capture(&d, "icons-144")?;
        click(PAGE + 3);
        assert_eq!(read(d.child(LENS_LIFT)), "随主题");
        assert_eq!(read(d.child(HOVER)), "默认");
        write(d.child(LENS_RADIUS), "400")?;
        write(d.child(HOVER), "2000")?;
        capture(&d, "motion-144")?;
        click(PAGE + 4);
        assert!(!enabled(DELAY));
        click(AUTO);
        write(d.child(DELAY), "1279")?;
        click(COLLAPSED);
        capture(&d, "behavior-144")?;
        let dock = panel();
        click(PAGE);
        capture(&d, "dark-layout-144")?;
        click(MODE + 1);
        assert_eq!(panel().placement.width, 512);
        assert_eq!(panel().style, Style::new(Layout::List));
        click(MODE + 3);
        assert_eq!(panel(), dock);
        post(d.child(WIDTH), WM_KEYDOWN, VK_UP.0 as _, 0)?;
        post(d.child(WIDTH), WM_KEYDOWN, VK_RETURN.0 as _, 0)?;
        post(d.hwnd, WM_CLOSE, 0, 0)?;
        let mut previews = vec![];
        let accepted = d
            .run(owner, &mut |candidate| {
                previews.push(candidate.panel(id).unwrap().placement.width);
                Ok(())
            })?
            .ok_or("Enter 未确认")?;
        assert_eq!(previews, [dock.placement.width, dock.placement.width + 1]);
        assert_eq!(
            accepted.panel(id).unwrap().placement.width,
            dock.placement.width + 1
        );
        assert_eq!(w, original);
    }
    {
        let d = open(owner, &w, id, true)?;
        capture(&d, "compact-96")?;
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        write(d.child(ALPHA), "33")?;
        capture(&d, "compact-color-96")?;
        write(d.child(ACCENT), "#zz")?;
        capture(&d, "compact-error-96")?;
        assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
        post(d.child(ACCENT), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        post(d.hwnd, WM_CLOSE, 0, 0)?;
        let mut seen = 0;
        assert!(
            d.run(owner, &mut |candidate| {
                seen += 1;
                assert_eq!(candidate.panel(id).unwrap().style.transparency, 33);
                Ok(())
            })?
            .is_none()
        );
        assert_eq!(seen, 1);
        assert_eq!(w, original);
    }
    {
        let d = open(owner, &w, id, false)?;
        write(d.child(NAME), "取消")?;
        send(d.child(MODE + 3), BM_CLICK, 0, 0);
        assert_eq!(d.current().panel(id).unwrap().style.layout, Layout::Dock);
        send(d.child(CANCEL), BM_CLICK, 0, 0);
        assert!(
            d.run(owner, &mut |_| Err("不应预览已取消的编辑".into()))?
                .is_none()
        );
        assert_eq!(w, original);
    }
    {
        let d = open(owner, &w, id, false)?;
        write(d.child(NAME), "Esc 取消")?;
        unsafe { SetFocus(Some(d.child(PAGE))) }.map_err(error)?;
        post(d.child(PAGE), WM_KEYDOWN, VK_RIGHT.0 as _, 0)?;
        post(d.child(PAGE + 1), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        post(d.child(SAVE), BM_CLICK, 0, 0)?;
        assert!(d.run(owner, &mut |_| Ok(()))?.is_none());
        assert_eq!(d.page.get(), PAGE + 1);
    }
    {
        let d = open(owner, &w, id, false)?;
        write(d.child(NAME), "预览失败")?;
        send(d.child(SAVE), BM_CLICK, 0, 0);
        let e = d.run(owner, &mut |_| Err("隔离故障".into())).unwrap_err();
        assert!(e.contains("隔离故障"));
        assert_eq!(w, original);
    }
    Ok(())
}

pub(super) fn isolated(test: fn(HWND) -> AppResult<()>) -> AppResult<()> {
    crate::check::menus::process::private_test(|| unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WC_STATIC,
            None,
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .map_err(error)?;
        let result = test(owner);
        if IsWindow(Some(owner)).as_bool() {
            DestroyWindow(owner).map_err(error)?;
        }
        result
    })
}

#[test]
fn unfinished_edits_stay_native_until_corrected() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        for (page, field, partial, corrected) in [
            (PAGE, NAME, " ", "资料"),
            (PAGE, X, "-", "-237"),
            (PAGE + 1, ACCENT, "#0Ab", "#0Ab24C"),
        ] {
            d.sync_page(page)?;
            let old = d.current();
            write(d.child(field), partial)?;
            assert_eq!(d.current(), old);
            assert!(!unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
            d.command(SAVE, BN_CLICKED)?;
            assert_eq!(d.answer.get(), None);
            assert_eq!(read(d.child(field)), partial);
            write(d.child(field), corrected)?;
            assert_ne!(d.current(), old);
            assert!(unsafe { IsWindowEnabled(d.child(SAVE)) }.as_bool());
        }
        let draft = d.current();
        let p = draft.panel(id).unwrap();
        assert_eq!(p.active_tab().name, "资料");
        assert_eq!(p.placement.x, -237);
        assert_eq!(p.style.accent, 0x0ab24c);
        d.command(CANCEL, BN_CLICKED)?;
        assert!(
            d.run(owner, &mut |_| Err("取消后不应预览".into()))?
                .is_none()
        );
        assert_eq!((w, id), fixture()?);
        Ok(())
    })
}

#[test]
fn only_the_active_page_moves_with_the_dialog() -> AppResult<()> {
    isolated(|owner| unsafe {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, false)?;
        let name = d.child(NAME);
        let inactive = d.inactive;
        let slider = d.child(ALPHA + TRACK);
        assert!(!IsWindowVisible(inactive).as_bool());
        SetWindowPos(
            d.hwnd,
            None,
            107,
            83,
            0,
            0,
            SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
        )
        .map_err(error)?;
        for page in (PAGE..=LAST_PAGE).chain([PAGE]) {
            d.focus_page(page)?;
            assert_eq!(GetFocus(), d.child(page));
            for c in d.look.borrow().form.widgets() {
                let h = d.child(c.id);
                assert!(!h.is_invalid());
                // Hiding a child is not enough: it must leave the moving tree.
                assert_eq!(IsChild(d.hwnd, h).as_bool(), c.visible(page), "{c:?}");
                if c.page == page && c.kind != Kind::Screen {
                    let mut r = RECT::default();
                    GetWindowRect(h, &mut r).map_err(error)?;
                    let mut p = POINT {
                        x: r.left,
                        y: r.top,
                    };
                    ScreenToClient(d.hwnd, &mut p).ok().map_err(error)?;
                    assert_eq!(
                        rect(p.x, p.y, p.x + r.right - r.left, p.y + r.bottom - r.top),
                        native(c.area),
                        "{c:?}"
                    );
                }
            }
        }
        assert_eq!(
            GetNextDlgTabItem(d.hwnd, Some(d.child(PAGE)), false).unwrap(),
            name
        );
        assert_eq!(d.child(ALPHA + TRACK), slider);
        assert!(!d.dirty.get());
        drop(d);
        for h in [inactive, name, slider] {
            assert!(!IsWindow(Some(h)).as_bool());
        }
        Ok(())
    })
}

#[test]
fn caption_drag() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        let p = w.panel_mut(id).unwrap();
        p.style.dark = true;
        p.placement.screen = "second".into();
        p.placement.width = 555;
        p.placement.height = 216;
        let d = open(owner, &w, id, false)?;
        let edit = d.child(WIDTH);
        let draft = d.current();
        frame::tests::track(d.hwnd, &d.caption, &d.motion, edit, (435, 40), || {
            Ok(d.run(owner, &mut |_| Err("标题拖动不应触发预览".into()))?
                .is_none())
        })?;
        assert_eq!(d.current(), draft);
        assert_eq!(read(edit), "555");
        Ok(())
    })
}

#[test]
fn private_icon_shape() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let mut styles = IconStyles::default();
        styles.set_shape(IconScope::Global, Some(IconShape::Rounded));
        for compact in [false, true] {
            let d = open_with(owner, &w, id, compact, Design::Day)?;
            d.motion.test_clock(false, true);
            d.inherited.set(IconShape::Rounded);
            d.command(PAGE + 2, BN_CLICKED)?;
            let pick = |i| send(d.child(ICON_SHAPE + i), BM_CLICK, 0, 0);
            pick(2);
            assert_eq!(d.shape.get(), Some(IconShape::Circle));
            capture(
                &d,
                if compact {
                    "shape-small"
                } else {
                    "shape-large"
                },
            )?;
            crate::settings::crop::PROBE.set(Some(IDCANCEL.0));
            send(d.child(ADJUST), BM_CLICK, 0, 0);
            assert_eq!(d.crop.get(), None);
            pick(0);
            assert_eq!(d.shape.get(), None);
            post(d.child(ICON_SHAPE + 2), BM_CLICK, 0, 0)?;
            post(d.child(if compact { CANCEL } else { SAVE }), BM_CLICK, 0, 0)?;
            styles.set_shape(IconScope::Panel(id), None);
            let result = d.run_with_icons(owner, &mut styles, &mut |_| Ok(()))?;
            assert_eq!(result.is_some(), !compact);
            assert_eq!(
                styles.shape(IconScope::Panel(id), IconScope::Global),
                if compact {
                    IconShape::Rounded
                } else {
                    IconShape::Circle
                }
            );
        }
        Ok(())
    })
}

#[test]
fn tuning_native_endpoints_and_cancel() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open(owner, &w, id, true)?;
        let h = |key| d.child(key);
        let click = |key| {
            send(h(key), BM_CLICK, 0, 0);
        };
        let slide = |key, value| {
            let slider = h(key + TRACK);
            send(slider, TBM_SETPOS, 1, value);
            send(d.hwnd, WM_HSCROLL, 0, slider.0 as _);
            read(h(key))
        };
        click(PAGE + 3);
        assert!(!unsafe { IsWindowEnabled(h(LENS_RADIUS)) }.as_bool());
        click(PAGE);
        click(MODE + 2);
        click(PAGE + 3);
        assert_eq!(slide(LENS_RADIUS, 400), "400");
        assert_eq!(slide(LENS_RADIUS, 0), "随主题");
        assert_eq!(slide(LENS_LIFT, 0), "0");
        assert_eq!(slide(HOVER, 0), "0");
        assert_eq!(slide(HOVER, -1), "默认");
        unsafe { SetFocus(Some(h(LENS_RADIUS))) }.map_err(error)?;
        capture(&d, "tuning-motion")?;
        write(h(LENS_RADIUS), "0")?;
        unsafe { SetFocus(Some(h(LENS_LIFT))) }.map_err(error)?;
        assert_eq!(read(h(LENS_RADIUS)), "随主题");
        click(PAGE + 4);
        click(AUTO);
        assert_eq!(slide(DELAY, 60_000), "60000");
        assert_eq!(slide(WHEEL, 400), "400");
        assert_eq!(slide(EDGE_SPEED, 0), "0");
        assert_eq!(slide(SCROLL, -1), "默认");
        unsafe { SetFocus(Some(h(SCROLL))) }.map_err(error)?;
        capture(&d, "tuning-behavior")?;
        write(h(SCROLL), "2001")?;
        assert!(!unsafe { IsWindowEnabled(h(SAVE)) }.as_bool());
        assert_eq!(slide(SCROLL, 0), "0");
        assert!(unsafe { IsWindowEnabled(h(SAVE)) }.as_bool());
        click(RESET);
        assert_eq!(read(h(SCROLL)), "默认");
        assert_eq!(read(h(WHEEL)), "44");
        assert_eq!(read(h(EDGE_SPEED)), "4");
        post(h(SCROLL), WM_KEYDOWN, VK_UP.0 as _, 0)?;
        post(h(SCROLL), WM_KEYDOWN, VK_DOWN.0 as _, 0)?;
        post(h(SCROLL), WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        post(d.hwnd, WM_CLOSE, 0, 0)?;
        let mut seen = vec![];
        assert!(
            d.run(owner, &mut |preview| {
                seen.push(preview.panel(id).unwrap().style.scroll_ms);
                Ok(())
            })?
            .is_none()
        );
        assert_eq!(seen, [-1, 0, -1]);
        assert_eq!(w, fixture()?.0);
        Ok(())
    })
}

#[test]
fn interactive_sample_never_edits_or_takes_focus() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        w.convert(id, Layout::Dock)?;
        let d = Dialog::open(
            owner,
            Position::on(
                Design::Day,
                120,
                rect(0, 0, 500, 800),
                POINT::default(),
                None,
            )?,
            &w,
            id,
            vec![],
        )?;
        d.animate.set(false);
        d.motion.test_clock(false, true);
        d.sync_page(PAGE + 3)?;
        let area = d.sample_area().ok_or("缺少窄窗样片")?;
        let track = d.child(ZOOM + TRACK);
        unsafe { SetFocus(Some(track)) }.map_err(error)?;
        let snapshot = || -> AppResult<Vec<u32>> {
            let s = d.look.borrow().scale;
            let mut dib = Dib::new(s.px(s.w), s.px(s.h))?;
            send(d.hwnd, WM_PRINTCLIENT, dib.dc.0 as _, PRF_CLIENT as _);
            let stride = dib.w as usize;
            Ok(dib
                .pixels()
                .chunks_exact(stride)
                .take(area.bottom as usize)
                .skip(area.top as usize)
                .flat_map(|row| row[area.left as usize..area.right as usize].iter().copied())
                .collect())
        };
        let center = {
            let live = d.live.borrow();
            let slots = &live.frame().slots;
            slots[slots.len() / 2]
        };
        let mut at = POINT {
            x: area.left + center.icon.middle().x,
            y: area.top + center.icon.middle().y,
        };
        let packed = |p: POINT| ((p.y << 16) | (p.x & 0xffff)) as isize;
        let initial = snapshot()?;
        capture(&d, "sample-motion-120")?;
        send(d.hwnd, WM_MOUSEMOVE, 0, packed(at));
        assert!(d.over_sample.get());
        {
            let live = d.live.borrow();
            let f = live.frame();
            assert_eq!(f.hot, Some(crate::model::board::Part::Item(center.id)));
            assert!(f.style.hover_labels && !f.style.labels);
            assert!(f.slots.iter().any(|slot| slot.id == center.id
                && slot.icon.right - slot.icon.left > center.icon.right - center.icon.left));
        }
        assert!(initial != snapshot()?);
        capture(&d, "sample-hover-120")?;
        send(d.hwnd, WM_MOUSELEAVE, 0, 0);
        assert!(!d.over_sample.get());
        assert!(initial == snapshot()?);
        assert_eq!(unsafe { GetFocus() }, track);
        assert!(!d.live.borrow().active());
        unsafe { ClientToScreen(d.hwnd, &mut at).ok() }.map_err(error)?;
        post(track, WM_MOUSEWHEEL, (-120i32 << 16) as _, packed(at))?;
        post(track, WM_KEYDOWN, VK_ESCAPE.0 as _, 0)?;
        assert!(
            d.run(owner, &mut |_| Err("样片滚动不应改写草稿".into()))?
                .is_none()
        );
        assert!(initial != snapshot()?);
        assert_eq!(*d.current(), w);
        assert!(!d.live.borrow().active());
        Ok(())
    })
}

#[test]
fn short_window_keeps_preview_and_finishes_animation() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        w.convert(id, Layout::Dock)?;
        let d = Dialog::open(
            owner,
            Position::on(
                Design::Day,
                96,
                rect(0, 0, 410, 450),
                POINT::default(),
                None,
            )?,
            &w,
            id,
            vec![],
        )?;
        d.motion.test_clock(false, true);
        d.animate.set(true);
        assert!(d.sample_area().is_none());
        d.sync_page(PAGE + 3)?;
        write(d.child(ZOOM), "65")?;
        assert_eq!(d.live.borrow().frame().style.zoom, 65);
        let now = std::time::Instant::now();
        d.sample_frame(now + std::time::Duration::from_millis(320));
        capture(&d, "sample-short-motion")?;
        for sec in 1..=3 {
            d.sample_frame(now + std::time::Duration::from_secs(sec));
        }
        assert!(!d.live.borrow().active());
        d.sync_page(PAGE + 4)?;
        assert!(d.sample_area().is_some());
        capture(&d, "sample-short-behavior")?;
        d.sync_page(PAGE)?;
        assert!(d.sample_area().is_none());
        Ok(())
    })
}

#[test]
fn private_window() -> AppResult<()> {
    isolated(|owner| unsafe {
        scenarios(owner)?;
        let (workspace, panel) = fixture()?;
        post(owner, WM_CLOSE, 0, 0)?;
        let answer = edit(
            owner,
            POINT { x: 80, y: 80 },
            &workspace,
            panel,
            Design::Native,
            &mut IconStyles::default(),
            &mut |_| Err("宿主关闭后不应预览".into()),
        )?;
        assert!(answer.is_none() && !IsWindow(Some(owner)).as_bool());
        Ok(())
    })
}

#[test]
fn frost_local_colors_reset_and_explicit_swatches() -> AppResult<()> {
    isolated(|owner| {
        let (w, id) = fixture()?;
        let d = open_with(owner, &w, id, false, Design::Day)?;
        let click = |key| send(d.child(key), BM_CLICK, 0, 0);
        let colors = || {
            let s = d.current().panel(id).unwrap().style;
            (s.tint, s.accent)
        };
        click(PAGE + 1);
        assert_eq!(colors(), (0xe9f2ff, 0x326be8));
        click(RESET);
        let theme = Design::Day.colors(false);
        assert_eq!(colors(), (theme.soft, theme.accent));
        capture(&d, "frost-defaults")?;
        click(TINT + 1);
        click(ACCENT + 1);
        assert_eq!(colors(), (0xe9f2ff, 0x326be8));
        capture(&d, "frost-explicit")?;
        click(RESET);
        write(d.child(ACCENT), "#326BE8")?;
        write(d.child(TINT), "#E9F2FE")?;
        assert_eq!(colors(), (0xe9f2fe, 0x326be8));
        post(d.child(SAVE), BM_CLICK, 0, 0)?;
        let saved = d.run(owner, &mut |_| Ok(()))?.unwrap();
        drop(d);
        let d = open_with(owner, &saved, id, false, Design::Day)?;
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        assert_eq!(read(d.child(TINT)), "#E9F2FE");
        assert_eq!(read(d.child(ACCENT)), "#326BE8");
        drop(d);

        let d = open_with(owner, &saved, id, false, Design::Night)?;
        assert_eq!(*d.current(), saved);
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        send(d.child(RESET), BM_CLICK, 0, 0);
        let local = d.current().panel(id).unwrap().style;
        let colors = Design::Night.colors(false);
        assert_eq!((local.tint, local.accent), (colors.soft, colors.accent));
        capture(&d, "liquid-defaults")?;
        post(d.child(CANCEL), BM_CLICK, 0, 0)?;
        assert!(d.run(owner, &mut |_| Ok(()))?.is_none());
        assert_eq!(saved.panel(id).unwrap().style.tint, 0xe9f2fe);
        Ok(())
    })
}

// Modal chrome and opacity remain one transaction. This runs through
// real button/trackbar HWNDs on a non-input desktop, never the user store.
#[test]
fn frost_window() -> AppResult<()> {
    isolated(|owner| {
        let (mut w, id) = fixture()?;
        w.convert(id, Layout::Dock)?;
        let d = open_with(owner, &w, id, false, Design::Day)?;
        assert_eq!(read(d.hwnd), "Dock 设置");
        let close = d.child(frame::CLOSE);
        assert_eq!(read(close), "关闭");
        let mut client = RECT::default();
        let mut window = RECT::default();
        unsafe {
            GetClientRect(d.hwnd, &mut client).map_err(error)?;
            GetWindowRect(d.hwnd, &mut window).map_err(error)?;
            assert_eq!(GetWindowLongW(d.hwnd, GWL_STYLE) as u32 & WS_CAPTION.0, 0);
        }
        assert_eq!(client.right, window.right - window.left);
        assert_eq!(client.bottom, window.bottom - window.top);
        let scale = d.look.borrow().scale;
        let hit = |x: i32, y: i32| {
            let at = (window.left + x) as u16 as u32 | (((window.top + y) as u16 as u32) << 16);
            send(d.hwnd, WM_NCHITTEST, 0, at as isize)
        };
        assert_eq!(hit(client.right / 2, scale.px(20)), HTCAPTION as isize);
        assert_eq!(
            hit(client.right - scale.px(28), scale.px(24)),
            HTCLIENT as isize
        );
        assert_eq!(hit(client.right / 2, scale.px(48)), HTCLIENT as isize);
        capture(&d, "frost-dock")?;
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        let track = d.child(ALPHA + TRACK);
        let mut r = RECT::default();
        send(track, TBM_GETTHUMBRECT, 0, (&raw mut r) as isize);
        let start = (((r.top + r.bottom) / 2) << 16 | ((r.left + r.right) / 2)) as isize;
        send(track, WM_LBUTTONDOWN, 1, start);
        for delta in [45, 100, 64, 110, 8, 84] {
            send(track, WM_MOUSEMOVE, 1, start + scale.px(delta) as isize);
            let value = send(track, GET_POS, 0, 0);
            assert_eq!(read(d.child(ALPHA)), value.to_string());
            assert_eq!(
                d.current().panel(id).unwrap().style.transparency,
                value as i32
            );
        }
        send(track, WM_LBUTTONUP, 0, start + scale.px(84) as isize);
        let value = send(track, GET_POS, 0, 0) as i32;
        assert_ne!(value, w.panel(id).unwrap().style.transparency);
        post(d.child(SAVE), BM_CLICK, 0, 0)?;
        let mut seen = Vec::new();
        let saved = d
            .run(owner, &mut |preview| {
                seen.push(preview.panel(id).unwrap().style.transparency);
                Ok(())
            })?
            .unwrap();
        assert_eq!(seen, [value]);
        drop(d);
        let d = open_with(owner, &saved, id, true, Design::Day)?;
        send(d.child(PAGE + 1), BM_CLICK, 0, 0);
        assert_eq!(read(d.child(ALPHA)), value.to_string());
        assert_eq!(send(d.child(ALPHA + TRACK), GET_POS, 0, 0), value as isize);
        write(d.child(ALPHA), "100")?;
        post(d.child(frame::CLOSE), BM_CLICK, 0, 0)?;
        assert!(
            d.run(owner, &mut |preview| {
                seen.push(preview.panel(id).unwrap().style.transparency);
                Ok(())
            })?
            .is_none()
        );
        assert_eq!(seen, [value, 100]);
        assert_eq!(saved.panel(id).unwrap().style.transparency, value);
        Ok(())
    })
}

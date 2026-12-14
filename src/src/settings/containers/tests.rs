//! All window traffic stays inside one private non-input desktop. Never
//! synthesize global input, open the preference store or enumerate user files.
use super::*;
use crate::{pixels::Dib, shelf::Placement};

fn fixture() -> AppResult<(Workspace, PanelId)> {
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
    let (mut w, id) = fixture()?;
    for dpi in [96, 120, 144, 192] {
        for (width, height) in [(420, 390), (820, 615), (1800, 1100)] {
            let pos = Position::on(dpi, rect(0, 0, width, height), POINT { x: 20, y: 20 }, None)?;
            let r = pos.window;
            assert!(r.left >= 0 && r.top >= 0 && r.right <= width && r.bottom <= height);
            let widgets = pos.scale.widgets();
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
                if let Kind::Number(lo, hi) = a.kind {
                    for v in [lo, lo + 1, hi - 1, hi] {
                        a.input(&mut w, id, &v.to_string())?;
                        assert_eq!(a.number(w.panel(id).unwrap()), v);
                    }
                    for v in [lo - 1, hi + 1] {
                        assert!(a.input(&mut w, id, &v.to_string()).is_err());
                        assert_eq!(a.number(w.panel(id).unwrap()), hi);
                    }
                }
            }
        }
    }
    Ok(())
}

fn capture(d: &Dialog, name: &str) -> AppResult<()> {
    let mut client = RECT::default();
    unsafe { GetClientRect(d.hwnd, &mut client) }.map_err(error)?;
    for c in &d.look.borrow().widgets {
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

fn open(owner: HWND, w: &Workspace, id: PanelId, compact: bool) -> AppResult<Box<Dialog>> {
    let (dpi, work) = if compact {
        (96, rect(0, 0, 420, 392))
    } else {
        (144, rect(0, 0, 1600, 1060))
    };
    Dialog::open(
        owner,
        Position::on(dpi, work, POINT { x: 0, y: 200 }, None)?,
        w,
        id,
        vec![
            ("first".into(), "主显示器    2560 × 1400".into()),
            ("second".into(), "显示器 2    1920 × 1080".into()),
        ],
    )
}

fn post(h: HWND, msg: u32, w: usize, l: isize) -> AppResult<()> {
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
        assert!(panel().locked && !enabled(WIDTH) && !enabled(MODE + 2));
        send(d.hwnd, WM_COMMAND, (MODE + 2) as usize, 0);
        assert_eq!(panel().style.layout, Layout::Grid);
        click(LOCK);
        click(MODE + 1);
        assert_eq!(panel().style.layout, Layout::List);
        click(MODE + 2);
        assert_eq!(panel().style.layout, Layout::Dock);
        let wide = panel().placement;
        assert!(!enabled(Y) && enabled(X));
        click(EDGE + 4);
        assert_eq!(panel().placement.height, wide.width);
        assert_eq!(panel().placement.width, wide.height);
        assert!(enabled(Y) && !enabled(X));
        click(EDGE + 3);
        assert_eq!(panel().placement.height, wide.width);
        capture(&d, "dock-vertical-144")?;
        click(EDGE + 1);
        assert_eq!(panel().placement, wide);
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
            send(track, TBM_SETPOS, 1, n);
            send(d.hwnd, WM_HSCROLL, 0, track.0 as _);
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
        assert_eq!(panel().style.tint, TINTS[2]);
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
        assert!(!enabled(HEAD_SIZE) && !enabled(FONT));
        click(HEADER + 2);
        click(LABELS);
        assert!(enabled(HEAD_SIZE) && enabled(FONT));
        write(d.child(FONT), "16")?;
        capture(&d, "icons-144")?;
        click(PAGE + 3);
        assert!(!enabled(DELAY));
        click(AUTO);
        write(d.child(DELAY), "1279")?;
        click(COLLAPSED);
        capture(&d, "motion-144")?;
        let dock = panel();
        click(PAGE);
        capture(&d, "dark-layout-144")?;
        click(MODE + 1);
        assert_eq!(panel().placement.width, 512);
        assert_eq!(panel().style, Style::new(Layout::List));
        click(MODE + 2);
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

#[test]
fn private_window() -> AppResult<()> {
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
        let result = scenarios(owner).and_then(|_| {
            let (workspace, panel) = fixture()?;
            post(owner, WM_CLOSE, 0, 0)?;
            let answer = edit(
                owner,
                POINT { x: 80, y: 80 },
                &workspace,
                panel,
                &mut |_| Err("宿主关闭后不应预览".into()),
            )?;
            assert!(answer.is_none() && !IsWindow(Some(owner)).as_bool());
            Ok(())
        });
        if IsWindow(Some(owner)).as_bool() {
            DestroyWindow(owner).map_err(error)?;
        }
        result
    })
}

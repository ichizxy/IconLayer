//! Real child HWNDs on a private, non-input desktop. No global keystrokes,
//! cursor movement, clipboard, real shell items or preference store.
use super::*;
use crate::pixels::Dib;
mod archives;
mod design;
mod grid;
mod lettering;
mod organize;
mod scene;
pub(crate) use scene::{EditorCase, inspect_editor};

fn open(
    owner: HWND,
    prefs: &Preferences,
    entries: &[MenuEntry],
    place: Placement,
) -> AppResult<Box<Dialog>> {
    let d = super::open(
        owner,
        prefs,
        Directory {
            initial: None,
            entries: entries.to_vec(),
            observed: entries.iter().map(|e| e.scope).collect(),
            unknown: Default::default(),
        },
        place,
    )?;
    // Ordinary screenshots are endpoint references. The motion test below
    // enables the clock explicitly and captures intermediate frames as well.
    if std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE").is_some() {
        d.motion.test_clock(false, true);
    }
    Ok(d)
}

fn entry(scope: MenuScope, key: &str, label: &str, trail: &[&str]) -> MenuEntry {
    MenuEntry {
        scope,
        key: key.into(),
        label: label.into(),
        trail: trail.iter().map(|s| s.to_string()).collect(),
        origin: Default::default(),
    }
}

fn fixture() -> Vec<MenuEntry> {
    use MenuScope::*;
    let mut entries = vec![
        entry(Desktop, "view", "查看", &[]),
        entry(Desktop, "sort", "排序方式", &[]),
        entry(Desktop, "refresh", "刷新", &[]),
        entry(Desktop, "paste", "粘贴", &[]),
        entry(Desktop, "create", "新建", &[]),
        entry(Desktop, "display", "显示设置", &[]),
        entry(Desktop, "personalize", "个性化", &[]),
        entry(Desktop, "large", "大图标", &["查看"]),
        entry(Desktop, "small", "小图标", &["查看"]),
        entry(Desktop, "date", "修改日期", &["排序方式"]),
        entry(Desktop, "folder", "文件夹", &["新建"]),
        entry(Desktop, "text", "文本文档", &["新建"]),
        entry(File, "refresh", "刷新", &[]),
        entry(File, "open", "打开", &[]),
        entry(
            File,
            "long",
            &"含有很长名称和 & 符号的应用程序".repeat(10),
            &[],
        ),
    ];
    for i in 0..98 {
        entries.push(entry(File, &i.to_string(), &format!("其他应用 {i}"), &[]));
    }
    entries
}

fn click(hwnd: HWND) {
    let mut r = RECT::default();
    unsafe { GetClientRect(hwnd, &mut r) }.unwrap();
    let point = ((r.bottom / 2) << 16) | (r.right / 2);
    send(hwnd, WM_LBUTTONDOWN, 1, point as isize);
    send(hwnd, WM_LBUTTONUP, 0, point as isize);
}

fn choose_design(d: &Dialog, design: Design) {
    let card = FIRST_THEME + design.theme() as i32;
    click(child(d.hwnd, card));
    if let Some(scheme) = Mode::from_design(design).fixed_scheme() {
        let id = match scheme {
            ColorScheme::Light => DAY,
            ColorScheme::Dark => NIGHT,
        };
        click(child(d.hwnd, id));
        assert!(checked(d.hwnd, id));
    }
    assert!(checked(d.hwnd, card));
    assert_eq!(d.look.borrow().design, design);
}

fn capture(hwnd: HWND, name: &str) -> AppResult<()> {
    let Some(dir) = std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE") else {
        return Ok(());
    };
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.map_err(error)?;
    let mut buffer = Dib::new(r.right - r.left, r.bottom - r.top)?;
    send(
        hwnd,
        WM_PRINT,
        buffer.dc.0 as usize,
        (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND | PRF_NONCLIENT) as isize,
    );
    let file = std::fs::File::create_new(std::path::Path::new(&dir).join(format!("{name}.png")))
        .map_err(|e| e.to_string())?;
    buffer.image().write(file)?;
    println!("captured {name}: {} × {}", buffer.w, buffer.h);
    Ok(())
}

#[test]
fn caption_mixed_dpi_seam() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        with_owner(|owner| {
            let place = Placement::on(144, layout::rect(0, 0, 1600, 1060), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), place)?;
            frame::tests::mixed_seam(d.hwnd, &d.caption, &d.motion)
        })
    })
}

#[test]
fn caption_drag() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        with_owner(|owner| {
            let place = Placement::on(144, layout::rect(0, 0, 1600, 1060), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), place)?;
            click(child(d.hwnd, MENUS));
            click(child(d.hwnd, ORGANIZE));
            let edit = child(d.hwnd, SEARCH);
            unsafe { SetWindowTextW(edit, w!("小图")) }.map_err(error)?;
            let draft = d.draft.borrow().clone();
            frame::tests::track(d.hwnd, &d.caption, &d.motion, edit, (8, 25), || {
                Ok(d.run(owner)?.is_none())
            })?;
            assert_eq!(*d.draft.borrow(), draft);
            let mut text = [0u16; 16];
            let n = unsafe { GetWindowTextW(edit, &mut text) };
            assert_eq!(String::from_utf16_lossy(&text[..n as usize]), "小图");
            Ok(())
        })
    })
}

#[test]
fn private_window_session() -> AppResult<()> {
    private_session(scenarios)
}

#[test]
#[ignore = "real-time HWND diagnostics; see tools/Motion.md"]
fn measure_frost_motion() -> AppResult<()> {
    crate::check::menus::process::private_test(|| {
        with_owner(|owner| {
            if std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE").is_some() {
                return Err("请先取消 ICON_LAYER_SETTINGS_CAPTURE，截图模式停用真实时钟".into());
            }
            let output = crate::check::perf::motion::fastest()?;
            let prefs = Preferences::default();
            let d = open(
                owner,
                &prefs,
                &fixture(),
                Placement::on(output.dpi, output.work, None)?,
            )?;
            let cells = [child(d.hwnd, LARGE), child(d.hwnd, SYSTEM)];
            output.observe(
                "settings_segment",
                d.hwnd,
                |i| click(cells[i % 2]),
                || d.motion.travel(SYSTEM),
                || d.motion.running(),
            )?;
            assert!(checked(d.hwnd, SYSTEM));
            assert!(d.failure.borrow().is_none());
            Ok(())
        })
    })
}

#[test]
fn private_motion() -> AppResult<()> {
    private_session(|owner| {
        let place = Placement::on(144, layout::rect(0, 0, 1920, 1080), None)?;
        let prefs = Preferences {
            mode: Mode::Native,
            ..Default::default()
        };
        let d = open(owner, &prefs, &fixture(), place)?;
        d.look.borrow_mut().contrast = false;
        d.motion.test_clock(true, true);
        let h = |id| child(d.hwnd, id);
        let layout = d.look.borrow().layout;
        let area = |id| native(layout.bounds(id));
        let marker = |id| d.motion.indicator(id, area(id));
        let face = |id| -> AppResult<Vec<u32>> {
            let mut r = RECT::default();
            unsafe { GetClientRect(h(id), &mut r) }.map_err(error)?;
            let mut dib = Dib::new(r.right, r.bottom)?;
            send(h(id), WM_PRINT, dib.dc.0 as _, PRF_CLIENT as _);
            Ok(dib.pixels().to_vec())
        };
        let original = face(SAVE)?;
        send(h(SAVE), BM_SETSTATE, 1, 0);
        let _ = face(SAVE)?;
        d.motion.test_elapsed(48);
        let squeezed = face(SAVE)?;
        let blue = |pixels: &[u32]| {
            pixels
                .iter()
                .filter(|&&p| p & 255 > (p >> 16 & 255) + 50)
                .count()
        };
        assert!(blue(&squeezed) < blue(&original));
        capture(d.hwnd, "press-048")?;
        send(h(SAVE), BM_SETSTATE, 0, 0);
        let _ = face(SAVE)?;
        d.motion.test_elapsed(20);
        capture(d.hwnd, "release-020")?;
        d.motion.test_elapsed(47);
        capture(d.hwnd, "release-067")?;
        d.motion.test_elapsed(500);
        assert_eq!(face(SAVE)?, original);
        let before = checked(d.hwnd, BADGES);
        click(h(BADGES));
        click(h(LARGE));
        assert_eq!(d.draft.borrow().badges, !before);
        assert_eq!(d.draft.borrow().size, Some(IconSize::Large));
        assert!(d.motion.running());
        let start = marker(SYSTEM);
        d.motion.test_elapsed(48);
        let mid = marker(SYSTEM);
        assert!(
            mid.center > start.center
                && mid.center < f64::from(area(LARGE).left - area(SYSTEM).left)
        );
        assert!(
            mid.width < start.width && mid.width > f64::from(area(LARGE).right - area(LARGE).left)
        );
        let knob = d.motion.toggle(BADGES, !before, true);
        assert!(knob.value() > 0. && knob.value() < 1.);
        capture(d.hwnd, "glide-048")?;
        click(h(BADGES));
        click(h(SYSTEM));
        assert_eq!(d.draft.borrow().badges, before);
        assert_eq!(marker(SYSTEM).center, mid.center);
        assert_eq!(marker(SYSTEM).velocity, mid.velocity);
        let reverse = d.motion.toggle(BADGES, before, true);
        assert_eq!(reverse.value(), knob.value());
        assert_eq!(reverse.velocity(), knob.velocity());
        d.motion.test_elapsed(32);
        capture(d.hwnd, "reverse-032")?;
        d.motion.test_elapsed(54);
        capture(d.hwnd, "reverse-086")?;
        d.motion.test_elapsed(600);
        assert_eq!(marker(SYSTEM).center, start.center);
        assert!(!d.motion.running());
        capture(d.hwnd, "settled-600")?;
        click(h(THEME));
        assert_eq!(d.page.get(), THEME);
        d.motion.test_elapsed(53);
        let top = d.motion.side_indicator(APPEAR, area(APPEAR));
        let bottom = d.motion.side_indicator(THEME, area(THEME));
        assert_eq!(
            top.center - bottom.center,
            f64::from(area(THEME).top - area(APPEAR).top)
        );
        // The moving accent crosses both native clips at the sidebar seam.
        let pixel = |id| -> AppResult<u32> {
            let r = area(id);
            let w = (r.right - r.left) as usize;
            let row = if id == APPEAR {
                r.bottom - r.top - 1
            } else {
                0
            };
            Ok(face(id)?[row as usize * w + 1] & 0xffffff)
        };
        assert_eq!(pixel(APPEAR)?, d.look.borrow().palette().accent);
        assert_eq!(pixel(THEME)?, d.look.borrow().palette().accent);
        capture(d.hwnd, "tabs-053")?;
        d.motion.test_clock(false, true);
        click(h(APPEAR));
        click(h(LARGE));
        assert!(!d.motion.running());
        assert_eq!(
            marker(LARGE).center,
            f64::from(area(LARGE).right - area(LARGE).left) / 2.
        );
        capture(d.hwnd, "reduced-000")?;
        // Lastly exercise the real private-HWND clock and message route.
        d.motion.test_clock(true, false);
        click(h(SYSTEM));
        let started = std::time::Instant::now();
        let mut frames = 0;
        let mut last = marker(SYSTEM).center;
        while d.motion.running() {
            assert!(started.elapsed().as_secs() < 4, "clock failed to settle");
            let mut msg = MSG::default();
            if unsafe { PeekMessageW(&mut msg, Some(d.hwnd), 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
                let x = marker(SYSTEM).center;
                if last != x {
                    frames += 1;
                    last = x;
                }
            } else {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        assert!(frames > 0);
        assert_eq!(last, start.center);
        println!(
            "private settings: {frames} distinct wake samples in {:?}",
            started.elapsed()
        );
        Ok(())
    })
}

#[test]
fn private_scaled_fields() -> AppResult<()> {
    private_session(|owner| {
        for dpi in [96, 120, 192] {
            let place = Placement::on(dpi, layout::rect(0, 0, 2560, 1440), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), place)?;
            let layout = d.look.borrow().layout;
            let mut client = RECT::default();
            unsafe { GetClientRect(d.hwnd, &mut client) }.map_err(error)?;
            let save = layout.scale(layout.at(SAVE));
            assert!(save.bottom + layout.px(10) <= client.bottom);
            // Cover the real client, including the last fractional DIP.
            let mut image = Dib::new(client.right, client.bottom)?;
            send(d.hwnd, WM_PRINTCLIENT, image.dc.0 as _, PRF_CLIENT as _);
            let paper = d.look.borrow().palette().paper;
            assert_eq!(image.pixels().last().unwrap() & 0xffffff, paper);
            for id in [FAMILY, POINTS, SCOPE] {
                if id == SCOPE {
                    click(child(d.hwnd, MENUS));
                    click(child(d.hwnd, ORGANIZE));
                }
                let h = child(d.hwnd, id);
                let mut actual = RECT::default();
                unsafe { GetWindowRect(h, &mut actual) }.map_err(error)?;
                let desired = layout.scale(if id == SCOPE {
                    layout.search()
                } else {
                    layout.at(id)
                });
                // A combo's closed size is not its drop-list height.
                let height = actual.bottom - actual.top;
                assert!(
                    height > layout.px(14) && height <= desired.bottom - desired.top + 2,
                    "combo {id} at {dpi} DPI: {actual:?}, desired={desired:?}"
                );
                unsafe {
                    let _ = SetFocus(Some(h));
                }
                assert_eq!(unsafe { GetFocus() }, h);
                if id == FAMILY || id == SCOPE {
                    capture(d.hwnd, &format!("focused-{id}-{dpi}"))?;
                }
            }
        }
        Ok(())
    })
}

pub(crate) fn private_session(scenarios: fn(HWND) -> AppResult<()>) -> AppResult<()> {
    crate::check::menus::private(move || with_owner(scenarios))
}

fn with_owner(scenarios: fn(HWND) -> AppResult<()>) -> AppResult<()> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WC_STATIC,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .map_err(error)?;
        // One STA and one owner, just like repeated opens from the tray.
        let result = scenarios(owner);
        if IsWindow(Some(owner)).as_bool() {
            DestroyWindow(owner).map_err(error)?;
        }
        result
    }
}

fn scenarios(owner: HWND) -> AppResult<()> {
    appearance_tree_search_scroll_and_commit(owner)?;
    reopen_and_restore_current_scope(owner)?;
    println!("mouse, Tab, Space, 101 rows, search, scope, reset, Save: ok");
    compact_work_area(owner)?;
    cancel_discards_the_draft(owner)?;
    escape_closes_without_saving(owner)?;
    quit_is_reposted(owner)?;
    owner_shutdown_closes_the_editor(owner)?;
    println!("compact view, Cancel, Esc, WM_QUIT(23), owner shutdown: ok");
    Ok(())
}

fn appearance_tree_search_scroll_and_commit(owner: HWND) -> AppResult<()> {
    unsafe {
        let entries = fixture();
        let current = Preferences::default();
        let d = open(owner, &current, &entries, Placement::monitor(None)?)?;
        let ctrl = |id| child(d.hwnd, id);
        let tab = MSG {
            hwnd: GetFocus(),
            message: WM_KEYDOWN,
            wParam: WPARAM(VK_TAB.0 as usize),
            ..Default::default()
        };
        assert_eq!(GetFocus(), ctrl(APPEAR));
        assert!(IsWindowVisible(d.hwnd).as_bool());
        capture(d.hwnd, "appearance")?;
        assert!(IsDialogMessageW(d.hwnd, &tab).as_bool());
        assert_eq!(GetFocus(), ctrl(SYSTEM));
        for (key, target) in [
            (VK_TAB, GRID_SYSTEM),
            (VK_TAB, BADGES),
            (VK_TAB, CHECKS),
            (VK_TAB, SHOW_LABELS),
            (VK_TAB, FAMILY),
            (VK_TAB, POINTS),
            (VK_TAB, PLAIN),
            (VK_RIGHT, PLAIN + 1),
        ] {
            let msg = MSG {
                hwnd: GetFocus(),
                wParam: WPARAM(key.0 as usize),
                ..tab
            };
            assert!(IsDialogMessageW(d.hwnd, &msg).as_bool());
            assert_eq!(GetFocus(), ctrl(target));
            if matches!(target, FAMILY | POINTS) {
                assert_eq!(send(ctrl(target), CB_GETCURSEL, 0, 0), 0);
            } else {
                assert!(checked(d.hwnd, target));
            }
        }
        assert_eq!(d.draft.borrow().label_style, LabelStyle::Light);
        capture(d.hwnd, "light")?;
        click(ctrl(DARK));
        assert!(checked(d.hwnd, DARK) && !checked(d.hwnd, PLAIN + 1));
        assert!(checked(d.hwnd, DAY) && checked(d.hwnd, SYSTEM));
        click(ctrl(THEME));
        for id in [NATIVE, DEFAULT_THEME, DAY, NIGHT] {
            click(ctrl(id));
            assert!(checked(d.hwnd, id), "radio {id}");
        }
        let _ = SetFocus(Some(ctrl(NIGHT)));
        let msg = MSG {
            hwnd: GetFocus(),
            ..tab
        };
        assert!(IsDialogMessageW(d.hwnd, &msg).as_bool());
        assert_eq!(GetFocus(), ctrl(WALLPAPER_BLUR));
        click(ctrl(APPEAR));
        for id in [SYSTEM + 1, SYSTEM, SYSTEM + 2, LARGE] {
            click(ctrl(id));
            assert!(checked(d.hwnd, id), "radio {id}");
        }
        click(ctrl(BADGES));
        assert!(!checked(d.hwnd, BADGES) && checked(d.hwnd, CHECKS));
        capture(d.hwnd, "night")?;
        click(ctrl(CHECKS));
        click(ctrl(MENUS));
        click(ctrl(ORGANIZE));
        assert!(!IsWindowVisible(ctrl(DAY)).as_bool());
        assert!(!IsWindowVisible(ctrl(DARK)).as_bool());
        assert!(!IsWindowVisible(ctrl(FAMILY)).as_bool());
        assert!(!IsWindowVisible(ctrl(POINTS)).as_bool());
        let tree = ctrl(TREE);
        let root = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0);
        assert_ne!(root, 0);
        assert_eq!(
            send(
                tree,
                TVM_GETITEMSTATE,
                root as usize,
                TVIS_STATEIMAGEMASK.0 as isize
            ),
            2 << 12
        );
        send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, root);
        capture(d.hwnd, "menu")?;
        SetWindowTextW(ctrl(SEARCH), w!("小图")).map_err(error)?;
        assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 2);
        let root = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0);
        let sub = send(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as usize, root);
        assert_ne!(sub, 0, "matched child should be revealed");
        let _ = SetFocus(Some(tree));
        send(tree, TVM_SELECTITEM, TVGN_CARET as usize, sub);
        send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
        send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
        assert!(
            d.draft
                .borrow()
                .hidden
                .contains(&(MenuScope::Desktop, "small".into()))
        );
        capture(d.hwnd, "search")?;
        SetWindowTextW(ctrl(SEARCH), w!("")).map_err(error)?;
        click(ctrl(RESET));
        assert!(d.draft.borrow().hidden.is_empty());
        send(ctrl(SCOPE), CB_SETCURSEL, 1, 0);
        send(
            d.hwnd,
            WM_COMMAND,
            (CBN_SELCHANGE as usize) << 16 | SCOPE as usize,
            ctrl(SCOPE).0 as isize,
        );
        assert_eq!(send(tree, TVM_GETCOUNT, 0, 0), 101);
        let _ = SetFocus(Some(tree));
        let y = send(tree, TVM_GETITEMHEIGHT, 0, 0) / 2;
        let x = (0..128)
            .find(|&x| {
                let mut target = TVHITTESTINFO {
                    pt: POINT { x, y: y as i32 },
                    ..Default::default()
                };
                send(tree, TVM_HITTEST, 0, (&raw mut target) as isize);
                target.flags.contains(TVHT_ONITEMSTATEICON)
            })
            .ok_or("missing native checkbox")?;
        let point = (y << 16) | x as isize;
        // A TreeView may enter a nested drag-detection pump on button down.
        // Queue both events first so that pump can observe the release.
        for (msg, key) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
            PostMessageW(Some(tree), msg, WPARAM(key), LPARAM(point)).map_err(error)?;
        }
        let mut mouse = MSG::default();
        while PeekMessageW(
            &mut mouse,
            Some(tree),
            WM_LBUTTONDOWN,
            WM_LBUTTONUP,
            PM_REMOVE,
        )
        .as_bool()
        {
            DispatchMessageW(&mouse);
        }
        assert!(
            d.draft
                .borrow()
                .hidden
                .contains(&(MenuScope::File, "refresh".into()))
        );
        capture(d.hwnd, "long")?;
        send(tree, WM_KEYDOWN, VK_END.0 as usize, 0);
        let last = send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0);
        assert_ne!(last, 0);
        assert_eq!(
            send(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE as usize, last),
            0
        );
        let first = send(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE as usize, 0);
        assert_ne!(first, send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0));
        // Switching theme must not shift a scrolled menu or lose its selection.
        for id in [NATIVE, DEFAULT_THEME, DAY, NIGHT] {
            click(ctrl(THEME));
            click(ctrl(id));
            click(ctrl(MENUS));
            assert_eq!(
                send(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE as usize, 0),
                first
            );
            assert_eq!(send(tree, TVM_GETNEXTITEM, TVGN_CARET as usize, 0), last);
        }
        click(ctrl(SAVE));
        assert_eq!(d.answer.get(), Some(true));
        let saved = d.run(owner)?.ok_or("Save cancelled")?;
        assert_eq!(saved.mode, Mode::Custom);
        assert_eq!(saved.size, Some(IconSize::Large));
        assert_eq!(saved.label_style, LabelStyle::Dark);
        assert!(!saved.badges && !saved.checkboxes);
        assert_eq!(saved.hidden, [(MenuScope::File, "refresh".into())].into());
        drop(d);
        let reopened = open(owner, &saved, &entries, Placement::monitor(None)?)?;
        assert!(checked(reopened.hwnd, DEFAULT_THEME) && checked(reopened.hwnd, NIGHT));
        assert!(checked(reopened.hwnd, DARK) && checked(reopened.hwnd, LARGE));
        capture(reopened.hwnd, "reopened")?;
        click(child(reopened.hwnd, CANCEL));
        assert_eq!(reopened.run(owner)?, None);
        Ok(())
    }
}

fn cancel_discards_the_draft(owner: HWND) -> AppResult<()> {
    let current = Preferences::default();
    let d = open(owner, &current, &[], Placement::monitor(None)?)?;
    click(child(d.hwnd, BADGES));
    click(child(d.hwnd, DARK));
    assert_eq!(d.draft.borrow().label_style, LabelStyle::Dark);
    click(child(d.hwnd, CANCEL));
    assert_eq!(d.answer.get(), Some(false));
    assert_eq!(d.run(owner)?, None);
    Ok(())
}

fn escape_closes_without_saving(owner: HWND) -> AppResult<()> {
    unsafe {
        let current = Preferences::default();
        let d = open(owner, &current, &[], Placement::monitor(None)?)?;
        PostMessageW(
            Some(GetFocus()),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0),
        )
        .map_err(error)?;
        PostMessageW(Some(d.hwnd), WM_COMMAND, WPARAM(SAVE as usize), LPARAM(0)).map_err(error)?;
        assert!(d.run(owner)?.is_none());
        assert_eq!(d.answer.get(), Some(false));
        Ok(())
    }
}

fn quit_is_reposted(owner: HWND) -> AppResult<()> {
    unsafe {
        let current = Preferences::default();
        let d = open(owner, &current, &[], Placement::monitor(None)?)?;
        PostQuitMessage(23);
        assert_eq!(d.run(owner)?, None);
        let mut quit = MSG::default();
        assert!(PeekMessageW(&mut quit, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
        assert_eq!(quit.wParam.0, 23);
        Ok(())
    }
}

fn owner_shutdown_closes_the_editor(owner: HWND) -> AppResult<()> {
    unsafe {
        let current = Preferences::default();
        let d = open(owner, &current, &[], Placement::monitor(None)?)?;
        DestroyWindow(owner).map_err(error)?;
        assert!(!IsWindow(Some(d.hwnd)).as_bool());
        assert_eq!(d.run(owner)?, None);
        Ok(())
    }
}

#[test]
fn working_area_bounds() -> AppResult<()> {
    for (dpi, w, h) in [
        (96, 800, 600),
        (144, 2560, 1400),
        (192, 1024, 720),
        (192, 800, 704),
    ] {
        let l = Layout::for_work_area(dpi, w, h, frame::HEADER);
        for id in [
            APPEAR,
            THEME,
            MENUS,
            DEFAULT_THEME,
            NATIVE,
            DAY,
            NIGHT,
            SYSTEM,
            LARGE,
            PLAIN,
            DARK,
            BADGES,
            CHECKS,
            SHOW_LABELS,
            FAMILY,
            POINTS,
            FAMILY_TITLE,
            POINTS_TITLE,
            PLATE_TITLE,
            TREE,
            SEARCH,
            ADD_ITEM,
            GROUP,
            MOVE,
            MORE,
            RESET,
            SAVE,
            CANCEL,
        ] {
            let r = l.at(id);
            assert!(r.left >= 0 && r.top >= 0 && r.bottom <= l.h && r.right <= l.w);
            assert!(r.left < r.right && r.top < r.bottom);
        }
        assert_eq!(l.at(PLAIN).left, l.at(FAMILY).left);
        assert_eq!(l.at(POINTS).right, l.at(LARGE).right);
        assert!(l.at(GROUP).right < l.at(MOVE).left);
        assert!(l.at(MORE).bottom < l.at(TREE).top);
        assert_eq!(l.at(DARK).right, l.at(LARGE).right);
        assert!(l.at(DEFAULT_THEME).bottom - l.at(DEFAULT_THEME).top >= 32);
        assert!(l.at(DAY).top > l.at(LAST_THEME).bottom);
        assert!(l.at(WALLPAPER_BLUR).top > l.at(DAY).bottom);
        assert!(l.at(PLAIN).top > l.at(SYSTEM).bottom);
        assert!(l.at(LARGE).bottom < l.at(BADGES).top);
        if l.sidebar() {
            assert!(l.at(BADGES).bottom < l.at(CHECKS).top);
        } else {
            assert!(l.at(BADGES).right < l.at(CHECKS).left);
        }
        assert!(l.at(CHECKS).bottom < l.at(SHOW_LABELS).top);
        assert!(l.preview().right < l.at(FAMILY_TITLE).left);
        assert!(l.at(FAMILY_TITLE).right < l.at(FAMILY).left);
        assert!(l.at(FAMILY).bottom < l.at(POINTS).top);
        assert!(l.at(POINTS).bottom < l.at(PLAIN).top);
        assert!(l.at(DARK).bottom < l.at(SAVE).top);
        assert!(l.at(PLAIN).left > l.margin() + 110);
    }
    Ok(())
}

fn compact_work_area(owner: HWND) -> AppResult<()> {
    let place = Placement::on(144, layout::rect(0, 0, 600, 590), None)?;
    let entries = fixture();
    let d = open(owner, &Preferences::default(), &entries, place)?;
    capture(d.hwnd, "compact")?;
    click(child(d.hwnd, MENUS));
    click(child(d.hwnd, ORGANIZE));
    capture(d.hwnd, "compact-menu")?;
    Ok(())
}

fn reopen_and_restore_current_scope(owner: HWND) -> AppResult<()> {
    let mut saved = Preferences {
        menu_organization: true,
        ..Default::default()
    };
    saved.hidden.insert((MenuScope::Desktop, "view".into()));
    saved.hidden.insert((MenuScope::Desktop, "small".into()));
    saved.hidden.insert((MenuScope::Folder, "open".into()));
    let entries = fixture();
    let d = open(owner, &saved, &entries, Placement::monitor(None)?)?;
    click(child(d.hwnd, MENUS));
    let tree = child(d.hwnd, TREE);
    let root = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as usize, 0);
    assert_eq!(
        send(
            tree,
            TVM_GETITEMSTATE,
            root as usize,
            TVIS_STATEIMAGEMASK.0 as isize
        ),
        1 << 12
    );
    let sub = send(tree, TVM_GETNEXTITEM, TVGN_CHILD as usize, root);
    assert_eq!(
        send(
            tree,
            TVM_GETITEMSTATE,
            sub as usize,
            TVIS_STATEIMAGEMASK.0 as isize
        ),
        1 << 12
    );
    assert_eq!(d.draft.borrow().hidden, saved.hidden);
    send(tree, TVM_EXPAND, TVE_EXPAND.0 as usize, root);
    capture(d.hwnd, "parent-hidden")?;
    let attempt = TVITEMW {
        mask: TVIF_STATE,
        hItem: HTREEITEM(sub),
        stateMask: TVIS_STATEIMAGEMASK,
        state: TREE_VIEW_ITEM_STATE_FLAGS(2 << 12),
        ..Default::default()
    };
    send(tree, TVM_SETITEMW, 0, (&raw const attempt) as isize);
    assert_eq!(
        send(
            tree,
            TVM_GETITEMSTATE,
            sub as usize,
            TVIS_STATEIMAGEMASK.0 as isize
        ),
        1 << 12
    );
    assert_eq!(d.draft.borrow().hidden, saved.hidden);
    send(tree, TVM_SELECTITEM, TVGN_CARET as usize, root);
    send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
    send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
    let small = send(tree, TVM_GETNEXTITEM, TVGN_NEXT as usize, sub);
    assert_eq!(
        send(
            tree,
            TVM_GETITEMSTATE,
            small as usize,
            TVIS_STATEIMAGEMASK.0 as isize
        ),
        1 << 12
    );
    assert_eq!(
        send(
            tree,
            TVM_GETITEMSTATE,
            sub as usize,
            TVIS_STATEIMAGEMASK.0 as isize
        ),
        2 << 12
    );
    click(child(d.hwnd, RESET));
    click(child(d.hwnd, SAVE));
    assert_eq!(d.answer.get(), Some(true));
    saved.hidden.retain(|(s, _)| *s != MenuScope::Desktop);
    assert_eq!(d.run(owner)?, Some(saved));
    Ok(())
}

#[test]
fn private_crop_parameters() -> AppResult<()> {
    use desktop_settings::icons::{Crop, Scope};
    private_session(|owner| {
        let d = open(
            owner,
            &Preferences::default(),
            &fixture(),
            Placement::on(96, layout::rect(0, 0, 960, 850), None)?,
        )?;
        let pick = |id| click(child(d.hwnd, id));
        pick(ICONS);
        pick(SHAPE + 2);
        crate::settings::crop::PROBE.set(Some(IDOK.0));
        pick(ADJUST);
        assert_eq!(d.crop().values(), [13, 76, 143, -17, 12]);
        capture(d.hwnd, "adjusted")?;
        pick(SAVE);
        let p = d.run(owner)?.ok_or("未保存调整")?;
        assert_eq!(p.icons.crops[&Scope::Global].x, -17);
        let old = Some(Crop {
            radius: 20,
            ..Default::default()
        });
        for action in [IDCANCEL.0, crate::settings::frame::CLOSE, 9] {
            crate::settings::crop::PROBE.set(Some(action));
            let result = crate::settings::crop::edit(
                owner,
                crate::settings::theme::Palette::DARK,
                desktop_settings::icons::Shape::Rounded,
                Crop::default(),
                old,
            )?;
            assert_eq!(result, if action == 9 { None } else { old });
        }
        Ok(())
    })
}

#[test]
fn private_icon_styles() -> AppResult<()> {
    use desktop_settings::icons::*;
    private_session(|owner| unsafe {
        for (w, h, dpi) in [(380, 312, 96), (960, 850, 96), (1920, 1080, 144)] {
            let place = Placement::on(dpi, layout::rect(0, 0, w, h), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), place)?;
            let ctrl = |id| child(d.hwnd, id);
            d.motion.test_clock(false, true);
            let stage = crate::motion_preview::sample::Stage::new(96, false)?;
            assert!(
                d.targets
                    .set(IconTargets::from_desktop(&stage.desktop))
                    .is_ok()
            );
            capture(d.hwnd, &format!("entry-{w}"))?;
            click(ctrl(ICONS));
            assert!(IsWindowVisible(ctrl(PLATE)).as_bool());
            capture(d.hwnd, &format!("normal-{w}"))?;
            click(ctrl(SHAPE + 1));
            assert_eq!(d.shape(), Shape::Circle);
            capture(d.hwnd, &format!("shape-{w}"))?;
            for id in [PLATE + 1, HOVER + 2, SELECTED + 3, CHECK_SHAPE + 1] {
                click(ctrl(id));
            }
            for (id, v) in [(OPACITY, 68), (RADIUS, 16)] {
                let h = ctrl(id);
                send(h, TBM_SETPOS, 1, v);
                send(d.hwnd, WM_HSCROLL, 0, h.0 as _);
            }
            let s = Style {
                plate: Plate::Circle,
                hover: Hover::Rounded,
                selected: Selected::Both,
                check: Check::Circle,
                opacity: 68,
                radius: 16,
                ..Default::default()
            };
            assert_eq!(d.style(), s);
            capture(d.hwnd, &format!("custom-{w}"))?;
            let scope = ctrl(ICON_SCOPE);
            let count = send(scope, CB_GETCOUNT, 0, 0);
            assert!(count > 2);
            for index in [1, count - 1] {
                send(scope, CB_SETCURSEL, index as _, 0);
                d.command(ICON_SCOPE, CBN_SELCHANGE)?;
                assert_eq!(d.style(), s);
                click(ctrl(PLATE + 3));
                assert_eq!(d.style().plate, Plate::Square);
                assert_eq!(d.draft.borrow().icons.global, s);
                click(ctrl(ICON_RESET));
                assert_eq!(d.style(), s);
            }
            send(scope, CB_SETCURSEL, 0, 0);
            d.command(ICON_SCOPE, CBN_SELCHANGE)?;
            click(ctrl(APPEAR));
            assert!(!IsWindowVisible(ctrl(PLATE)).as_bool());
            click(ctrl(ICONS));
            assert_eq!(d.style(), s);
            click(ctrl(SAVE));
            let saved = d.run(owner)?.unwrap();
            assert_eq!(saved.icons.global, s);
            assert_eq!(
                saved.icons.shape(Scope::Global, Scope::Global),
                Shape::Circle
            );
            let d = open(
                owner,
                &saved,
                &fixture(),
                Placement::on(dpi, layout::rect(0, 0, w, h), None)?,
            )?;
            click(child(d.hwnd, ICONS));
            assert_eq!(d.style(), s);
            click(child(d.hwnd, ICON_RESET));
            assert_eq!(d.style(), Style::default());
            click(child(d.hwnd, CANCEL));
            assert!(d.run(owner)?.is_none());
        }
        Ok(())
    })
}

#[test]
fn private_popup_options_follow_native_keyboard_and_keep_paused_rules() -> AppResult<()> {
    private_session(|owner| unsafe {
        for (w, h) in [(960, 860), (380, 312)] {
            let place = Placement::on(96, layout::rect(0, 0, w, h), None)?;
            let d = open(owner, &Preferences::default(), &fixture(), place)?;
            let ctrl = |id| child(d.hwnd, id);
            click(ctrl(MENUS));
            let visible = |id| IsWindowVisible(ctrl(id)).as_bool();
            assert!(checked(d.hwnd, WINDOWS_MENU) && !checked(d.hwnd, ORGANIZE));
            for id in SCOPE..=MORE {
                assert!(!visible(id), "visible {id}");
            }
            assert!(!visible(WINDOWS_MENU) && !visible(CUSTOM_MENU));
            for id in ORGANIZE..=DESKTOP_SUBMENU {
                assert!(visible(id));
                let mut name = [0; 64];
                let len = GetWindowTextW(ctrl(id), &mut name);
                assert_eq!(String::from_utf16_lossy(&name[..len as usize]), label(id));
            }
            assert!(!checked(d.hwnd, DESKTOP_SUBMENU));
            click(ctrl(DESKTOP_SUBMENU));
            assert!(checked(d.hwnd, DESKTOP_SUBMENU));
            capture(d.hwnd, &format!("popup-off-{w}"))?;
            click(ctrl(THEME));
            assert!(visible(WINDOWS_MENU) && visible(CUSTOM_MENU) && !visible(ORGANIZE));
            capture(d.hwnd, &format!("renderer-{w}"))?;
            let _ = SetFocus(Some(ctrl(DEFAULT_THEME)));
            for (key, target) in [(VK_TAB, WINDOWS_MENU), (VK_RIGHT, CUSTOM_MENU)] {
                let msg = MSG {
                    hwnd: GetFocus(),
                    message: WM_KEYDOWN,
                    wParam: WPARAM(key.0 as usize),
                    ..Default::default()
                };
                assert!(IsDialogMessageW(d.hwnd, &msg).as_bool());
                assert_eq!(GetFocus(), ctrl(target));
            }
            click(ctrl(NATIVE));
            assert!(visible(CUSTOM_MENU) && checked(d.hwnd, CUSTOM_MENU));
            click(ctrl(DEFAULT_THEME));
            assert!(checked(d.hwnd, CUSTOM_MENU));
            click(ctrl(MENUS));
            let _ = SetFocus(Some(ctrl(MENUS)));
            let msg = MSG {
                hwnd: GetFocus(),
                message: WM_KEYDOWN,
                wParam: WPARAM(VK_TAB.0 as usize),
                ..Default::default()
            };
            assert!(IsDialogMessageW(d.hwnd, &msg).as_bool());
            assert_eq!(GetFocus(), ctrl(ORGANIZE));
            send(ctrl(ORGANIZE), WM_KEYDOWN, VK_SPACE.0 as usize, 0);
            send(ctrl(ORGANIZE), WM_KEYUP, VK_SPACE.0 as usize, 0);
            assert!(visible(TREE) && visible(SEARCH) && visible(SCOPE));
            capture(d.hwnd, &format!("popup-on-{w}"))?;
            let tree = ctrl(TREE);
            let root = send(tree, TVM_GETNEXTITEM, TVGN_ROOT as _, 0);
            send(tree, TVM_SELECTITEM, TVGN_CARET as _, root);
            send(tree, WM_KEYDOWN, VK_SPACE.0 as usize, 0);
            send(tree, WM_KEYUP, VK_SPACE.0 as usize, 0);
            click(ctrl(ORGANIZE));
            assert!(!visible(TREE) && !visible(RESET));
            click(ctrl(SAVE));
            let saved = d.run(owner)?.ok_or("菜单偏好未保存")?;
            assert!(!saved.menu_organization);
            assert!(saved.desktop_submenu);
            assert_eq!(saved.menu_renderer, MenuRenderer::Custom);
            assert_eq!(saved.mode, Mode::Builtin);
            assert!(!saved.hidden.is_empty());
        }
        Ok(())
    })
}

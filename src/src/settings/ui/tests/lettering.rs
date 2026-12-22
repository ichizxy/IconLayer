use super::*;
use crate::{
    settings::Session,
    text::{LabelFont, MAX_LABEL_PT, MIN_LABEL_PT},
};

fn key(d: &Dialog, key: VIRTUAL_KEY) {
    let msg = MSG {
        hwnd: unsafe { GetFocus() },
        message: WM_KEYDOWN,
        wParam: WPARAM(key.0 as usize),
        ..Default::default()
    };
    unsafe {
        if !d.shortcut(&msg) && !IsDialogMessageW(d.hwnd, &msg).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn select(d: &Dialog, id: i32, index: usize) {
    let ctrl = child(d.hwnd, id);
    assert_eq!(send(ctrl, CB_SETCURSEL, index, 0), index as isize);
    send(
        d.hwnd,
        WM_COMMAND,
        (CBN_SELCHANGE as usize) << 16 | id as usize,
        ctrl.0 as isize,
    );
}

fn preview(d: &Dialog) -> AppResult<Vec<u32>> {
    let l = d.look.borrow().layout;
    let r = l.scale(l.preview());
    let mut image = Dib::new(l.px(l.w), l.px(l.h))?;
    send(
        d.hwnd,
        WM_PRINTCLIENT,
        image.dc.0 as usize,
        PRF_CLIENT as isize,
    );
    let width = image.w as usize;
    Ok(image
        .pixels()
        .chunks_exact(width)
        .skip(r.top as usize)
        .take((r.bottom - r.top) as usize)
        .flat_map(|row| row[r.left as usize..r.right as usize].iter().copied())
        .collect())
}

fn text(ctrl: HWND) -> String {
    let mut name = [0; 128];
    let n = unsafe { GetWindowTextW(ctrl, &mut name) };
    String::from_utf16_lossy(&name[..n as usize])
}

#[test]
fn private_label_editor() -> AppResult<()> {
    private_session(exercise)
}

fn exercise(owner: HWND) -> AppResult<()> {
    let root = crate::fixture::fresh_dir("settings-labels")?;
    let session = || Session::fixture(root.clone());
    let show = |prefs: &Preferences| {
        open(
            owner,
            prefs,
            &[],
            Placement::on(144, layout::rect(0, 0, 1920, 1080), None)?,
        )
    };
    let s = session();
    let d = show(&s.current())?;
    let ctrl = |id| child(d.hwnd, id);
    let family = ctrl(FAMILY);
    let points = ctrl(POINTS);
    let count = send(family, CB_GETCOUNT, 0, 0);
    assert!(count > 1);
    assert_eq!(
        send(points, CB_GETCOUNT, 0, 0),
        (MAX_LABEL_PT - MIN_LABEL_PT + 2) as isize
    );
    assert_eq!(text(family), "跟随系统");
    assert_eq!(text(points), "跟随系统");
    assert!(checked(d.hwnd, SHOW_LABELS));
    for name in ["@宋体", "Segoe MDL2 Assets", "Wingdings"] {
        let name = HSTRING::from(name);
        assert!(
            send(
                family,
                CB_FINDSTRINGEXACT,
                usize::MAX,
                name.as_ptr() as isize
            ) < 0
        );
    }
    capture(d.hwnd, "appearance-144")?;
    unsafe {
        let _ = SetFocus(Some(family));
    }
    key(&d, VK_DOWN);
    assert_eq!(send(family, CB_GETCURSEL, 0, 0), 1);
    assert_eq!(d.draft.borrow().label_font.family, Some(text(family)));
    let first = d.draft.borrow().label_font.clone();
    send(family, CB_SHOWDROPDOWN, 1, 0);
    let mut info = COMBOBOXINFO {
        cbSize: size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetComboBoxInfo(family, &mut info) }.map_err(error)?;
    capture(info.hwndList, "installed-families")?;
    key(&d, VK_DOWN);
    key(&d, VK_ESCAPE);
    assert_eq!(send(family, CB_GETDROPPEDSTATE, 0, 0), 0);
    assert_eq!(
        d.answer.get(),
        None,
        "Esc on an open dropdown must not dismiss Settings"
    );
    assert_eq!(d.draft.borrow().label_font, first);
    let find = |name: &str| {
        send(
            family,
            CB_FINDSTRINGEXACT,
            usize::MAX,
            HSTRING::from(name).as_ptr() as isize,
        )
    };
    // Exercise a real mouse selection in the owned native list, not just
    // CB_SETCURSEL / CBN_SELCHANGE. No cursor or global input is involved.
    let latin = ["Arial", "Segoe UI", "Calibri"]
        .into_iter()
        .find(|name| find(name) > 0)
        .ok_or("缺少基本拉丁字体")?;
    send(family, CB_SHOWDROPDOWN, 1, 0);
    let index = find(latin) as usize;
    send(family, CB_SETTOPINDEX, index, 0);
    let mut row = RECT::default();
    let list = info.hwndList;
    assert_ne!(
        send(list, LB_GETITEMRECT, index, (&raw mut row) as isize),
        -1
    );
    let point = (((row.top + row.bottom) / 2) << 16 | 8) as isize;
    send(list, WM_LBUTTONDOWN, 1, point);
    send(list, WM_LBUTTONUP, 0, point);
    assert_eq!(send(family, CB_GETDROPPEDSTATE, 0, 0), 0);
    assert_eq!(text(family), latin);
    assert_eq!(d.draft.borrow().label_font.family.as_deref(), Some(latin));
    println!("family: mouse selected {latin} in native dropdown");
    if let Some(index) = ["楷体", "KaiTi", "宋体", "SimSun"]
        .into_iter()
        .map(find)
        .find(|i| *i > 0)
    {
        select(&d, FAMILY, index as usize);
    }
    key(&d, VK_TAB);
    assert_eq!(unsafe { GetFocus() }, points);
    key(&d, VK_DOWN);
    assert_eq!(d.draft.borrow().label_font.points, Some(MIN_LABEL_PT));
    let small = preview(&d)?;
    key(&d, VK_END);
    assert_eq!(d.draft.borrow().label_font.points, Some(MAX_LABEL_PT));
    assert!(preview(&d)? != small);
    capture(d.hwnd, "largest-144")?;
    select(&d, POINTS, usize::from(16 - MIN_LABEL_PT + 1));
    click(ctrl(PLAIN + 1));
    let saved = LabelFont {
        family: Some(text(family)),
        points: Some(16),
    };
    assert_eq!(d.draft.borrow().label_font, saved);
    let visible = preview(&d)?;
    capture(d.hwnd, "font-preview-144")?;
    click(ctrl(SHOW_LABELS));
    assert!(preview(&d)? != visible);
    assert!(!d.draft.borrow().show_labels);
    for id in [FAMILY, POINTS, PLAIN, DARK] {
        assert!(!unsafe { IsWindowEnabled(ctrl(id)) }.as_bool());
    }
    capture(d.hwnd, "labels-hidden-144")?;
    click(ctrl(SAVE));
    s.commit(d.run(owner)?.ok_or("未保存隐藏状态")?)?;
    drop(d);
    let s = session();
    let hidden = s.current();
    assert!(!hidden.show_labels);
    assert_eq!(hidden.label_font, saved);
    let d = show(&hidden)?;
    click(child(d.hwnd, SHOW_LABELS));
    assert!(preview(&d)? == visible);
    click(child(d.hwnd, SAVE));
    s.commit(d.run(owner)?.ok_or("未保存显示状态")?)?;
    drop(d);
    let s = session();
    assert!(s.current().show_labels);
    let d = show(&s.current())?;
    select(&d, FAMILY, 0);
    assert_eq!(
        d.draft.borrow().label_font,
        LabelFont {
            family: None,
            points: Some(16)
        }
    );
    select(&d, POINTS, 0);
    assert_eq!(d.draft.borrow().label_font, LabelFont::default());
    click(child(d.hwnd, CANCEL));
    assert_eq!(d.run(owner)?, None);
    assert_eq!(session().current().label_font, saved);
    drop(d);

    let d = open(
        owner,
        &s.current(),
        &[],
        Placement::on(144, layout::rect(0, 0, 600, 590), None)?,
    )?;
    capture(d.hwnd, "compact-preview-144")?;
    select(&d, POINTS, 0);
    assert_eq!(d.draft.borrow().label_font.family, saved.family);
    select(&d, FAMILY, 0);
    click(child(d.hwnd, SAVE));
    s.commit(d.run(owner)?.ok_or("未保存跟随系统")?)?;
    assert_eq!(session().current().label_font, LabelFont::default());
    drop(d);

    let mut absent = s.current();
    absent.label_font.family = Some("IconLayer Absent Face".into());
    let d = show(&absent)?;
    assert!(text(child(d.hwnd, FAMILY)).starts_with("不可用，跟随系统"));
    assert!(preview(&d)? == preview(&*show(&s.current())?)?);
    capture(d.hwnd, "missing-font-144")?;
    click(child(d.hwnd, SAVE));
    assert_eq!(d.run(owner)?, Some(absent));
    println!(
        "{} GDI families={} selected={saved:?} 6..24 pt, Esc rollback, preview pixels, hide/save/reopen, cancel, defaults, missing family: ok",
        crate::fixture::evidence(&root),
        count - 1
    );
    Ok(())
}

#[test]
fn private_theme_preview() -> AppResult<()> {
    private_session(|owner| {
        let d = open(
            owner,
            &Preferences::default(),
            &fixture(),
            Placement::on(120, layout::rect(0, 0, 1600, 900), None)?,
        )?;
        let pick = |id| click(child(d.hwnd, id));
        d.look.borrow_mut().contrast = false;
        d.motion.test_clock(false, true);
        let original = preview(&d)?;
        pick(THEME);
        let card = |id| -> AppResult<Vec<u32>> {
            let mut r = RECT::default();
            let hwnd = child(d.hwnd, id);
            unsafe { GetClientRect(hwnd, &mut r) }.map_err(error)?;
            let mut dib = Dib::new(r.right, r.bottom)?;
            send(hwnd, WM_PRINT, dib.dc.0 as _, PRF_CLIENT as _);
            Ok(dib.pixels().to_vec())
        };
        // Inspect the actual WM_PRINT output, not a parallel thumbnail model.
        for design in Design::ALL {
            choose_design(&d, design);
            // Keep keyboard focus off the card in both renderings.
            pick(WINDOWS_MENU);
            let pixels = card(FIRST_THEME + design.theme() as i32)?;
            let contains = |rgb| pixels.iter().any(|pixel| pixel & 0xffffff == rgb);
            assert!(
                contains(design.definition().preview.colors[0]),
                "{design:?}: sky"
            );
            for color in [0xffc443, 0x3478da, 0x21966e] {
                assert!(contains(color), "{design:?}: shelf icon {color:x}");
            }
            pick(CUSTOM_MENU);
            assert!(
                pixels == card(FIRST_THEME + design.theme() as i32)?,
                "renderer changed {design:?} card"
            );
            pick(WINDOWS_MENU);
        }
        choose_design(&d, Design::Day);
        let day = card(DEFAULT_THEME)?;
        pick(NIGHT);
        let night_radio = child(d.hwnd, NIGHT);
        assert_eq!(unsafe { GetFocus() }, night_radio);
        let night = card(DEFAULT_THEME)?;
        assert!(day != night);
        pick(NATIVE);
        assert!(night != card(DEFAULT_THEME)?);
        pick(DEFAULT_THEME);
        assert!(checked(d.hwnd, DEFAULT_THEME) && checked(d.hwnd, NIGHT));
        assert_eq!(d.draft.borrow().mode, Mode::Custom);
        // Match the first night capture: WM_PRINT draws a focus ring on
        // the focused card when Windows shows keyboard cues.
        unsafe {
            let _ = SetFocus(Some(night_radio));
        }
        assert_eq!(unsafe { GetFocus() }, night_radio);
        assert!(night == card(DEFAULT_THEME)?);
        pick(APPEAR);
        assert!(preview(&d)? != original);
        pick(THEME);
        pick(DAY);
        pick(APPEAR);
        assert!(preview(&d)? == original);
        pick(LARGE);
        assert!(preview(&d)? != original);
        Ok(())
    })
}

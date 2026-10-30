use super::*;
pub(super) fn build(window: &Window<'_>, editor: &Editor, draft: &SettingsDraft) -> AppResult<()> {
    let mut controls = [null_mut(); 5];
    let mut pages = vec![Vec::new(); SettingsPage::ALL.len()];
    for (index, (label, value)) in [
        ("启用桌面整理", draft.enabled),
        ("显示盒子", draft.shown),
        ("启用全局快捷键", draft.hotkey),
        ("登录后自动启动", draft.startup.unwrap_or(false)),
        ("空白双击显隐桌面", draft.double_click_desktop),
    ]
    .into_iter()
    .enumerate()
    {
        let page = [0, 0, 2, 3, 0][index];
        let y = match index {
            1 => 108,
            4 => 150,
            _ => 66,
        };
        controls[index] = window.control(
            "BUTTON",
            label,
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
            10 + index,
            [194, y, 498, 28],
        )?;
        set_checked(controls[index], value);
        pages[page].push(controls[index]);
    }
    pages[0].push(window.control(
        "STATIC",
        "隐藏盒子保留布局和分组。",
        0,
        0,
        [196, 200, 480, 36],
    )?);
    pages[1].push(window.control("STATIC", "动画帧率", 0, 0, [194, 68, 140, 28])?);
    let frame = window.control(
        "COMBOBOX",
        "",
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
        20,
        [350, 64, 230, 160],
    )?;
    pages[1].push(frame);
    for (index, rate) in crate::domain::preferences::FrameRate::ALL
        .into_iter()
        .enumerate()
    {
        unsafe {
            SendMessageW(
                frame,
                CB_ADDSTRING,
                0,
                wide(&format!("{} 帧/秒", rate.fps())).as_ptr() as isize,
            );
            if rate == draft.animation_fps {
                SendMessageW(frame, CB_SETCURSEL, index, 0);
            }
        }
    }
    pages[1].push(window.control(
        "STATIC",
        "仅动画期间刷新；静止时不持续绘制。\r\n盒子的透明度、穿透和布局可在各盒右键设置。",
        0,
        0,
        [196, 120, 492, 66],
    )?);
    pages[3].push(window.control("STATIC", &draft.startup_note, 0, 0, [196, 110, 492, 120])?);
    let rows = hotkey_rows::Rows::create(window, &draft.shortcuts, &mut pages[2])?;
    let layers = layers::Layers::create(window, draft, &mut pages[4])?;
    let docks = docks::Docks::create(window, draft, &mut pages[5])?;
    let appearance = appearance::AppearanceEditor::create(
        window,
        &draft.appearance,
        &mut pages[6],
        editor.theme_service.is_some(),
    )?;
    editor.controls.set(controls);
    editor.frame_rate.set(frame);
    *editor.hotkeys.borrow_mut() = Some(rows);
    *editor.layers.borrow_mut() = Some(layers);
    *editor.docks.borrow_mut() = Some(docks);
    *editor.appearance.borrow_mut() = Some(appearance);
    *editor.pages.borrow_mut() = pages;
    unsafe {
        EnableWindow(controls[1], draft.enabled as i32);
        EnableWindow(controls[3], draft.startup.is_some() as i32);
    }
    editor.enable_shortcuts();
    Ok(())
}

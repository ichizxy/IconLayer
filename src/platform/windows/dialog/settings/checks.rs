use super::*;
use crate::domain::shortcuts::{Chord, Key, ShortcutAction, Shortcuts};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
pub(super) fn run(
    window: &Window<'_>,
    editor: &Editor,
    draft: &SettingsDraft,
    theme_check: Option<&theme_transfer::checks::Fixture>,
) -> AppResult<()> {
    for page in SettingsPage::ALL {
        editor.select_page(page);
        if editor.page.get() != page {
            return Err("设置目录切换未生效".into());
        }
        for (index, controls) in editor.pages.borrow().iter().enumerate() {
            for control in controls {
                let shown =
                    unsafe { GetWindowLongPtrW(*control, GWL_STYLE) } as u32 & WS_VISIBLE != 0;
                if shown != (index == page.index()) {
                    return Err("隐藏设置页仍显示控件或当前页缺失".into());
                }
            }
        }
        window.verify_layout()?;
        if checked(editor.controls.get()[4]) != draft.double_click_desktop {
            return Err("DPI/目录切换改变了空白双击草稿".into());
        }
        if editor.shortcuts()? != draft.shortcuts {
            return Err("DPI/目录切换改变了快捷键草稿".into());
        }
        if editor
            .layers
            .borrow()
            .as_ref()
            .ok_or("没有层序草稿")?
            .read()
            != draft.layers
        {
            return Err("DPI/目录切换改变了盒子层序草稿".into());
        }
        if editor
            .docks
            .borrow()
            .as_ref()
            .ok_or("Dock 草稿不存在")?
            .read()?
            != draft.docks
        {
            return Err("DPI/目录切换改变了 Dock 草稿".into());
        }
    }
    check_layers(window, editor, draft)?;
    check_docks(window, editor, draft)?;
    appearance::checks::run(window, editor, draft)?;
    if let Some(fixture) = theme_check {
        theme_transfer::checks::run(window, editor, fixture)?;
    }
    let mut bindings = Shortcuts {
        open_settings: Some(Chord {
            win: true,
            key: Key::Function(20),
            ..Default::default()
        }),
        ..Default::default()
    };
    let rows = editor.hotkeys.borrow();
    let rows = rows.as_ref().ok_or("没有快捷键行")?;
    rows.write(&bindings);
    if rows.read()? != bindings {
        return Err("原生热键录入没有保留 Win/组合键".into());
    }
    bindings.open_settings = bindings.toggle_boxes;
    rows.write(&bindings);
    if rows.read().is_ok() {
        return Err("原生设置没有识别重复快捷键".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
    }
    if editor.done.get()
        || editor.accepted.get()
        || !window::text(editor.error.get()).contains("同时用于")
    {
        return Err("保存按钮没有阻止重复快捷键并显示原因".into());
    }
    rows.write(&draft.shortcuts);
    rows.clear(
        ShortcutAction::ALL
            .iter()
            .position(|a| *a == ShortcutAction::ToggleBoxes)
            .unwrap(),
    );
    if rows.read()?.toggle_boxes.is_some() {
        return Err("清除快捷键未生效".into());
    }
    rows.write(&draft.shortcuts);
    set_checked(editor.controls.get()[2], false);
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, hotkey_rows::RESTORE, 0);
    }
    if rows.read()? != Shortcuts::default() || !checked(editor.controls.get()[2]) {
        return Err("恢复默认按钮没有重置快捷键和启用开关".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, IDCANCEL as usize, 0);
    }
    if editor.accepted.get() {
        return Err("取消设置仍接受了草稿".into());
    }
    Ok(())
}

fn check_docks(window: &Window<'_>, editor: &Editor, draft: &SettingsDraft) -> AppResult<()> {
    let rows = editor.docks.borrow();
    let rows = rows.as_ref().ok_or("没有 Dock 控件")?;
    let selector = unsafe { GetDlgItem(window.handle, docks::CHOOSE as i32) };
    let size = unsafe {
        GetDlgItem(
            window.handle,
            super::super::dock::controls::ENABLE as i32 + 4,
        )
    };
    let choose = |index| unsafe {
        SendMessageW(selector, CB_SETCURSEL, index, 0);
        SendMessageW(
            window.handle,
            WM_COMMAND,
            ((CBN_SELCHANGE as usize) << 16) | docks::CHOOSE,
            0,
        );
    };
    choose(1);
    unsafe {
        SetWindowTextW(size, wide("96").as_ptr());
    }
    let changed = rows.read()?;
    if changed[0] != draft.docks[0]
        || changed[1].id != u64::MAX
        || changed[1].draft.options.as_ref().unwrap().icon_size != 96
        || changed[1].draft.opacity != 1
    {
        return Err("同名 Dock 草稿身份/不透明度精度丢失".into());
    }
    unsafe {
        SetWindowTextW(size, wide("0").as_ptr());
        SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
    }
    if editor.done.get() || editor.accepted.get() || window::text(editor.error.get()).is_empty() {
        return Err("主设置未阻止非法 Dock 配置".into());
    }
    choose(0);
    if unsafe { SendMessageW(selector, CB_GETCURSEL, 0, 0) } != 1 {
        return Err("非法 Dock 编辑在换页时被丢弃".into());
    }
    unsafe {
        SetWindowTextW(size, wide("64").as_ptr());
    }
    choose(0);
    if rows.read()? != draft.docks {
        return Err("Dock 草稿换回时未保留各盒设置".into());
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, docks::RESET, 0);
    }
    if rows.read()?[0].draft.options != Some(Default::default()) {
        return Err("主设置 Dock 默认按钮未生效".into());
    }
    Ok(())
}

fn check_layers(window: &Window<'_>, editor: &Editor, draft: &SettingsDraft) -> AppResult<()> {
    let stored = editor.layers.borrow();
    let rows = stored.as_ref().ok_or("没有层序列表")?;
    if draft.layers.len() < 2 {
        return Err("层序夹具需要两个盒子".into());
    }
    // Own WM_COMMAND enters the real button handler; no global input injection.
    let mut reversed = draft.layers.clone();
    reversed.reverse();
    for offset in [3, 2, 1, 0] {
        unsafe {
            SendMessageW(
                rows.list,
                LB_SETCURSEL,
                if offset == 0 || offset == 2 { 1 } else { 0 },
                0,
            );
        }
        unsafe {
            SendMessageW(window.handle, WM_COMMAND, layers::FIRST + offset, 0);
        }
        if rows.read() != reversed {
            return Err("层序编辑按钮顺序错误".into());
        }
        unsafe {
            SendMessageW(window.handle, WM_COMMAND, layers::FIRST + 4, 0);
        }
        if rows.read() != draft.layers {
            return Err("恢复默认层序错误".into());
        }
    }
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, layers::FIRST + 4, 0);
    }
    if rows.read() != draft.layers
        || !rows
            .buttons
            .iter()
            .all(|button| unsafe { IsWindowEnabled(*button) } != 0)
    {
        return Err("默认层序/可用按钮未恢复".into());
    }
    Ok(())
}

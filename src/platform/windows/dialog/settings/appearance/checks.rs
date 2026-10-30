use super::*;
pub(in crate::platform::windows::dialog::settings) fn run(
    window: &Window<'_>,
    editor: &Editor,
    draft: &SettingsDraft,
) -> AppResult<()> {
    let held = editor.appearance.borrow();
    let view = held.as_ref().ok_or("外观编辑未就绪")?;
    if view.read() != Ok(draft.appearance.clone()) {
        return Err("外观草稿在 DPI/页切换后改变".into());
    }
    let selector = unsafe { GetDlgItem(window.handle, CHOOSE as i32) };
    let body = unsafe { GetDlgItem(window.handle, 1801) };
    let choose = |index| unsafe {
        SendMessageW(selector, CB_SETCURSEL, index, 0);
        SendMessageW(
            window.handle,
            WM_COMMAND,
            ((CBN_SELCHANGE as usize) << 16) | CHOOSE,
            0,
        );
    };
    choose(2);
    unsafe {
        SetWindowTextW(body, wide("#ABCD00").as_ptr());
    }
    let changed = view.read()?;
    if changed.boxes[0] != draft.appearance.boxes[0]
        || changed.boxes[1].id != u64::MAX
        || changed.boxes[1].value.as_ref().unwrap().body.color.hex() != "#ABCD00"
        || changed.boxes[1].value.as_ref().unwrap().body.opacity != 1
    {
        return Err("外观同名盒子身份、颜色或原精度丢失".into());
    }
    unsafe {
        SetWindowTextW(GetDlgItem(window.handle, 1806), wide("0").as_ptr());
    }
    if view.read()?.boxes[1].value.as_ref().unwrap().body.opacity != 0 {
        return Err("外观显式输入零仍保留原精度".into());
    }
    unsafe {
        SetWindowTextW(body, wide("#oops").as_ptr());
        SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
    }
    if editor.done.get() || editor.accepted.get() || window::text(editor.error.get()).is_empty() {
        return Err("非法外观没有阻止保存/显示原因".into());
    }
    choose(0);
    if unsafe { SendMessageW(selector, CB_GETCURSEL, 0, 0) } != 2 {
        return Err("非法颜色换目标时丢失草稿".into());
    }
    unsafe {
        SetWindowTextW(body, wide("#ABCD00").as_ptr());
        SendMessageW(window.handle, WM_COMMAND, 1703, 0);
    }
    if view.read()?.boxes[1].value.is_some() {
        return Err("继承统一没有清除单盒覆盖".into());
    }
    choose(0);
    unsafe {
        SendMessageW(window.handle, WM_COMMAND, 1702, 0);
        SendMessageW(window.handle, WM_COMMAND, 1704, 0);
    }
    let uniform = view.read()?;
    if uniform.global != crate::domain::appearance::Appearance::light()
        || uniform.boxes.iter().any(|b| b.value.is_some())
    {
        return Err("统一应用全部未清除覆盖或颜色错误".into());
    }
    Ok(())
}

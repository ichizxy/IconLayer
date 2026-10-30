use super::*;
use crate::application::workspace::DisplayEdit;

pub(super) fn run(manager: &RefCell<Manager>, id: GroupId) -> AppResult<()> {
    commands::apply(
        &mut manager.borrow_mut(),
        commands::Edit::Action(Action::Display(id, DisplayEdit::FreeLayout(true))),
    )?;
    let source = manager.borrow().boxes[&id].clone();
    let (window, start, end, before) = {
        let state = source.borrow();
        let r = state.view.item_rect(&state.app, 0);
        let point = (r.x + state.view.px(12), r.y + state.view.px(12));
        (
            state.front,
            point,
            (point.0 + state.view.px(37), point.1 + state.view.px(21)),
            state.app.presentation.free.clone(),
        )
    };
    let packed = |p: (i32, i32)| ((p.1 as u16 as usize) << 16 | p.0 as u16 as usize) as isize;
    // Local messages exercise the actual handlers, not global mouse injection.
    unsafe {
        SendMessageW(window, WM_LBUTTONDOWN, 1, packed(start));
        SendMessageW(window, WM_MOUSEMOVE, 1, packed(end));
    }
    if source.borrow().free_move.is_none()
        || source.borrow().app.free_preview.is_none()
        || manager.borrow().model.config().presentation[&id].free != before
    {
        return Err("自由布局未建立纯预览或过早写入配置".into());
    }
    unsafe {
        SendMessageW(window, WM_KEYDOWN, VK_ESCAPE as usize, 0);
    }
    if source.borrow().app.free_preview.is_some() || source.borrow().free_move.is_some() {
        return Err("Esc 未取消自由布局".into());
    }
    unsafe {
        SendMessageW(window, WM_LBUTTONDOWN, 1, packed(start));
        SendMessageW(window, WM_MOUSEMOVE, 1, packed(end));
        SendMessageW(window, WM_CAPTURECHANGED, 0, 0);
    }
    if source.borrow().app.free_preview.is_some() || source.borrow().free_move.is_some() {
        return Err("失去捕获未取消自由布局".into());
    }
    unsafe {
        SendMessageW(window, WM_LBUTTONDOWN, 1, packed(start));
        SendMessageW(window, WM_MOUSEMOVE, 1, packed(end));
        SendMessageW(window, WM_LBUTTONUP, 0, packed(end));
    }
    commands::drain(manager);
    let after = manager.borrow().model.config().presentation[&id]
        .free
        .clone();
    if after == before
        || source.borrow().app.presentation.free != after
        || source.borrow().app.free_preview.is_some()
    {
        return Err("自由布局松手提交未同步模型和窗口".into());
    }
    manager.borrow_mut().undo()?;
    if source.borrow().app.presentation.free != before {
        return Err("自由布局撤销未恢复".into());
    }
    // A refreshed projection cancels an in-flight preview rather than applying
    // its delayed mouse-up to an unrelated model revision.
    unsafe {
        SendMessageW(window, WM_LBUTTONDOWN, 1, packed(start));
        SendMessageW(window, WM_MOUSEMOVE, 1, packed(end));
    }
    manager.borrow_mut().sync_boxes(false)?;
    unsafe {
        SendMessageW(window, WM_LBUTTONUP, 0, packed(end));
    }
    commands::drain(manager);
    if manager.borrow().model.config().presentation[&id].free != before {
        return Err("刷新后的旧拖动被错误提交".into());
    }
    commands::apply(
        &mut manager.borrow_mut(),
        commands::Edit::Action(Action::Display(id, DisplayEdit::FreeLayout(false))),
    )?;
    println!(
        "{}",
        serde_json::json!({"free_layout":"passed", "preview_without_config_write":true,"escape_cancel":true,"capture_cancel":true,"commit_and_undo":true,"refresh_rejects_old_drag":true,"global_input_injected":false,"physical_gestures":"not tested"})
    );
    Ok(())
}

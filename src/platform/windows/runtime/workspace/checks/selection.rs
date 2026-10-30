use super::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT};

fn send(cell: &RefCell<State>, message: u32, keys: usize, x: i32, y: i32) {
    let window = cell.borrow().front;
    let point = (x as u16 as usize | ((y as u16 as usize) << 16)) as isize;
    // SAFETY: our live test window on this UI thread, only pointer-free mouse
    // messages. Does not inject global input, open items or start OLE transfers.
    unsafe { SendMessageW(window, message, keys, point) };
}

fn item(cell: &RefCell<State>, index: usize) -> (i32, i32) {
    let state = cell.borrow();
    let rect = state.view.item_rect(&state.app, index);
    (rect.x + 4, rect.y + 4)
}

fn down(cell: &RefCell<State>, index: usize, control: bool) {
    let (x, y) = item(cell, index);
    let keys = MK_LBUTTON.0 | if control { MK_CONTROL.0 } else { 0 };
    send(cell, WM_LBUTTONDOWN, keys as usize, x, y);
}

fn up(cell: &RefCell<State>, index: usize) {
    let (x, y) = item(cell, index);
    send(cell, WM_LBUTTONUP, 0, x, y);
}

fn selected(cell: &RefCell<State>, expected: &[usize]) -> AppResult<()> {
    if cell.borrow().app.selected != expected {
        return Err(format!(
            "跨盒子选中状态不符：预期 {expected:?}，实际 {:?}",
            cell.borrow().app.selected
        )
        .into());
    }
    Ok(())
}

pub(super) fn run(manager: &RefCell<Manager>) -> AppResult<()> {
    let boxes: Vec<_> = manager.borrow().boxes.values().take(2).cloned().collect();
    if boxes.len() != 2 {
        return Err("选中检查需要两个盒子".into());
    }
    let items: Vec<_> = manager
        .borrow()
        .model
        .project()
        .into_iter()
        .flat_map(|g| g.items)
        .take(3)
        .collect();
    if items.len() < 3 {
        return Err("选中检查需要至少三个工程夹具项目".into());
    }
    let layouts: Vec<_> = boxes
        .iter()
        .map(|cell| cell.borrow().app.layout.clone())
        .collect();
    for cell in &boxes {
        let mut state = cell.borrow_mut();
        state.app.items = items.clone();
        state.app.selected.clear();
        state.app.selection_anchor = None;
        state.app.layout.collapsed = false;
        state.app.layout.pass_blank = false;
        state.app.set_scroll_position(0.0);
        state.redraw();
    }
    let first = &boxes[0];
    let second = &boxes[1];
    let result = (|| -> AppResult<()> {
        down(first, 0, false);
        up(first, 0);
        down(first, 1, true);
        up(first, 1);
        selected(first, &[0, 1])?;
        // Pressing an already selected member preserves the complete drag set.
        down(first, 0, false);
        selected(first, &[0, 1])?;
        if first
            .borrow()
            .pending_item_drag
            .as_ref()
            .map(|drag| drag.targets.len())
            != Some(2)
        {
            return Err("焦点切换破坏了多项拖动准备".into());
        }
        // Cross-box Ctrl click extends the global selection; duplicate targets
        // shown in multiple boxes are included only once in a drag/menu snapshot.
        send(first, WM_CANCELMODE, 0, 0, 0);
        down(second, 2, true);
        up(second, 2);
        selected(first, &[0, 1])?;
        selected(second, &[2])?;
        down(second, 2, false);
        if second
            .borrow()
            .pending_item_drag
            .as_ref()
            .map(|drag| drag.targets.len())
            != Some(3)
        {
            return Err("跨盒子拖动没有包含全部所选项目".into());
        }
        send(second, WM_CANCELMODE, 0, 0, 0);
        down(second, 2, true);
        up(second, 2);
        selected(first, &[0, 1])?;
        selected(second, &[])?;
        down(second, 2, true);
        up(second, 2);
        down(second, 0, true);
        if second
            .borrow()
            .pending_item_drag
            .as_ref()
            .map(|drag| drag.targets.len())
            != Some(3)
        {
            return Err("跨盒子重复引用未去重".into());
        }
        up(second, 0);
        let (x, y) = item(second, 2);
        send(second, WM_RBUTTONDOWN, 0, x, y);
        selected(first, &[0, 1])?;
        selected(second, &[2, 0])?;
        let (x, y) = item(first, 2);
        send(first, WM_RBUTTONDOWN, 0, x, y);
        selected(first, &[2])?;
        selected(second, &[])?;
        for (end, expected) in [(0, vec![0, 1, 2]), (1, vec![1, 2])] {
            let (x, y) = item(first, end);
            send(
                first,
                WM_LBUTTONDOWN,
                (MK_LBUTTON | MK_SHIFT).0 as usize,
                x,
                y,
            );
            up(first, end);
            selected(first, &expected)?;
            if first.borrow().app.selection_anchor != Some(2) {
                return Err("连续 Shift 选择移动了起点".into());
            }
        }
        down(second, 0, true);
        up(second, 0);
        let (x, y) = item(first, 0);
        send(
            first,
            WM_LBUTTONDOWN,
            (MK_LBUTTON | MK_SHIFT | MK_CONTROL).0 as usize,
            x,
            y,
        );
        up(first, 0);
        selected(first, &[1, 2, 0])?;
        selected(second, &[0])?;
        // A normal click in the current box still reduces its multiple selection.
        down(first, 0, false);
        up(first, 0);
        selected(first, &[0])?;
        selected(second, &[])?;
        let (x, y) = {
            let s = first.borrow();
            (s.view.px(8), s.view.px(48))
        };
        send(first, WM_LBUTTONDOWN, MK_LBUTTON.0 as usize, x, y);
        selected(first, &[])?;
        let (x, y) = {
            let s = first.borrow();
            let r = s.view.item_rect(&s.app, 1);
            (r.x + r.width - 1, r.y + r.height - 1)
        };
        send(first, WM_MOUSEMOVE, MK_LBUTTON.0 as usize, x, y);
        selected(first, &[0, 1])?;
        send(first, WM_LBUTTONUP, 0, x, y);
        // Hover/wheel and excluded blank pixels must not transfer ownership.
        let (x, y) = item(second, 0);
        send(second, WM_MOUSEMOVE, 0, x, y);
        send(second, WM_MOUSEWHEEL, 120 << 16, x, y);
        second.borrow_mut().app.layout.pass_blank = true;
        let (x, y) = {
            let s = second.borrow();
            (s.view.px(8), s.view.px(48))
        };
        send(second, WM_LBUTTONDOWN, 0, x, y);
        selected(first, &[0, 1])?;
        selected(second, &[])?;
        // Failed reentrant/unknown targets cannot partially clear the old selection.
        let port = manager.borrow().port.clone();
        let target = second.borrow().group_id;
        let held = first.borrow_mut();
        if port.claim_selection(target, false) || port.claim_selection(u64::MAX, false) {
            return Err("繁忙或不存在的盒子错误转移了选中状态".into());
        }
        drop(held);
        selected(first, &[0, 1])?;
        down(second, 0, false);
        up(second, 0);
        selected(first, &[])?;
        selected(second, &[0])?;
        super::selection_keys::run(first, second)?;
        Ok(())
    })();
    for (cell, layout) in boxes.iter().zip(layouts) {
        send(cell, WM_CANCELMODE, 0, 0, 0);
        let mut state = cell.borrow_mut();
        state.app.selected.clear();
        state.app.selection_anchor = None;
        state.app.layout = layout;
    }
    manager.borrow_mut().sync_boxes(true)?;
    result?;
    println!(
        "{}",
        serde_json::json!({
            "workspace_selection":"passed", "plain_click_replaces_global_selection":true,
            "cross_box_ctrl":true, "shift_range_and_ctrl_shift":true,
            "same_box_ctrl_and_marquee":true, "right_click":true,
            "pending_multidrag_preserved":true, "hover_wheel_passthrough_unchanged":true,
            "reentrant_transfer_atomic":true, "global_input_injected":false
        })
    );
    Ok(())
}

use super::*;
use crate::application::history::SelectionSnapshot;
use commands::Edit;
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT};

fn pointer(cell: &RefCell<State>, message: u32, keys: u32, point: (i32, i32)) {
    let window = cell.borrow().front;
    let position = (point.0 as u16 as usize | ((point.1 as u16 as usize) << 16)) as isize;
    // SAFETY: synchronous messages to our own live test HWND on this UI thread.
    unsafe { SendMessageW(window, message, keys as usize, position) };
}

fn click(manager: &RefCell<Manager>, cell: &RefCell<State>, index: usize, modifiers: u32) {
    let point = {
        let state = cell.borrow();
        let rect = state.view.item_rect(&state.app, index);
        (rect.x + 4, rect.y + 4)
    };
    pointer(cell, WM_LBUTTONDOWN, MK_LBUTTON.0 | modifiers, point);
    pointer(cell, WM_LBUTTONUP, modifiers, point);
    commands::drain(manager);
}

struct KeyboardState([u8; 256]);
impl Drop for KeyboardState {
    fn drop(&mut self) {
        // Restore only this test thread's input-state table, including failures.
        unsafe { SetKeyboardState(self.0.as_ptr()) };
    }
}
fn key(window: HWND, control: bool, shift: bool) -> AppResult<()> {
    let mut saved = KeyboardState([0; 256]);
    unsafe {
        if GetKeyboardState(saved.0.as_mut_ptr()) == 0 {
            return Err("无法保存测试线程键盘状态".into());
        }
        let mut keys = saved.0;
        keys[VK_CONTROL as usize] = if control { 0x80 } else { 0 };
        keys[VK_SHIFT as usize] = if shift { 0x80 } else { 0 };
        keys[VK_MENU as usize] = 0;
        if SetKeyboardState(keys.as_ptr()) == 0 {
            return Err("无法设置测试线程键盘状态".into());
        }
        // SetKeyboardState does not inject global input. No SendInput/hook or
        // AttachThreadInput is used; the only message target is our own window.
        SendMessageW(window, WM_KEYDOWN, b'Z' as usize, 1);
    }
    Ok(())
}

fn undo_key(manager: &RefCell<Manager>) -> AppResult<()> {
    let focus = unsafe { GetFocus() };
    if !manager
        .borrow()
        .boxes
        .values()
        .any(|c| c.borrow().front == focus)
    {
        return Err("测试盒子没有键盘焦点".into());
    }
    key(focus, true, false)?;
    commands::drain(manager);
    Ok(())
}

fn expect_selection(manager: &RefCell<Manager>, expected: &SelectionSnapshot) -> AppResult<()> {
    let actual = manager.borrow().selection_snapshot()?;
    if &actual != expected {
        return Err(format!("撤销未恢复选择及范围起点：{actual:?} / {expected:?}").into());
    }
    Ok(())
}

pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let result = (|| -> AppResult<()> {
        {
            let mut manager = cell.borrow_mut();
            manager.port.queue.borrow_mut().clear();
            manager.pending_selection = None;
            manager.deferred_selection.clear();
            manager.history.clear();
            for state in manager.boxes.values() {
                let mut state = state.borrow_mut();
                state.app.selected.clear();
                state.app.selection_anchor = None;
            }
        }
        let boxes: Vec<_> = cell.borrow().boxes.values().take(2).cloned().collect();
        let items: Vec<_> = cell
            .borrow()
            .model
            .project()
            .into_iter()
            .flat_map(|g| g.items)
            .take(3)
            .collect();
        if boxes.len() < 2 || items.len() < 3 {
            return Err("撤销检查需要两个盒子和三个夹具项目".into());
        }
        for state in &boxes {
            let mut state = state.borrow_mut();
            state.app.items = items.clone();
            state.app.layout.collapsed = false;
            state.app.layout.pass_blank = false;
            state.app.set_scroll_position(0.0);
            state.redraw();
        }
        cell.borrow_mut().capture_layouts()?;
        click(cell, &boxes[0], 0, 0);
        let first = cell.borrow().selection_snapshot()?;
        click(cell, &boxes[1], 1, MK_CONTROL.0);
        let cross = cell.borrow().selection_snapshot()?;
        click(cell, &boxes[1], 2, MK_SHIFT.0);
        if cell.borrow().history.len() != 3 {
            return Err("一次选择手势应只记录一次撤销".into());
        }
        let active = boxes[1].borrow().front;
        let inactive = boxes[0].borrow().front;
        key(active, false, false)?;
        key(active, true, true)?;
        key(inactive, true, false)?;
        commands::drain(cell);
        if cell.borrow().history.len() != 3 {
            return Err("非 Ctrl+Z 或无焦点窗口错误消耗撤销历史".into());
        }
        undo_key(cell)?;
        expect_selection(cell, &cross)?;
        undo_key(cell)?;
        expect_selection(cell, &first)?;
        undo_key(cell)?;
        expect_selection(cell, &SelectionSnapshot::new())?;

        // Many move events in a marquee must still produce a single undo step.
        let blank = {
            let s = boxes[0].borrow();
            (s.view.px(8), s.view.px(48))
        };
        pointer(&boxes[0], WM_LBUTTONDOWN, MK_LBUTTON.0, blank);
        for index in [0, 1, 0, 2, 1] {
            let p = {
                let s = boxes[0].borrow();
                let r = s.view.item_rect(&s.app, index);
                (r.x + r.width - 1, r.y + r.height - 1)
            };
            pointer(&boxes[0], WM_MOUSEMOVE, MK_LBUTTON.0, p);
        }
        pointer(&boxes[0], WM_LBUTTONUP, 0, blank);
        commands::drain(cell);
        if cell.borrow().history.len() != 1 || boxes[0].borrow().app.selected.len() != 2 {
            return Err("框选未合并成一次撤销".into());
        }
        undo_key(cell)?;
        expect_selection(cell, &SelectionSnapshot::new())?;

        // Return to real read-only fixture projections for organization checks.
        {
            let mut manager = cell.borrow_mut();
            manager.model = saved.clone();
            for group in &saved.config().groups {
                manager.boxes[&group.id].borrow_mut().app.layout = group.layout.clone();
            }
            manager.sync_boxes(false)?;
            manager.capture_layouts()?;
        }
        let baseline = serde_json::to_value(cell.borrow().model.config())?;
        let source = cell
            .borrow()
            .boxes
            .values()
            .find(|s| !s.borrow().app.items.is_empty())
            .cloned()
            .ok_or("没有夹具")?;
        click(cell, &source, 0, 0);
        let selected = cell.borrow().selection_snapshot()?;
        let target = source.borrow().app.items[0].target.clone();
        let original_file = target
            .file_path()
            .filter(|p| p.is_file())
            .map(std::fs::read)
            .transpose()?;
        commands::apply(
            &mut cell.borrow_mut(),
            Edit::Create("撤销临时盒子".into(), GroupKind::Classification),
        )?;
        let id = *cell.borrow().boxes.keys().max().unwrap();
        let port = cell.borrow().port.clone();
        port.map_drop(std::slice::from_ref(&target), id)?;
        if cell.borrow().boxes[&id]
            .borrow()
            .app
            .items
            .iter()
            .all(|item| item.target != target)
        {
            return Err("撤销夹具映射未提交".into());
        }
        undo_key(cell)?;
        expect_selection(cell, &selected)?;
        if cell
            .borrow()
            .model
            .config()
            .classify(&source.borrow().app.items[0])
            == id
        {
            return Err("撤销没有恢复原归属".into());
        }

        commands::apply(
            &mut cell.borrow_mut(),
            Edit::Rename(id, "撤销重命名".into()),
        )?;
        undo_key(cell)?;
        if cell.borrow().boxes[&id].borrow().app.title != "撤销临时盒子" {
            return Err("撤销未恢复名称".into());
        }
        let before_layout = cell.borrow().boxes[&id].borrow().app.layout.clone();
        let new_box = cell.borrow().boxes[&id].clone();
        {
            let mut state = new_box.borrow_mut();
            state.app.layout.rect.x += 16;
            state.app.layout.collapsed = true;
            state.app.layout.opacity = 180;
            state.app.layout.pass_blank = true;
            state.schedule_save();
        }
        commands::drain(cell);
        undo_key(cell)?;
        if serde_json::to_value(&new_box.borrow().app.layout)?
            != serde_json::to_value(&before_layout)?
        {
            return Err("撤销未恢复移动/折叠/透明度/穿透布局".into());
        }
        let rules = cell.borrow().model.config().rules.clone();
        commands::apply(&mut cell.borrow_mut(), Edit::Rules(Vec::new()))?;
        undo_key(cell)?;
        if serde_json::to_value(&cell.borrow().model.config().rules)?
            != serde_json::to_value(&rules)?
        {
            return Err("撤销未恢复规则".into());
        }
        // Removing the focused box must leave a live local keyboard target.
        unsafe { SetFocus(new_box.borrow().front) };
        commands::apply(&mut cell.borrow_mut(), Edit::Action(Action::Remove(id)))?;
        undo_key(cell)?;
        if !cell.borrow().boxes.contains_key(&id) {
            return Err("撤销未重建已删除盒子".into());
        }
        undo_key(cell)?; // undo creation
        if cell.borrow().boxes.contains_key(&id)
            || serde_json::to_value(cell.borrow().model.config())? != baseline
        {
            return Err("连续撤销未恢复完整整理配置".into());
        }
        undo_key(cell)?; // undo first selection
        expect_selection(cell, &SelectionSnapshot::new())?;
        if !cell.borrow().history.is_empty() || cell.borrow_mut().undo().is_ok() {
            return Err("空历史边界错误".into());
        }
        if let (Some(path), Some(bytes)) = (target.file_path(), original_file) {
            if std::fs::read(path)? != bytes {
                return Err("整理撤销改变了夹具原文件".into());
            }
        }
        // Recreating a directory must wait for real scan data, then restore
        // selection by identity; no cached or fabricated directory entries.
        {
            use crate::application::ports::FileCatalog;
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("test/fixtures/sample-desktop/文件夹");
            commands::apply(
                &mut cell.borrow_mut(),
                Edit::Create(
                    "撤销目录".into(),
                    GroupKind::Directory { root: root.clone() },
                ),
            )?;
            let directory_id = *cell.borrow().boxes.keys().max().unwrap();
            let snapshot = crate::infrastructure::catalog::FsCatalog.scan(&root);
            cell.borrow_mut().model.refresh(vec![snapshot.clone()]);
            cell.borrow_mut().sync_boxes(false)?;
            let directory = cell.borrow().boxes[&directory_id].clone();
            click(cell, &directory, 0, 0);
            let expected = cell.borrow().selection_snapshot()?;
            commands::apply(
                &mut cell.borrow_mut(),
                Edit::Action(Action::Remove(directory_id)),
            )?;
            cell.borrow_mut().model.refresh(Vec::new());
            undo_key(cell)?;
            if cell.borrow().deferred_selection.is_empty()
                || !cell.borrow().boxes[&directory_id]
                    .borrow()
                    .app
                    .items
                    .is_empty()
            {
                return Err("目录重建未等待真实目录快照".into());
            }
            cell.borrow_mut().model.refresh(vec![snapshot.clone()]);
            cell.borrow_mut().sync_boxes(false)?;
            expect_selection(cell, &expected)?;
            if !cell.borrow().deferred_selection.is_empty() {
                return Err("目录选择恢复后未释放待处理快照".into());
            }
            commands::apply(
                &mut cell.borrow_mut(),
                Edit::Action(Action::Remove(directory_id)),
            )?;
            cell.borrow_mut().model.refresh(Vec::new());
            undo_key(cell)?;
            click(cell, &source, 0, 0);
            let newer = cell.borrow().selection_snapshot()?;
            cell.borrow_mut().model.refresh(vec![snapshot]);
            cell.borrow_mut().sync_boxes(false)?;
            expect_selection(cell, &newer)?;
        }
        // Queue coalescing must not erase an operation across an undo boundary.
        port.send(Action::Layout(
            source.borrow().group_id,
            before_layout.clone(),
        ));
        port.send(Action::Undo);
        port.send(Action::Layout(source.borrow().group_id, before_layout));
        if port.queue.borrow().len() != 3 {
            return Err("布局合并跨越撤销边界".into());
        }
        port.queue.borrow_mut().clear();
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.pending_selection = None;
    manager.deferred_selection.clear();
    manager.port.queue.borrow_mut().clear();
    manager.history.clear();
    manager.model = saved;
    for group in &manager.model.config().groups {
        if let Some(cell) = manager.boxes.get(&group.id) {
            let mut state = cell.borrow_mut();
            state.app.layout = group.layout.clone();
            state.app.selected.clear();
            state.app.selection_anchor = None;
        }
    }
    manager.sync_boxes(true)?;
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"workspace_undo":"passed", "local_ctrl_z":true,
        "selection_range_anchor_and_cross_box":true, "marquee_coalesced":true,
        "organization_and_layout":true, "removed_box_focus_recovery":true,
        "directory_selection_waits_for_scan":true, "new_gesture_supersedes_pending_restore":true,
        "source_files_changed":false, "global_input_injected":false,
        "human_keyboard_gesture":"not tested"})
    );
    Ok(())
}

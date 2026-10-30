//! Own windows and fixture mappings only; no file transfer or global input.
use super::*;
use crate::application::workspace::DisplayEdit;
fn apply(cell: &RefCell<Manager>, action: Action) -> AppResult<()> {
    commands::apply(&mut cell.borrow_mut(), commands::Edit::Action(action)).map_err(Into::into)
}
fn require(ok: bool, message: &str) -> AppResult<()> {
    if ok { Ok(()) } else { Err(message.into()) }
}
pub(super) fn run(
    cell: &RefCell<Manager>,
    root: GroupId,
    child: GroupId,
    grand: GroupId,
) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let saved_open = cell.borrow().folder_open.clone();
    let history = std::mem::take(&mut cell.borrow_mut().history);
    let result = (|| -> AppResult<()> {
        let port = cell.borrow().port.clone();
        cell.borrow_mut().open_folder(grand)?;
        let windows = [child, grand].map(|id| {
            let state = cell.borrow().boxes[&id].clone();
            let state = state.borrow();
            (
                state.front,
                state.drop_registration.as_ref().unwrap().lease(),
            )
        });
        let root_cell = cell.borrow().boxes[&root].clone();
        let root_front = root_cell.borrow().front;
        let (scope, _, ticket) = port.begin_folder_drag(child)?;
        apply(cell, Action::SetFoldersHidden(root, vec![child], true))?;
        require(!port.folder_source_alive(ticket), "隐藏没有取消旧拖动源")?;
        require(
            cell.borrow_mut().open_folder(grand).is_err(),
            "隐藏后代可绕过父级打开",
        )?;
        for (front, lease) in windows {
            require(
                unsafe { IsWindow(front) } == 0 && !lease.valid(),
                "隐藏遗留可交互窗口或注册",
            )?;
        }
        require(
            !cell.borrow().boxes.contains_key(&child) && !cell.borrow().boxes.contains_key(&grand),
            "隐藏未释放后代浏览窗口",
        )?;
        require(
            root_cell.borrow().front == root_front
                && root_cell.borrow().app.folder_index(child).is_none(),
            "隐藏重建根窗口或残留节点",
        )?;
        drop(scope);
        require(
            port.begin_folder_drag(child).is_err(),
            "不可见节点能开始拖动",
        )?;
        cell.borrow_mut().undo()?;
        require(
            !cell.borrow().model.config().folder_hidden(child)
                && root_cell.borrow().app.folder_index(child).is_some(),
            "撤销未恢复节点",
        )?;
        require(
            !cell.borrow().boxes.contains_key(&child),
            "撤销强制打开已关闭窗口",
        )?;

        apply(cell, Action::SetFoldersHidden(root, vec![child], true))?;
        apply(cell, Action::Display(root, DisplayEdit::ShowHidden))?;
        let index = root_cell
            .borrow()
            .app
            .folder_index(child)
            .ok_or("预览缺少节点")?;
        require(
            root_cell
                .borrow()
                .app
                .folder_at(index)
                .is_some_and(|f| f.hidden)
                && root_cell
                    .borrow()
                    .app
                    .full_name(index)
                    .is_some_and(|s| s.contains("已隐藏（预览）")),
            "预览丢失隐藏标识",
        )?;
        cell.borrow_mut().open_folder(grand)?;
        let (scope, _, ticket) = port.begin_folder_drag(child)?;
        apply(cell, Action::Display(root, DisplayEdit::ShowHidden))?;
        require(!port.folder_source_alive(ticket), "关闭预览未使源失效")?;
        require(
            !cell.borrow().boxes.contains_key(&child) && !cell.borrow().boxes.contains_key(&grand),
            "关闭预览遗留后代窗口",
        )?;
        apply(cell, Action::Display(root, DisplayEdit::ShowHidden))?;
        require(!port.folder_source_alive(ticket), "预览往返复活旧票据")?;
        drop(scope);
        require(
            !cell.borrow().boxes.contains_key(&child),
            "开启预览强制展开窗口",
        )?;
        cell.borrow_mut().open_folder(grand)?;
        apply(cell, Action::SetFoldersHidden(child, vec![grand], true))?;
        apply(cell, Action::Display(root, DisplayEdit::UnhideAll))?;
        require(
            !cell.borrow().model.config().folder_hidden(child)
                && cell.borrow().model.config().folder_hidden(grand),
            "取消本盒隐藏错误扩展到后代",
        )?;
        require(
            cell.borrow().boxes.contains_key(&child) && !cell.borrow().boxes.contains_key(&grand),
            "局部恢复改变了窗口范围",
        )?;
        apply(cell, Action::ResetDisplay(child))?;
        require(
            !cell.borrow().model.config().folder_hidden(grand),
            "恢复默认没有取消本层节点隐藏",
        )?;
        cell.borrow_mut().open_folder(grand)?;
        require(
            cell.borrow().boxes.contains_key(&grand),
            "恢复后无法打开节点",
        )?;
        Ok(())
    })();
    let mut m = cell.borrow_mut();
    m.model = saved;
    m.folder_open = saved_open;
    m.history = history;
    m.port.queue.borrow_mut().clear();
    m.sync_boxes(true)?;
    result?;
    println!(
        "{}",
        serde_json::json!({"virtual_folder_visibility_native":true,"descendant_windows_released":true,"preview_roundtrip_invalidates_drag":true,"undo_and_scoped_restore":true,"physical_file_operations":false,"physical_mouse_tested":false})
    );
    Ok(())
}

use super::*;
use crate::{
    application::ports::FileCatalog,
    domain::catalog::{Availability, DirectorySnapshot, DirectoryState},
};

pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let item = saved
        .project()
        .into_iter()
        .flat_map(|p| p.items)
        .find(|item| item.target.file_path().is_some_and(|p| p.is_file()))
        .ok_or("原生引用检查需要工程夹具文件")?;
    let path = item.target.file_path().unwrap().to_owned();
    let root = path.parent().ok_or("夹具没有父目录")?.to_owned();
    let bytes = std::fs::read(&path)?;
    let monitors = desktop::monitors();
    let monitor = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .ok_or("没有显示器")?;
    let result = (|| -> AppResult<()> {
        let native = cell.borrow_mut().model.release_to_desktop(
            std::slice::from_ref(&item.target),
            monitor,
            (monitor.work.x + 500, monitor.work.y + 500),
        )?;
        // Completed absence is injected into the model. The real file stays put.
        cell.borrow_mut().model.refresh(vec![DirectorySnapshot {
            root: root.clone(),
            state: DirectoryState::Ready,
            items: Vec::new(),
        }]);
        cell.borrow_mut().sync_boxes(true)?;
        let recovery = cell
            .borrow()
            .model
            .config()
            .native_recovery_group
            .ok_or("没有维护盒子")?;
        {
            let manager = cell.borrow();
            let state = manager
                .boxes
                .get(&recovery)
                .ok_or("维护盒子没有窗口")?
                .borrow();
            let index = state
                .app
                .items
                .iter()
                .position(|i| i.target == item.target)
                .ok_or("维护窗口没有失效引用")?;
            if state.app.presentation.desktop.is_some()
                || state.app.items[index].availability != Availability::Missing
                || !state.app.status.contains("失效")
                || !state
                    .app
                    .full_name(index)
                    .unwrap_or_default()
                    .contains("不存在")
                || unsafe { IsWindowVisible(state.front) } == 0
            {
                return Err("失效引用未以可见警告呈现".into());
            }
        }
        cell.borrow_mut()
            .model
            .refresh(vec![crate::infrastructure::catalog::FsCatalog.scan(&root)]);
        cell.borrow_mut().sync_boxes(true)?;
        if cell.borrow().model.config().classify(&item) != native
            || !cell.borrow().model.config().native_recoveries.is_empty()
            || cell.borrow().boxes.contains_key(&native)
        {
            return Err("引用重新出现后没有回到原生归属".into());
        }
        cell.borrow_mut().model.refresh(vec![DirectorySnapshot {
            root: root.clone(),
            state: DirectoryState::Ready,
            items: Vec::new(),
        }]);
        cell.borrow_mut().sync_boxes(true)?;
        commands::apply(&mut cell.borrow_mut(), commands::Edit::Dissolve(recovery))?;
        if cell.borrow().model.config().native_recovery_group.is_some()
            || !cell.borrow().model.config().native_recoveries.is_empty()
            || std::fs::read(&path)? != bytes
        {
            return Err("解散维护盒子没有解除失效引用，或夹具被修改".into());
        }
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.port.queue.borrow_mut().clear();
    manager.pending_selection = None;
    manager.deferred_selection.clear();
    manager.history.clear();
    manager.model = saved;
    manager.restore_layouts();
    manager.sync_boxes(true)?;
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"native_reference_recovery":"passed","visible_warning_window":true,
        "return_to_original_membership":true,"dissolve_unmaps_missing":true,"source_bytes_unchanged":true,
        "absence":"model fault injection only","human_gestures":"not tested"})
    );
    Ok(())
}

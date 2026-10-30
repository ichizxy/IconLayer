use super::*;
use crate::application::backup_worker::{BackupCompletion, BackupRequest};

pub(super) fn status(manager: &Manager, text: &str) {
    for cell in manager.boxes.values() {
        let mut state = cell.borrow_mut();
        state.app.status = text.into();
        state.redraw();
    }
}
pub(super) fn save(manager: &mut Manager) -> Result<(), String> {
    manager.capture_layouts()?;
    let snapshot = manager.model.backup_snapshot()?;
    manager
        .backup
        .as_ref()
        .ok_or("备份服务不可用")?
        .submit(BackupRequest::Save(Box::new(snapshot)))?;
    status(manager, "正在创建本地备份…");
    Ok(())
}
pub(super) fn choose(cell: &RefCell<Manager>) -> AppResult<()> {
    let directory = cell.borrow().backup_directory.clone();
    let Some(path) = crate::platform::windows::dialog::choose_backup(&directory)? else {
        return Ok(());
    };
    let manager = cell.borrow();
    manager
        .backup
        .as_ref()
        .ok_or("备份服务不可用")?
        .submit(BackupRequest::Read(path))?;
    status(&manager, "正在校验备份…");
    Ok(())
}
pub(super) fn confirm(
    cell: &RefCell<Manager>,
    incoming: Box<Config>,
    source: PathBuf,
) -> Result<(), String> {
    let owner = cell.borrow().controller;
    let text = format!(
        "恢复 {} 个盒子和 {} 个文件映射？\n\n{}\n\n恢复前会另存当前工作区。文件会重新校验，缺失项目灰度警告；不会复制、移动或删除原文件。",
        incoming.groups.len(),
        incoming.references.len(),
        source.display()
    );
    // SAFETY: live owned controller, terminated buffers; nested modal messages
    // run with no Manager or State borrow. Cancel submits no restore work.
    let accepted = unsafe {
        MessageBoxW(
            owner,
            wide(&text).as_ptr(),
            wide("恢复本地备份").as_ptr(),
            MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDOK
    };
    if !accepted {
        return Ok(());
    }
    prepare(&mut cell.borrow_mut(), incoming)
}
pub(super) fn prepare(manager: &mut Manager, incoming: Box<Config>) -> Result<(), String> {
    manager.capture_layouts()?;
    let expected = Box::new(manager.model.backup_snapshot()?);
    manager
        .backup
        .as_ref()
        .ok_or("备份服务不可用")?
        .submit(BackupRequest::PrepareRestore { incoming, expected })?;
    status(manager, "正在保存恢复前的工作区…");
    Ok(())
}
pub(super) fn completed(manager: &mut Manager) {
    let result = manager
        .backup
        .as_ref()
        .and_then(|worker| worker.take_result());
    match result {
        Some(Ok(BackupCompletion::Saved(path))) => {
            status(manager, &format!("备份已创建：{}", path.display()))
        }
        Some(Ok(BackupCompletion::Loaded { config, source })) => {
            manager.port.send(Action::BackupConfirm(config, source))
        }
        Some(Ok(BackupCompletion::RestoreReady {
            incoming,
            expected,
            safety_backup,
        })) => manager.port.send(Action::BackupRestore {
            incoming,
            expected,
            safety_backup,
        }),
        Some(Err(error)) => manager.report(&error),
        None => {}
    }
}
pub(super) fn restore(
    manager: &mut Manager,
    incoming: Config,
    expected: &Config,
    safety: &std::path::Path,
) -> Result<(), String> {
    manager.finish_selection()?;
    manager.capture_layouts()?;
    let current = manager.model.backup_snapshot()?;
    if serde_json::to_vec(&current).map_err(|e| e.to_string())?
        != serde_json::to_vec(expected).map_err(|e| e.to_string())?
    {
        return Err("备份期间工作区或文件状态已改变；未执行恢复，请重新选择备份".into());
    }
    incoming.validate()?;
    let staged = Hotkey::prepare(
        manager.controller,
        incoming.preferences.hotkey_enabled,
        &incoming.preferences.shortcuts,
        manager.hotkey.as_ref(),
    )
    .map_err(|e| e.to_string())?;
    let previous = manager.model.clone();
    let previous_open = manager.folder_open.clone();
    let before = manager.model.config().clone();
    let selected = manager.selection_snapshot()?;
    manager
        .model
        .restore_backup(incoming, &desktop::monitors())?;
    manager.folder_open.clear();
    manager.update_visibility();
    manager.restore_layouts();
    if let Err(error) = manager.sync_boxes(true) {
        manager.model = previous;
        manager.folder_open = previous_open;
        manager.restore_layouts();
        let _ = manager.sync_boxes(true);
        return Err(format!("恢复窗口失败，已保留原工作区：{error}"));
    }
    manager.hotkey = staged.commit(manager.hotkey.take());
    manager.record_organization(before, selected);
    if let Some(feed) = &manager.feed {
        feed.set_roots(manager.model.scan_roots().into_iter().collect());
    }
    manager.refresh_shell();
    manager.save();
    status(
        manager,
        &format!("已恢复；原工作区备份：{} · 正在校验文件", safety.display()),
    );
    Ok(())
}

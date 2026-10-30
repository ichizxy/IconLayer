use super::*;
use crate::application::{
    backup_worker::{BackupCompletion, BackupRequest},
    ports::BackupRepository,
};
use std::time::{Duration, Instant};

fn result(manager: &RefCell<Manager>) -> AppResult<BackupCompletion> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(result) = manager
            .borrow()
            .backup
            .as_ref()
            .and_then(|w| w.take_result())
        {
            return result.map_err(Into::into);
        }
        if Instant::now() >= deadline {
            return Err("等待备份工作线程超时".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
pub(super) fn run(manager: &RefCell<Manager>) -> AppResult<()> {
    let saved = manager.borrow().model.clone();
    let result = (|| -> AppResult<()> {
        backup_workflow::save(&mut manager.borrow_mut())?;
        let BackupCompletion::Saved(path) = result(manager)? else {
            return Err("创建备份结果错误".into());
        };
        manager
            .borrow()
            .backup
            .as_ref()
            .ok_or("备份服务未初始化")?
            .submit(BackupRequest::Read(path.clone()))?;
        let BackupCompletion::Loaded { mut config, .. } = result(manager)? else {
            return Err("读取备份结果错误".into());
        };
        let id = config.groups[0].id;
        config.groups[0].name = "恢复检查".into();
        backup_workflow::prepare(&mut manager.borrow_mut(), config)?;
        let BackupCompletion::RestoreReady {
            incoming,
            expected,
            safety_backup,
        } = result(manager)?
        else {
            return Err("未生成恢复前安全备份".into());
        };
        let repository = crate::infrastructure::backup::LocalBackups::new(
            manager.borrow().backup_directory.clone(),
            crate::platform::windows::backup_files::publish,
        );
        repository.read(&safety_backup)?;
        backup_workflow::restore(
            &mut manager.borrow_mut(),
            *incoming,
            &expected,
            &safety_backup,
        )?;
        if manager.borrow().boxes[&id].borrow().app.title != "恢复检查" {
            return Err("恢复后窗口未同步名称".into());
        }
        manager.borrow_mut().undo()?;
        if manager
            .borrow()
            .model
            .config()
            .groups
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .name
            != saved
                .config()
                .groups
                .iter()
                .find(|g| g.id == id)
                .unwrap()
                .name
        {
            return Err("恢复操作未进入整理撤销".into());
        }
        let expected = manager.borrow().model.backup_snapshot()?;
        let mut incoming = expected.clone();
        incoming.groups[0].name = "不应覆盖".into();
        manager
            .borrow_mut()
            .model
            .rename_group(id, "新的修改".into())?;
        if backup_workflow::restore(
            &mut manager.borrow_mut(),
            incoming,
            &expected,
            &safety_backup,
        )
        .is_ok()
        {
            return Err("异步恢复覆盖了期间的新修改".into());
        }
        if manager
            .borrow()
            .model
            .config()
            .groups
            .iter()
            .find(|g| g.id == id)
            .unwrap()
            .name
            != "新的修改"
        {
            return Err("异步恢复拒绝后仍修改工作区".into());
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
        let missing = root.join(format!(
            "missing-backup-diagnostic-{}.lnk",
            std::process::id()
        ));
        if missing.exists() {
            return Err("失效夹具名称已存在，未触碰文件".into());
        }
        manager
            .borrow_mut()
            .model
            .assign(std::slice::from_ref(&missing), 7)?;
        manager.borrow_mut().sync_boxes(false)?;
        if !manager
            .borrow()
            .model
            .missing_references()
            .contains(&ItemTarget::from(missing.clone()))
        {
            return Err("失效映射没有进入警告状态".into());
        }
        commands::apply(
            &mut manager.borrow_mut(),
            commands::Edit::Action(Action::CleanMissing),
        )?;
        if manager
            .borrow()
            .model
            .config()
            .references
            .contains(&missing)
        {
            return Err("一键清理没有移除失效映射".into());
        }
        manager.borrow_mut().undo()?;
        if !manager
            .borrow()
            .model
            .config()
            .references
            .contains(&missing)
            || missing.exists()
        {
            return Err("清理撤销改变了真实文件或没有恢复映射".into());
        }
        Ok(())
    })();
    let mut state = manager.borrow_mut();
    state.port.queue.borrow_mut().clear();
    state.pending_selection = None;
    state.deferred_selection.clear();
    state.history.clear();
    state.model = saved;
    state.restore_layouts();
    state.sync_boxes(true)?;
    state.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"local_backups":"passed","background_create_read":true,"pre_restore_safety_backup":true,"restore_window_and_undo":true,"newer_edits_protected":true,"missing_cleanup_and_undo":true,"source_files_changed":false,"file_picker_and_confirmation":"not manually tested"})
    );
    Ok(())
}

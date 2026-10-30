//! Actual warning HWND and cleanup/history reconciliation, using a model-only
//! .lnk fixture. Native link parsing/event delivery is covered separately.
use super::*;
use crate::domain::{catalog::*, shortcut::ShortcutStatus};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        if let (Ok(root), Ok(base)) = (self.0.canonicalize(), base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("shortcut-window-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let fixture = Fixture(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "shortcut-window-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
            )),
    );
    fs::create_dir_all(&fixture.0)?;
    let path = fixture.0.join("model-only.lnk");
    let bytes = b"model-only shortcut warning fixture; no native activation";
    fs::write(&path, bytes)?;
    let saved = cell.borrow().model.clone();
    let selection = cell.borrow().selection_snapshot()?;
    let history = std::mem::take(&mut cell.borrow_mut().history);
    let result = (|| -> AppResult<()> {
        let mut manager = cell.borrow_mut();
        let id = manager.model.create_group(
            "快捷方式目标验证".into(),
            GroupKind::Classification,
            Default::default(),
        )?;
        manager.model.assign(std::slice::from_ref(&path), id)?;
        manager.model.refresh(vec![DirectorySnapshot {
            root: fixture.0.clone(),
            state: DirectoryState::Ready,
            items: vec![Item {
                target: path.clone().into(),
                name: "model-only.lnk".into(),
                kind: ItemKind::Shortcut,
                availability: Availability::Available,
                metadata: ItemMetadata {
                    shortcut: Some(ShortcutStatus::Missing(fixture.0.join("missing-target"))),
                    ..Default::default()
                },
            }],
        }]);
        manager.sync_boxes(false)?;
        let front = manager.boxes[&id].borrow().front;
        {
            let state = manager.boxes[&id].borrow();
            if unsafe { IsWindow(front) } == 0
                || !state.app.items[0].display_warning()
                || state.app.items[0].availability != Availability::Available
                || !state.app.item_label(0).is_some_and(|s| s.starts_with('⚠'))
                || !state
                    .app
                    .full_name(0)
                    .is_some_and(|s| s.contains("快捷方式目标不存在"))
                || !state.app.status.contains("目标不存在 1")
            {
                return Err("快捷方式目标状态没有到达实际窗口".into());
            }
        }
        commands::apply(&mut manager, commands::Edit::Action(Action::CleanMissing))?;
        if !manager.boxes[&id].borrow().app.items.is_empty()
            || manager.model.config().references.contains(&path)
        {
            return Err("清理没有解除失效快捷方式映射".into());
        }
        manager.undo()?;
        if manager.boxes[&id].borrow().front != front
            || manager.boxes[&id].borrow().app.items.len() != 1
            || !manager.model.config().references.contains(&path)
            || fs::read(&path)? != bytes
        {
            return Err("清理撤销未恢复原窗口映射或修改了文件".into());
        }
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.model = saved;
    manager.history = history;
    manager.port.queue.borrow_mut().clear();
    manager.sync_boxes(false)?;
    manager.deferred_selection = selection;
    manager.restore_deferred_selection();
    if let Some(feed) = &manager.feed {
        feed.set_roots(manager.model.scan_roots().into_iter().collect());
    }
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"shortcut_target_warning_window_cleanup_undo":true,"original_link_file_preserved":true,"target_status":"model injection; native reader/watch integration tested separately","user_files_changed":false})
    );
    Ok(())
}

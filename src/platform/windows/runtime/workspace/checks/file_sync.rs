//! Actual watcher -> controller -> existing HWND/selection/history regression.
//! The only move is between directories created exclusively by this fixture.
use super::*;
use std::{
    fs,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture(PathBuf);
static RENAME_SELECTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RENAME_FOREGROUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
unsafe extern "system" fn finish_rename_dialog(window: HWND, _: u32, timer: usize, _: u32) {
    unsafe {
        KillTimer(window, timer);
        let dialog = FindWindowW(wide("DesktopOrganizer.TextDialog.v1").as_ptr(), null());
        let mut process = 0;
        if dialog.is_null()
            || GetWindowThreadProcessId(dialog, &mut process) == 0
            || process != std::process::id()
        {
            return;
        }
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(
            GetDlgItem(dialog, 4),
            windows_sys::Win32::UI::Controls::EM_GETSEL,
            (&mut start as *mut u32) as usize,
            (&mut end as *mut u32) as isize,
        );
        RENAME_SELECTION.store(start == 0 && end == 7, std::sync::atomic::Ordering::Relaxed);
        RENAME_FOREGROUND.store(
            GetForegroundWindow() == dialog,
            std::sync::atomic::Ordering::Relaxed,
        );
        if timer == 0x7a13 {
            SetWindowTextW(GetDlgItem(dialog, 4), wide("中文重命名.txt").as_ptr());
        }
        SendMessageW(
            dialog,
            WM_COMMAND,
            if timer == 0x7a13 { IDOK } else { IDCANCEL } as usize,
            0,
        );
    }
}
impl Fixture {
    fn new() -> AppResult<Self> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("test/output")
            .join(format!(
                "file-sync-window-{}-{}",
                std::process::id(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
            ));
        fs::create_dir_all(root.join("from"))?;
        fs::create_dir(root.join("to"))?;
        Ok(Self(root))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/output");
        if let (Ok(root), Ok(base)) = (self.0.canonicalize(), base.canonicalize()) {
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("file-sync-window-")
            {
                let _ = fs::remove_dir_all(root);
            }
        }
    }
}
fn pump(cell: &RefCell<Manager>, ready: impl Fn(&Manager) -> bool) -> AppResult<()> {
    let controller = cell.borrow().controller;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready(&cell.borrow()) {
        if Instant::now() >= deadline {
            return Err("文件变化未到达实际控制器/窗口".into());
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(
                &mut message,
                controller,
                CATALOG_READY,
                CATALOG_READY,
                PM_REMOVE,
            ) != 0
            {
                if message.message == WM_QUIT {
                    PostQuitMessage(message.wParam as i32);
                    return Err("文件同步检查收到退出".into());
                }
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let fixture = Fixture::new()?;
    let old = fixture.0.join("from/original.txt");
    let new = fixture.0.join("to/renamed.txt");
    fs::write(&old, b"window fixture bytes")?;
    let saved = cell.borrow().model.clone();
    let selection = cell.borrow().selection_snapshot()?;
    let history = std::mem::take(&mut cell.borrow_mut().history);
    let result = (|| -> AppResult<()> {
        let id = cell
            .borrow()
            .boxes
            .keys()
            .copied()
            .find(|id| cell.borrow().model.config().is_classification(*id))
            .ok_or("文件变化检查需要分类盒子")?;
        {
            let mut manager = cell.borrow_mut();
            manager.model.assign(std::slice::from_ref(&old), id)?;
            manager.model.create_group(
                "同步目标目录".into(),
                GroupKind::Directory {
                    root: fixture.0.join("to"),
                },
                Default::default(),
            )?;
            manager.sync_boxes(false)?;
            manager
                .feed
                .as_ref()
                .ok_or("目录观察未启动")?
                .set_roots(manager.model.scan_roots().into_iter().collect());
        }
        pump(cell, |m| {
            m.boxes[&id].borrow().app.items.iter().any(|i| {
                i.target.file_path() == Some(old.as_path()) && i.metadata.identity.is_some()
            })
        })?;
        let source = cell.borrow().boxes[&id].clone();
        let front = source.borrow().front;
        {
            let mut state = source.borrow_mut();
            let index = state
                .app
                .items
                .iter()
                .position(|i| i.target.file_path() == Some(old.as_path()))
                .ok_or("缺少原夹具")?;
            state.app.selected = vec![index];
            state.app.selection_anchor = Some(index);
            state.app.focused = Some(old.clone().into());
        }
        {
            let mut manager = cell.borrow_mut();
            let before = manager.model.config().clone();
            let selected = manager.selection_snapshot()?;
            manager.model.rename_group(id, "文件同步回归".into())?;
            manager.record_organization(before, selected);
            manager.sync_boxes(false)?;
        }
        let scope = cell.borrow().port.begin_drag(id, vec![old.clone().into()]);
        fs::rename(&old, &new)?;
        pump(cell, |m| m.deferred_catalog.is_some())?;
        if cell.borrow().model.config().manual.get(&old) != Some(&id)
            || cell.borrow().model.config().manual.contains_key(&new)
        {
            return Err("OLE 会话结束前目录通知改变了拖动源路径".into());
        }
        drop(scope);
        pump(cell, |m| m.model.config().manual.get(&new) == Some(&id))?;
        {
            let state = source.borrow();
            if state.front != front
                || state.app.focused.as_ref().and_then(|t| t.file_path()) != Some(new.as_path())
                || state.app.selected.len() != 1
                || state.app.items[state.app.selected[0]].target.file_path() != Some(new.as_path())
                || state
                    .app
                    .selection_anchor
                    .and_then(|i| state.app.items.get(i))
                    .and_then(|i| i.target.file_path())
                    != Some(new.as_path())
            {
                return Err("文件重命名丢失实际窗口、选择或锚点".into());
            }
        }
        cell.borrow_mut().undo()?;
        if cell.borrow().model.config().manual.get(&new) != Some(&id)
            || cell.borrow().model.config().references.contains(&old)
            || old.exists()
            || fs::read(&new)? != b"window fixture bytes"
        {
            return Err("整理撤销恢复了旧路径或改变了已移动文件".into());
        }
        println!(
            "{{\"file_identity_watcher_controller_selection_undo\":true,\"drag_catalog_deferred_until_scope_end\":true,\"fixture_only_move\":true,\"user_files_changed\":false}}"
        );
        for (other, state) in &cell.borrow().boxes {
            if *other != id {
                state.borrow_mut().app.selected.clear();
            }
        }
        let renamed = fixture.0.join("to/中文重命名.txt");
        unsafe {
            SetFocus(front);
            for timer in [0x7a12, 0x7a13] {
                RENAME_SELECTION.store(false, std::sync::atomic::Ordering::Relaxed);
                if SetTimer(front, timer, 100, Some(finish_rename_dialog)) == 0 {
                    return Err("重命名测试计时器失败".into());
                }
                SendMessageW(front, WM_KEYDOWN, VK_F2 as usize, 0);
                KillTimer(front, timer);
                if !RENAME_SELECTION.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err("F2 未仅选中 renamed 主文件名".into());
                }
                if RENAME_FOREGROUND.load(std::sync::atomic::Ordering::Relaxed)
                    && GetFocus() != front
                {
                    return Err("F2 前台编辑结束未恢复原视图焦点".into());
                }
                if timer == 0x7a12 && (!new.exists() || renamed.exists()) {
                    return Err("F2 取消改变了文件".into());
                }
                SetFocus(front);
            }
        }
        pump(cell, |m| m.model.config().manual.get(&renamed) == Some(&id))?;
        let state = source.borrow();
        if new.exists()
            || state.app.focused.as_ref().and_then(|t| t.file_path()) != Some(renamed.as_path())
            || fs::read(&renamed)? != b"window fixture bytes"
            || state.front != front
            || state.app.selected.len() != 1
            || state.app.items[state.app.selected[0]].target.file_path() != Some(renamed.as_path())
        {
            return Err("F2 中文重命名未保持文件内容、归属、窗口或选择".into());
        }
        println!(
            "{{\"f2_unicode_dialog_shell_rename_watcher\":true,\"cancel_unchanged\":true,\"stem_selection\":true,\"focus_restoration_checked\":{},\"physical_ime\":\"not tested\"}}",
            RENAME_FOREGROUND.load(std::sync::atomic::Ordering::Relaxed)
        );
        Ok(())
    })();
    {
        let mut manager = cell.borrow_mut();
        manager.model = saved;
        manager.history = history;
        manager.sync_boxes(false)?;
        manager.deferred_selection = selection;
        manager.restore_deferred_selection();
        if let Some(feed) = &manager.feed {
            feed.set_roots(manager.model.scan_roots().into_iter().collect());
        }
    }
    result
}

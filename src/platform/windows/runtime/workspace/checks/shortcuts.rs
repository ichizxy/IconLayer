//! Registers only brief, test-owned chords. No global keyboard input is injected.
use super::*;
use crate::domain::shortcuts::{Chord, Key, ShortcutAction, Shortcuts};
struct TestWindow(HWND);
impl TestWindow {
    fn new() -> AppResult<Self> {
        let handle = unsafe {
            CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Shortcut conflict fixture").as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if handle.is_null() {
            Err(std::io::Error::last_os_error().into())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
fn chord(function: u8) -> Chord {
    Chord {
        control: true,
        alt: true,
        shift: true,
        win: false,
        key: Key::Function(function),
    }
}
fn only(chord: Chord) -> Shortcuts {
    Shortcuts {
        toggle_boxes: Some(chord),
        toggle_enabled: None,
        open_settings: None,
        save_backup: None,
    }
}
fn dispatch(cell: &RefCell<Manager>, action: ShortcutAction) -> AppResult<()> {
    let (controller, (id, message)) = {
        let manager = cell.borrow();
        (
            manager.controller,
            manager
                .hotkey
                .as_ref()
                .and_then(|set| set.message_for(action))
                .ok_or("快捷键没有注册")?,
        )
    };
    unsafe {
        SendMessageW(controller, WM_HOTKEY, id, message);
    }
    commands::drain(cell);
    Ok(())
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let previous_enabled = cell.borrow().requested_enabled;
    let previous_shown = cell.borrow().requested_shown;
    let result = (|| -> AppResult<()> {
        let blocker_window = TestWindow::new()?;
        let blocker = Hotkey::register(blocker_window.0, &only(chord(24)))?;
        let before = serde_json::to_vec(cell.borrow().model.config())?;
        let old_message = cell
            .borrow()
            .hotkey
            .as_ref()
            .and_then(|set| set.message_for(ShortcutAction::ToggleBoxes));
        let mut draft = settings::snapshot(&cell.borrow());
        draft.startup = None;
        draft.hotkey = true;
        // Keep the old default chord while testing additional registrations.
        draft.shortcuts = Shortcuts {
            toggle_boxes: Some(Chord::default()),
            toggle_enabled: Some(chord(21)),
            open_settings: Some(chord(22)),
            save_backup: Some(chord(24)),
        };
        let conflict = settings::apply(&mut cell.borrow_mut(), &draft)
            .err()
            .ok_or("被占用的快捷键仍注册成功")?;
        if !conflict.to_string().contains("F24")
            || serde_json::to_vec(cell.borrow().model.config())? != before
            || cell
                .borrow()
                .hotkey
                .as_ref()
                .and_then(|set| set.message_for(ShortcutAction::ToggleBoxes))
                != old_message
        {
            return Err("快捷键冲突没有保留原配置和注册".into());
        }
        // This fails before any restore/IO; the unused label is never opened or
        // presented as a safety backup. The real backup workflow is checked below.
        let expected = cell.borrow().model.backup_snapshot()?;
        let mut incoming = expected.clone();
        incoming.preferences.shortcuts = draft.shortcuts.clone();
        let error = backup_workflow::restore(
            &mut cell.borrow_mut(),
            incoming,
            &expected,
            PathBuf::from("unused-conflict-before-restore").as_path(),
        )
        .err()
        .ok_or("备份中的冲突快捷键仍被恢复")?;
        if !error.contains("F24") || serde_json::to_vec(cell.borrow().model.config())? != before {
            return Err("恢复快捷键冲突仍修改了旧配置".into());
        }
        let verification_window = TestWindow::new()?;
        for key in [chord(21), chord(22)] {
            drop(Hotkey::register(verification_window.0, &only(key))?);
        }
        drop(blocker);
        draft.shortcuts.save_backup = Some(chord(23));
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        backups::run(cell)?;
        if !cell
            .borrow()
            .hotkey
            .as_ref()
            .is_some_and(|set| set.matches(&draft.shortcuts))
        {
            return Err("真实本地备份恢复后快捷键注册与配置不一致".into());
        }
        for action in ShortcutAction::ALL {
            let manager = cell.borrow();
            let set = manager.hotkey.as_ref().ok_or("快捷键组没有注册")?;
            let (id, message) = set.message_for(action).ok_or("动作缺少快捷键")?;
            if set.action(id, message) != Some(action)
                || set.action(id, message ^ (1 << 16)).is_some()
            {
                return Err("快捷键消息分派或过期消息拒绝失败".into());
            }
        }
        let shown = cell.borrow().requested_shown;
        dispatch(cell, ShortcutAction::ToggleBoxes)?;
        if cell.borrow().requested_shown == shown {
            return Err("自定义显隐快捷键没有生效".into());
        }
        dispatch(cell, ShortcutAction::ToggleBoxes)?;
        let enabled = cell.borrow().requested_enabled;
        dispatch(cell, ShortcutAction::ToggleEnabled)?;
        if cell.borrow().requested_enabled == enabled {
            return Err("自定义启停快捷键没有生效".into());
        }
        dispatch(cell, ShortcutAction::ToggleEnabled)?;
        let old_settings = cell
            .borrow()
            .hotkey
            .as_ref()
            .and_then(|set| set.message_for(ShortcutAction::OpenSettings));
        std::mem::swap(
            &mut draft.shortcuts.toggle_boxes,
            &mut draft.shortcuts.open_settings,
        );
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        if cell
            .borrow()
            .hotkey
            .as_ref()
            .and_then(|set| set.message_for(ShortcutAction::ToggleBoxes))
            != old_settings
        {
            return Err("互换动作没有复用原注册".into());
        }
        let (id, message) = cell
            .borrow()
            .hotkey
            .as_ref()
            .and_then(|set| set.message_for(ShortcutAction::ToggleBoxes))
            .ok_or("没有互换后的快捷键")?;
        let shown = cell.borrow().requested_shown;
        cell.borrow_mut().dialog_active = true;
        let controller = cell.borrow().controller;
        unsafe {
            SendMessageW(controller, WM_HOTKEY, id, message);
        }
        cell.borrow_mut().dialog_active = false;
        commands::drain(cell);
        if cell.borrow().requested_shown != shown {
            return Err("录入期间仍执行了全局快捷键".into());
        }
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.dialog_active = false;
    let preferences = &saved.config().preferences;
    let staged = Hotkey::prepare(
        manager.controller,
        preferences.hotkey_enabled,
        &preferences.shortcuts,
        manager.hotkey.as_ref(),
    )?;
    manager.hotkey = staged.commit(manager.hotkey.take());
    manager.port.queue.borrow_mut().clear();
    manager.pending_selection = None;
    manager.deferred_selection.clear();
    manager.history.clear();
    manager.model = saved;
    manager.restore_layouts();
    manager.sync_boxes(true)?;
    manager.set_enabled(previous_enabled)?;
    manager.set_boxes_visible(previous_shown);
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"custom_shortcuts":"passed","four_actions_registered":true,"conflict_retains_old_set":true,"backup_conflict_atomic":true,"custom_backup_roundtrip":true,"partial_registration_rollback":true,"action_swap_reuses_registrations":true,"toggle_dispatch":true,"dialog_recording_suppresses_actions":true,"obsolete_messages_rejected":true,"global_keyboard_input_injected":false,"startup_registry_written":false,"real_settings_or_backup_shortcut_gesture":"not tested"})
    );
    Ok(())
}

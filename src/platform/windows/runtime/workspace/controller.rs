use super::*;

pub(super) unsafe extern "system" fn controller_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    // Stable boxed RefCell lives through all callbacks, and nested loops never hold its borrow.
    unsafe {
        if message == WM_NCCREATE {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            return DefWindowProcW(window, message, w, l);
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const RefCell<Manager>;
        if pointer.is_null() {
            return DefWindowProcW(window, message, w, l);
        }
        if message == WM_CLOSE {
            PostQuitMessage(0);
            return 0;
        }
        if message == WM_QUERYENDSESSION {
            return 1;
        }
        if message == ACTION_READY {
            commands::drain(&*pointer);
            return 0;
        }
        if matches!(
            message,
            crate::platform::windows::blank_input::GESTURE
                | crate::platform::windows::blank_input::READY
                | crate::platform::windows::blank_input::RESTORE
        ) || (message == WM_TIMER && w == crate::platform::windows::blank_input::RETRY)
        {
            let pending_restore = wide("DesktopOrganizer.BlankRestorePending.v1");
            if message == crate::platform::windows::blank_input::RESTORE {
                SetPropW(window, pending_restore.as_ptr(), 1usize as HANDLE);
            }
            KillTimer(window, crate::platform::windows::blank_input::RETRY);
            if let Ok(mut manager) = (*pointer).try_borrow_mut() {
                if !GetPropW(window, pending_restore.as_ptr()).is_null() {
                    RemovePropW(window, pending_restore.as_ptr());
                    manager.blank_message(crate::platform::windows::blank_input::RESTORE);
                }
                if message == WM_TIMER {
                    manager.blank_message(crate::platform::windows::blank_input::GESTURE);
                    manager.blank_message(crate::platform::windows::blank_input::READY);
                } else if message != crate::platform::windows::blank_input::RESTORE {
                    manager.blank_message(message);
                }
            } else {
                SetTimer(
                    window,
                    crate::platform::windows::blank_input::RETRY,
                    25,
                    None,
                );
            }
            let menu = (*pointer)
                .try_borrow_mut()
                .ok()
                .and_then(|mut manager| manager.blank.as_mut()?.take_menu());
            if let Some(menu) = menu {
                // TrackPopupMenu dispatches nested messages. No Manager borrow
                // can survive into this call, and the menu owns its HWND cookie.
                menu.show();
            }
            return 0;
        }
        if message == tray::MESSAGE {
            let (enabled, shown, port) = {
                let manager = (*pointer).borrow();
                (
                    manager.requested_enabled,
                    manager.boxes_visible(),
                    manager.port.clone(),
                )
            };
            // The popup runs a nested message loop without a Manager borrow.
            if let Some(command) = tray::command(window, l, enabled, shown) {
                port.send(match command {
                    tray::Command::Settings => Action::Settings,
                    tray::Command::NewClassification => Action::NewClassification,
                    tray::Command::NewDirectory => Action::NewDirectory,
                    tray::Command::NewDock => Action::NewDock,
                    tray::Command::ToggleBoxes => Action::ToggleBoxes,
                    tray::Command::ToggleEnabled => Action::ToggleEnabled,
                    tray::Command::Rules => Action::EditRules,
                    tray::Command::Exit => Action::Exit,
                });
            }
            return 0;
        }
        if message == crate::platform::windows::shell_changes::MESSAGE {
            crate::platform::windows::shell_changes::ShellChanges::acknowledge(w, l);
            // A Shell call may pump messages while Manager is borrowed. Always
            // release notification memory, then defer model work to a timer.
            match (*pointer).try_borrow_mut() {
                Ok(mut manager) if !manager.shell_refresh_pending => {
                    manager.shell_refresh_pending = true;
                    SetTimer(window, 4, 120, None);
                }
                Err(_) => {
                    SetTimer(window, 4, 120, None);
                }
                _ => {}
            }
            return 0;
        }
        let Ok(mut manager) = (*pointer).try_borrow_mut() else {
            return DefWindowProcW(window, message, w, l);
        };
        if message == manager.taskbar_created
            || message == recovery::HOST_CHANGED
            || message == WM_POWERBROADCAST
        {
            if message == manager.taskbar_created {
                if manager.include_shell {
                    manager.shell_changes = None;
                    match crate::platform::windows::shell_changes::ShellChanges::register(window) {
                        Ok(events) => manager.shell_changes = Some(events),
                        Err(error) => manager.report(&error.to_string()),
                    }
                }
                if let Some(tray) = &mut manager.tray {
                    if let Err(error) = tray.reinstall() {
                        eprintln!("{error}");
                    }
                }
            }
            manager.recovery_attempt = 0;
            SetTimer(window, 2, 250, None);
            return 0;
        }
        match message {
            images::READY => {
                manager.images_ready();
                return 0;
            }
            BACKUP_READY => {
                backup_workflow::completed(&mut manager);
                return 0;
            }
            WM_ENDSESSION if w != 0 => {
                manager.save();
                if let Err(error) = manager.set_enabled(false) {
                    manager.report(&error.to_string());
                }
                return 0;
            }
            CATALOG_READY => {
                let latest = manager.feed.as_ref().and_then(|f| f.take_latest());
                let update = latest.or(manager.deferred_catalog.take());
                if let Some(update) =
                    update.filter(|u| manager.feed.as_ref().is_some_and(|f| f.is_current(u)))
                {
                    if manager.port.drag_source.borrow().is_some() {
                        // One newest snapshot only. Keep source paths, selection
                        // and native OLE data stable until the scoped drag ends.
                        manager.deferred_catalog = Some(update);
                        return 0;
                    }
                    let changes = manager.model.refresh(update.snapshots);
                    manager.retarget_files(&changes.paths);
                    manager.catalog_ready = manager.model.desktop_sources_ready();
                    if !manager.catalog_ready {
                        // Preserve requested_enabled for retry after a complete
                        // scan, but never keep takeover active on partial data.
                        if let Err(error) = manager.desktop_session.disable() {
                            manager.report(&error.to_string());
                        }
                        manager.update_visibility();
                        manager.report("桌面目录尚未完整读取，整理暂未启用；已保留原生恢复路径");
                    }
                    if let Err(error) = manager.sync_boxes(true) {
                        manager.report(&error.to_string());
                        return 0;
                    }
                    if changes.config_changed {
                        if let Some(feed) = &manager.feed {
                            feed.set_roots(manager.model.scan_roots().into_iter().collect());
                        }
                        manager.save();
                    }
                    if let Some(warning) = changes.warning {
                        manager.report(&warning);
                    }
                    if !update.watch_errors.is_empty() {
                        manager.report("部分目录监听不可用，可从盒子菜单刷新");
                    }
                    if manager.requested_enabled && !manager.desktop_session.enabled() {
                        if let Err(error) = manager.set_enabled(true) {
                            manager.report(&error.to_string());
                        }
                    }
                }
                return 0;
            }
            SHELL_READY => {
                manager.apply_shell_events();
                return 0;
            }
            SAVE_READY => {
                match manager.saver.as_ref().and_then(|s| s.take_outcome()) {
                    Some(Err(error)) => manager.report(&format!("保存失败：{error}")),
                    Some(Ok(()))
                        if manager.requested_enabled && !manager.desktop_session.enabled() =>
                    {
                        if let Err(error) = manager.set_enabled(true) {
                            manager.report(&error.to_string());
                        }
                    }
                    _ => {}
                }
                return 0;
            }
            recovery::FOREGROUND_CHANGED => {
                for cell in manager.boxes.values() {
                    if let Some(tip) = &mut cell.borrow_mut().tooltip {
                        tip.clear();
                    }
                }
                return 0;
            }
            WM_DISPLAYCHANGE => {
                manager.recover();
                return 0;
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                for cell in manager.boxes.values() {
                    let mut state = cell.borrow_mut();
                    state.renderer.settings_changed();
                    state.redraw();
                }
                return 0;
            }
            WM_HOTKEY => {
                use crate::domain::shortcuts::ShortcutAction;
                // Recording a key in a settings dialog must not execute it too.
                if manager.dialog_active {
                    return 0;
                }
                if let Some(action) = manager.hotkey.as_ref().and_then(|set| set.action(w, l)) {
                    manager.port.send(match action {
                        ShortcutAction::ToggleBoxes => Action::ToggleBoxes,
                        ShortcutAction::ToggleEnabled => Action::ToggleEnabled,
                        ShortcutAction::OpenSettings => Action::Settings,
                        ShortcutAction::SaveBackup => Action::BackupSave,
                    });
                }
                return 0;
            }
            WM_TIMER => {
                KillTimer(window, w);
                match w {
                    1 => PostQuitMessage(0),
                    2 => manager.recover(),
                    3 => manager.save(),
                    5 => {
                        manager.check_guard();
                        SetTimer(window, 5, 1000, None);
                    }
                    4 => {
                        manager.shell_refresh_pending = false;
                        manager.refresh_shell();
                    }
                    _ => {}
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}

use super::*;
use crate::ui::settings::SettingsDraft;

pub(super) fn snapshot(manager: &Manager) -> SettingsDraft {
    let (startup, startup_note) = match manager.startup.as_ref().map(|value| value.enabled()) {
        Some(Ok(enabled)) => (
            Some(enabled),
            "保存后仅更新当前用户的本程序启动项，使用当前程序和配置路径。".into(),
        ),
        Some(Err(error)) => (None, format!("启动项暂不可编辑：{error}")),
        None => (
            None,
            "测试目录模式不修改开机启动；请在真实桌面工作区中设置。".into(),
        ),
    };
    SettingsDraft {
        enabled: manager.requested_enabled,
        shown: manager.requested_shown,
        double_click_desktop: manager.model.config().preferences.double_click_desktop,
        hotkey: manager.model.config().preferences.hotkey_enabled,
        shortcuts: manager.model.config().preferences.shortcuts.clone(),
        page: crate::ui::settings::SettingsPage::General,
        docks: dock::items(manager),
        appearance: appearance::snapshot(manager),
        layers: manager
            .model
            .config()
            .box_stack()
            .into_iter()
            .rev()
            .filter_map(|id| {
                manager
                    .model
                    .config()
                    .groups
                    .iter()
                    .find(|group| group.id == id)
                    .map(|group| crate::ui::settings::LayerItem {
                        id,
                        name: group.name.clone(),
                    })
            })
            .collect(),
        layer_defaults: manager
            .model
            .config()
            .default_box_stack()
            .into_iter()
            .rev()
            .collect(),
        animation_fps: manager.model.config().preferences.animation_fps,
        startup,
        startup_note,
        error: if let Some(error) = &manager.shell_catalog_error {
            error.clone()
        } else if manager.model.config().preferences.hotkey_enabled
            && manager
                .hotkey
                .as_ref()
                .is_none_or(|set| !set.matches(&manager.model.config().preferences.shortcuts))
        {
            "快捷键尚未注册成功，可能与其他程序冲突；在快捷键页保存可重试。".into()
        } else {
            String::new()
        },
    }
}
pub(super) fn show(cell: &RefCell<Manager>) -> AppResult<()> {
    show_at(cell, crate::ui::settings::SettingsPage::General, None)
}
pub(super) fn show_at(
    cell: &RefCell<Manager>,
    page: crate::ui::settings::SettingsPage,
    selected: Option<GroupId>,
) -> AppResult<()> {
    let mut draft = snapshot(&cell.borrow());
    draft.page = page;
    draft.appearance.selected = selected;
    loop {
        // Never borrow Manager while the native dialog dispatches its nested loop.
        let themes = cell.borrow().themes.clone();
        let images = cell.borrow().images.clone();
        let Some(edited) =
            crate::platform::windows::dialog::edit_settings(draft, Some(themes), Some(images))?
        else {
            return Ok(());
        };
        let result = apply(&mut cell.borrow_mut(), &edited);
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                draft = edited;
                draft.error = error.to_string();
            }
        }
    }
}
pub(super) fn apply(manager: &mut Manager, draft: &SettingsDraft) -> AppResult<()> {
    let staged = stage(&manager.model, draft)?;
    // Acquire a new hotkey first. Failure leaves the current setting unchanged.
    let staged_hotkey = Hotkey::prepare(
        manager.controller,
        draft.hotkey,
        &draft.shortcuts,
        manager.hotkey.as_ref(),
    )?;
    let old_enabled = manager.requested_enabled;
    manager.finish_selection()?;
    let before = manager.model.config().clone();
    let selection = manager.selection_snapshot()?;
    let old_shown = manager.requested_shown;
    let result = (|| -> AppResult<()> {
        // Disabling may happen immediately; enabling must follow the new
        // settings commit, window synchronization and save submission below.
        if !draft.enabled {
            manager.set_enabled(false)?;
        }
        if let (Some(startup), Some(enabled)) = (&mut manager.startup, draft.startup) {
            // No write for an unchanged checkbox; recheck in the adapter on changes.
            if startup.enabled()? != enabled {
                startup.set_enabled(enabled)?;
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let rollback = manager.set_enabled(old_enabled);
        manager.set_boxes_visible(old_shown);
        return Err(match rollback {
            Ok(()) => error,
            Err(rollback) => format!("{error}；恢复原整理状态失败：{rollback}").into(),
        });
    }
    manager.hotkey = staged_hotkey.commit(manager.hotkey.take());
    manager.model = staged;
    manager.record_organization(before, selection);
    manager.sync_boxes(false)?;
    for cell in manager.boxes.values() {
        cell.borrow_mut().set_animation_fps(draft.animation_fps);
    }
    manager.set_boxes_visible(draft.shown);
    manager.save();
    manager.set_enabled(draft.enabled)?;
    manager.set_boxes_visible(draft.shown);
    Ok(())
}

fn stage(model: &Workspace, draft: &SettingsDraft) -> AppResult<Workspace> {
    let order: Vec<_> = draft.layers.iter().rev().map(|item| item.id).collect();
    let mut staged = model.clone();
    appearance::apply(&mut staged, &draft.appearance)?;
    let mut ids = BTreeSet::new();
    for item in &draft.docks {
        if !ids.insert(item.id) || !model.config().box_stack().contains(&item.id) {
            return Err("Dock 设置包含重复或已失效盒子".into());
        }
        dock::apply(&mut staged, item.id, &item.draft)?;
    }
    staged.set_hotkey_enabled(draft.hotkey);
    staged.set_double_click_desktop(draft.double_click_desktop);
    staged.set_shortcuts(draft.shortcuts.clone())?;
    staged.set_animation_fps(draft.animation_fps);
    staged.set_layer_order(order)?;
    staged.config().validate()?;
    Ok(staged)
}

#[cfg(test)]
#[path = "settings_checks.rs"]
mod checks;

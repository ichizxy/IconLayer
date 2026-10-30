use super::*;
use crate::platform::windows::dialog;

pub(super) fn drain(cell: &RefCell<Manager>) {
    if cell.borrow().dialog_active {
        return;
    }
    cell.borrow_mut().dialog_active = true;
    loop {
        let action = { cell.borrow().port.queue.borrow_mut().pop_front() };
        let Some(action) = action else {
            cell.borrow_mut().dialog_active = false;
            return;
        };
        // Name/folder dialogs run nested message loops without a Manager borrow.
        let prepared = match action {
            Action::NewFolder(parent) => {
                match dialog::text("新建虚拟文件夹", "名称", "新文件夹", 120) {
                    Ok(Some(name)) => Some(Edit::CreateFolder(parent, name)),
                    Ok(None) => None,
                    Err(error) => {
                        cell.borrow().report(&error.to_string());
                        None
                    }
                }
            }
            Action::EditAppearance(id) => {
                if let Err(error) = settings::show_at(
                    cell,
                    crate::ui::settings::SettingsPage::Appearance,
                    Some(id),
                ) {
                    cell.borrow().report(&error.to_string());
                }
                None
            }
            Action::EditDock(id) => {
                let value = {
                    let manager = cell.borrow();
                    dock::snapshot(&manager, id)
                };
                value.and_then(|value| match dialog::edit_dock("Dock 设置", value) {
                    Ok(Some(draft)) => Some(Edit::Dock(id, draft)),
                    Ok(None) => None,
                    Err(error) => {
                        cell.borrow().report(&error.to_string());
                        None
                    }
                })
            }
            Action::NewDock => match dialog::text("新建 Dock", "名称", "Dock", 120) {
                Ok(Some(name)) => Some(Edit::CreateDock(name)),
                Ok(None) => None,
                Err(error) => {
                    cell.borrow().report(&error.to_string());
                    None
                }
            },
            Action::Remove(id) => {
                let group = cell
                    .borrow()
                    .model
                    .config()
                    .groups
                    .iter()
                    .find(|g| g.id == id)
                    .cloned();
                group.and_then(|group| {
                    let description = if matches!(group.kind, GroupKind::Directory { .. }) {
                        "只取消目录映射，目录和真实文件均会保留。"
                    } else if cell.borrow().model.config().folder_parent(id).is_some() {
                        "映射和子文件夹提升到上级；真实文件不移动、不删除。"
                    } else {
                        "桌面原有图标由 Windows 桌面显示；外部目录的引用只解除映射。真实文件不移动、不删除。"
                    };
                    let text = format!("解散“{}”？\n\n{description}", group.name);
                    let owner = cell.borrow().controller;
                    let confirmed = unsafe {
                        MessageBoxW(
                            owner,
                            wide(&text).as_ptr(),
                            wide("解散盒子").as_ptr(),
                            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                        ) == IDYES
                    };
                    confirmed.then_some(Edit::Dissolve(id))
                })
            }
            Action::BackupLoad => {
                if let Err(error) = backup_workflow::choose(cell) {
                    cell.borrow().report(&error.to_string());
                }
                None
            }
            Action::BackupConfirm(config, source) => {
                if let Err(error) = backup_workflow::confirm(cell, config, source) {
                    cell.borrow().report(&error);
                }
                None
            }
            Action::Settings => {
                if let Err(error) = settings::show(cell) {
                    cell.borrow().report(&error.to_string());
                }
                None
            }
            Action::NewClassification => {
                match dialog::text("创建分类盒子", "盒子名称", "新分组", 120) {
                    Ok(Some(name)) => Some(Edit::Create(name, GroupKind::Classification)),
                    Ok(None) => None,
                    Err(e) => {
                        cell.borrow().report(&e.to_string());
                        None
                    }
                }
            }
            Action::NewDirectory => match dialog::folder() {
                Ok(Some(root)) => {
                    let name = root
                        .file_name()
                        .unwrap_or(root.as_os_str())
                        .to_string_lossy()
                        .into_owned();
                    Some(Edit::Create(name, GroupKind::Directory { root }))
                }
                Ok(None) => None,
                Err(e) => {
                    cell.borrow().report(&e.to_string());
                    None
                }
            },
            Action::EditRules => {
                let (rules, targets) = {
                    let manager = cell.borrow();
                    (manager.model.config().rules.clone(), manager.port.targets())
                };
                match dialog::edit_rules(rules, targets) {
                    Ok(Some(rules)) => Some(Edit::Rules(rules)),
                    Ok(None) => None,
                    Err(e) => {
                        cell.borrow().report(&e.to_string());
                        None
                    }
                }
            }
            Action::Rename(id) => {
                let name = cell
                    .borrow()
                    .model
                    .config()
                    .groups
                    .iter()
                    .find(|g| g.id == id)
                    .map(|g| g.name.clone());
                name.and_then(
                    |name| match dialog::text("重命名盒子", "盒子名称", &name, 120) {
                        Ok(Some(name)) => Some(Edit::Rename(id, name)),
                        Ok(None) => None,
                        Err(e) => {
                            cell.borrow().report(&e.to_string());
                            None
                        }
                    },
                )
            }
            action => Some(Edit::Action(action)),
        };
        if let Some(edit) = prepared {
            let mut manager = cell.borrow_mut();
            if let Err(error) = apply(&mut manager, edit) {
                manager.report(&error);
            }
        }
    }
}
pub(super) enum Edit {
    CreateFolder(GroupId, String),
    CreateDock(String),
    Dock(GroupId, crate::ui::dock::DockDraft),
    Dissolve(GroupId),
    Create(String, GroupKind),
    Rename(GroupId, String),
    Rules(Vec<crate::domain::organizer::Rule>),
    Action(Action),
}
pub(super) fn apply(manager: &mut Manager, edit: Edit) -> Result<(), String> {
    if let Edit::Action(Action::OpenFolder(id)) = edit {
        return manager.open_folder(id);
    }
    if let Edit::Action(Action::CloseFolder(id)) = edit {
        return manager.close_folder(id);
    }
    if let Edit::Action(Action::BackupSave) = edit {
        return backup_workflow::save(manager);
    }
    if let Edit::Action(Action::BackupRestore {
        incoming,
        expected,
        safety_backup,
    }) = edit
    {
        return backup_workflow::restore(manager, *incoming, &expected, &safety_backup);
    }
    if let Edit::Action(Action::Undo) = edit {
        return manager.undo();
    }
    if let Edit::Action(Action::AnimationFps(rate)) = edit {
        manager.model.set_animation_fps(rate);
        for cell in manager.boxes.values() {
            cell.borrow_mut().set_animation_fps(rate);
        }
        manager.save();
        return Ok(());
    }
    if let Edit::Action(Action::ToggleBoxes) = edit {
        manager.toggle_boxes();
        return Ok(());
    }
    if let Edit::Action(Action::ToggleEnabled) = edit {
        return manager
            .set_enabled(!manager.requested_enabled)
            .map_err(|e| e.to_string());
    }
    if let Edit::Action(Action::Exit) = edit {
        unsafe {
            PostQuitMessage(0);
        }
        return Ok(());
    }
    if let Edit::Action(Action::Layout(id, layout)) = edit {
        if manager.model.config().groups.iter().any(|g| g.id == id) {
            manager.finish_selection()?;
            let before = manager.model.config().clone();
            let selected = manager.selection_snapshot()?;
            manager
                .model
                .update_dock_layout(id, layout, &desktop::monitors())?;
            manager.record_organization(before, selected);
            if manager
                .model
                .config()
                .presentation
                .get(&id)
                .is_some_and(|p| p.dock.is_some())
            {
                manager.sync_boxes(false).map_err(|e| e.to_string())?;
            }
            unsafe {
                SetTimer(manager.controller, 3, 400, None);
            }
        }
        return Ok(());
    }
    if let Edit::Action(Action::Refresh) = edit {
        manager.refresh_shell();
        if let Some(feed) = &manager.feed {
            feed.refresh();
        }
        return Ok(());
    }
    manager.finish_selection()?;
    let before = manager.model.config().clone();
    let selected = manager.selection_snapshot()?;
    manager.capture_layouts()?;
    let mut notice = None;
    match edit {
        Edit::CreateFolder(parent, name) => {
            let mut layout = manager
                .model
                .config()
                .groups
                .iter()
                .find(|g| g.id == parent)
                .ok_or("上级盒子已不存在")?
                .layout
                .clone();
            layout.rect.x = layout.rect.x.saturating_add(32);
            layout.rect.y = layout.rect.y.saturating_add(32);
            layout.rect.width = 420;
            layout.rect.height = 360;
            layout.collapsed = false;
            layout.recover(&desktop::monitors());
            let id = manager.model.create_folder(parent, name, layout)?;
            manager.mark_folder_open(id);
        }
        Edit::Action(Action::ReparentFolder(id, parent, before)) => {
            manager.model.reparent_folder(id, parent, before)?
        }
        Edit::Action(Action::SetFoldersHidden(parent, ids, hidden)) => {
            manager.model.set_folders_hidden(parent, &ids, hidden)?
        }
        Edit::CreateDock(name) => dock::new(manager, name)?,
        Edit::Dock(id, draft) => dock::apply(&mut manager.model, id, &draft)?,
        Edit::Action(Action::ConfigureDock(id, options)) => {
            manager
                .model
                .configure_dock(id, options, &desktop::monitors())?
        }
        Edit::Action(Action::Layer(id, change)) => manager.model.change_layer(id, change)?,
        Edit::Action(Action::ResetLayers) => manager.model.set_layer_order(Vec::new())?,
        Edit::Dissolve(id) => manager.model.dissolve_group(id, &desktop::monitors())?,
        Edit::Action(Action::CleanMissing) => {
            let count = manager.model.clean_missing_references()?;
            notice = Some(format!("已清理 {count} 个失效映射 · 原文件保持不变"));
        }
        Edit::Action(Action::Display(id, change)) => manager.model.edit_display(id, change)?,
        Edit::Action(Action::ResetDisplay(id)) => manager.model.reset_display(id)?,
        Edit::Action(Action::Filenames(names)) => manager.model.set_filenames(names)?,
        Edit::Create(name, kind) => {
            let mut layout = BoxLayout::default();
            // Offset newly created boxes, then clamp on the current monitor.
            if let Some(cell) = manager.boxes.values().last() {
                layout.rect = cell.borrow().app.layout.rect;
                layout.rect.x = layout.rect.x.saturating_add(40);
                layout.rect.y = layout.rect.y.saturating_add(40);
            }
            layout.recover(&desktop::monitors());
            manager.model.create_group(name, kind, layout)?;
        }
        Edit::Rename(id, name) => manager.model.rename_group(id, name)?,
        Edit::Rules(rules) => manager.model.replace_rules(rules)?,
        Edit::Action(Action::Remove(id)) => manager.model.remove_group(id)?,
        Edit::Action(Action::Assign(paths, target)) => {
            manager.model.assign_targets(&paths, target)?
        }
        Edit::Action(Action::RemoveMappings(id, paths)) => {
            for path in paths {
                manager.model.remove_target(id, &path)?;
            }
        }
        _ => return Ok(()),
    }
    manager.record_organization(before, selected);
    if let Some(feed) = &manager.feed {
        feed.set_roots(manager.model.scan_roots().into_iter().collect());
    }
    manager.sync_boxes(false).map_err(|e| e.to_string())?;
    manager.save();
    if let Some(text) = notice {
        backup_workflow::status(manager, &text);
    }
    Ok(())
}

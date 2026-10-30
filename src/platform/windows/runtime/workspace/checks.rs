use super::*;
mod activation_keys;
mod appearance;
mod backups;
mod desktop_release;
mod dissolve;
mod dock;
mod file_sync;
pub(super) mod fixture;
mod folders;
mod gesture_cancel;
mod images;
mod layers;
mod native_references;
mod presentation;
mod presentation_free;
mod selection;
mod selection_keys;
mod shell_drag;
mod shortcut_targets;
mod shortcuts;
mod snapping;
mod undo;

/// Exercises actual workspace-to-window reconciliation without global input
/// injection or Shell opens. File-operation cases own separate generated data;
/// the baseline fixture is checked byte-for-byte even when a case fails.
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let result = if std::env::args().any(|arg| arg == "--free-layout-check") {
        presentation::run(cell)
    } else {
        run_all(cell)
    };
    let manager = cell.borrow();
    let fixture = manager
        .diagnostic_fixture
        .as_ref()
        .ok_or("缺少独立测试夹具")?;
    let integrity = fixture.verify();
    println!(
        "{}",
        serde_json::json!({"isolated_fixture":fixture.root,"fixture_integrity":integrity.is_ok(),"suite_passed":result.is_ok(),"shared_demo_modified":false})
    );
    result?;
    integrity
}
fn fixture_root(cell: &RefCell<Manager>) -> AppResult<PathBuf> {
    Ok(cell
        .borrow()
        .diagnostic_fixture
        .as_ref()
        .ok_or("缺少独立测试夹具")?
        .root
        .clone())
}
fn run_all(cell: &RefCell<Manager>) -> AppResult<()> {
    let mut manager = cell.borrow_mut();
    manager.capture_layouts()?;
    let saved = manager.model.clone();
    let count = manager.boxes.len();
    let path = manager
        .model
        .project()
        .into_iter()
        .filter(|g| matches!(g.group.kind, GroupKind::Classification))
        .flat_map(|g| g.items)
        .next()
        .and_then(|item| item.target.file_path().map(ToOwned::to_owned));
    let result = (|| -> AppResult<()> {
        for index in 0..6 {
            let id = manager.model.create_group(
                format!("生命周期测试 {index}"),
                GroupKind::Classification,
                BoxLayout::default(),
            )?;
            manager.sync_boxes(false)?;
            if manager.boxes.len() != count + 1 {
                return Err("创建盒子未生成对应窗口".into());
            }
            let (front, back) = {
                let state = manager.boxes[&id].borrow();
                (state.front, state.back)
            };
            manager.model.rename_group(id, "已重命名".into())?;
            if let Some(path) = &path {
                manager.model.assign(std::slice::from_ref(path), id)?;
            }
            manager.sync_boxes(false)?;
            if manager.boxes[&id].borrow().app.title != "已重命名" {
                return Err("盒子重命名未更新显示".into());
            }
            if let Some(path) = &path {
                if manager.boxes[&id]
                    .borrow()
                    .app
                    .items
                    .iter()
                    .all(|item| item.target.file_path() != Some(path.as_path()))
                {
                    return Err("手动归属未更新窗口项目".into());
                }
            }
            manager.model.remove_group(id)?;
            manager.sync_boxes(false)?;
            unsafe {
                if IsWindow(front) != 0 || IsWindow(back) != 0 {
                    return Err("移除盒子后窗口仍存活".into());
                }
            }
            if manager.boxes.len() != count {
                return Err("移除盒子后窗口数未恢复".into());
            }
            manager.model = saved.clone();
            manager.sync_boxes(false)?;
        }
        Ok(())
    })();
    manager.model = saved;
    manager.sync_boxes(true)?;
    result?;
    drop(manager);
    check_visibility_and_settings(cell)?;
    check_mapping_drop(cell)?;
    shell_drag::run(cell)?;
    selection::run(cell)?;
    undo::run(cell)?;
    presentation::run(cell)?;
    desktop_release::run(cell)?;
    dissolve::run(cell)?;
    backups::run(cell)?;
    native_references::run(cell)?;
    snapping::run(cell)?;
    shortcuts::run(cell)?;
    layers::run(cell)?;
    dock::run(cell)?;
    folders::run(cell)?;
    appearance::run(cell)?;
    images::run(cell)?;
    file_sync::run(cell)?;
    shortcut_targets::run(cell)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "workspace_lifecycle":"passed","cycles":6,"create_rename_assign_remove":true,
            "model_restored":true,"user_files_changed":false,"generated_fixture_move_exercised":true,"human_gestures":"not tested"
        }))?
    );
    Ok(())
}

fn check_mapping_drop(cell: &RefCell<Manager>) -> AppResult<()> {
    use windows::Win32::{
        Foundation::POINTL,
        System::{Ole::*, SystemServices::*},
    };
    let saved = cell.borrow().model.clone();
    let directory_fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test/output")
        .join(format!(
            "ole-directory-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
    std::fs::create_dir_all(&directory_fixture)?;
    let result = (|| -> AppResult<()> {
        let path = cell
            .borrow()
            .model
            .project()
            .into_iter()
            .flat_map(|g| g.items)
            .next()
            .ok_or("拖放检查需要至少一个夹具项目")?
            .target
            .file_path()
            .ok_or("拖放检查需要文件项目")?
            .to_owned();
        let existed = path.exists();
        let id = cell.borrow_mut().model.create_group(
            "OLE 映射检查".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )?;
        cell.borrow_mut().sync_boxes(false)?;
        let (target, title, blank) = {
            let manager = cell.borrow();
            let state = manager.boxes[&id].borrow();
            let target = state
                .drop_registration
                .as_ref()
                .ok_or("没有注册 OLE 目标")?
                .target
                .clone();
            let rect = state.app.layout.rect;
            (
                target,
                POINTL {
                    x: rect.x + state.view.px(55),
                    y: rect.y + state.view.px(20),
                },
                POINTL {
                    x: rect.x + state.view.px(55),
                    y: rect.y + state.view.px(85),
                },
            )
        };
        let data = ole::file_data(std::slice::from_ref(&path))?;
        let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        unsafe {
            let mut effect = DROPEFFECT_MOVE;
            target.DragEnter(&data, MK_SHIFT, title, &mut effect)?;
            if effect != DROPEFFECT_NONE {
                return Err("分类盒子错误接受了物理移动".into());
            }
            target.DragLeave()?;
            // Hidden windows must not accept a retained COM target either.
            cell.borrow_mut().desktop_session.set_boxes_visible(false);
            cell.borrow_mut().update_visibility();
            let mut effect = all;
            target.DragEnter(&data, MK_LBUTTON, title, &mut effect)?;
            if effect != DROPEFFECT_NONE {
                return Err("隐藏盒子仍接受拖放".into());
            }
            target.DragLeave()?;
            cell.borrow_mut().desktop_session.set_boxes_visible(true);
            cell.borrow_mut().update_visibility();
            let mut effect = all;
            target.DragEnter(&data, MK_SHIFT, title, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("标题栏未返回映射效果".into());
            }
            target.Drop(&data, MK_SHIFT, title, &mut effect)?;
            if effect != DROPEFFECT_LINK
                || cell.borrow().model.config().manual.get(&path) != Some(&id)
            {
                return Err("OLE 放下后未同步提交手动归属".into());
            }
            if path.exists() != existed {
                return Err("映射拖放改变了原文件存在状态".into());
            }
            // Empty region rejects drops while the title remains a drop entry.
            {
                let manager = cell.borrow();
                let mut state = manager.boxes[&id].borrow_mut();
                state.app.layout.pass_blank = true;
                state.app.layout.collapsed = true;
                state.redraw();
            }
            let mut effect = all;
            target.DragEnter(&data, MK_LBUTTON, blank, &mut effect)?;
            if effect != DROPEFFECT_NONE {
                return Err("折叠后的原内容区域仍接收拖入".into());
            }
            effect = all;
            target.DragOver(MK_LBUTTON, title, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("折叠标题栏未保留拖入入口".into());
            }
            target.DragLeave()?;
            cell.borrow_mut().model.remove_group(id)?;
            cell.borrow_mut().sync_boxes(false)?;
            let mut effect = all;
            target.DragEnter(&data, MK_LBUTTON, title, &mut effect)?;
            if effect != DROPEFFECT_NONE {
                return Err("已移除的盒子仍接受拖放".into());
            }
            target.DragLeave()?;
        }
        // Exercise the directory adapter's modifier negotiation without copying
        // anything; the separate transfer check owns all real file fixtures.
        let root = directory_fixture.clone();
        let id = cell.borrow_mut().model.create_group(
            "OLE 目录检查".into(),
            GroupKind::Directory { root },
            BoxLayout::default(),
        )?;
        cell.borrow_mut().sync_boxes(false)?;
        let (target, title) = {
            let manager = cell.borrow();
            let state = manager.boxes[&id].borrow();
            (
                state
                    .drop_registration
                    .as_ref()
                    .ok_or("目录目标未注册")?
                    .target
                    .clone(),
                POINTL {
                    x: state.app.layout.rect.x + state.view.px(55),
                    y: state.app.layout.rect.y + state.view.px(20),
                },
            )
        };
        let source = fixture_root(cell)?.join("计划.txt");
        let data = ole::file_data(&[source])?;
        unsafe {
            let mut effect = all;
            target.DragEnter(&data, MK_LBUTTON, title, &mut effect)?;
            if effect != DROPEFFECT_NONE {
                return Err("目录目标默认执行了真实文件操作".into());
            }
            for (keys, expected) in [
                (MK_CONTROL, DROPEFFECT_COPY),
                (MK_SHIFT, DROPEFFECT_MOVE),
                (MK_CONTROL | MK_SHIFT, DROPEFFECT_NONE),
            ] {
                effect = all;
                target.DragOver(MK_LBUTTON | keys, title, &mut effect)?;
                if effect != expected {
                    return Err(format!("目录目标修饰键协商错误：{effect:?} / {expected:?}").into());
                }
            }
            target.DragLeave()?;
        }
        Ok(())
    })();
    cell.borrow_mut().model = saved;
    cell.borrow_mut().sync_boxes(true)?;
    std::fs::remove_dir(directory_fixture)?;
    result?;
    println!(
        "{}",
        serde_json::json!({"ole_mapping_protocol":"passed","directory_effect_negotiation":"passed","title_entry":true,"collapsed_area_rejected":true,"removed_target_rejected":true,"source_files_changed":false,"mouse_drag_gesture":"not tested"})
    );
    Ok(())
}

fn check_visibility_and_settings(cell: &RefCell<Manager>) -> AppResult<()> {
    use crate::{application::ports::StartupRegistration, ui::settings::SettingsDraft};
    struct FailedStartup;
    impl StartupRegistration for FailedStartup {
        fn enabled(&self) -> AppResult<bool> {
            Ok(false)
        }
        fn set_enabled(&mut self, _: bool) -> AppResult<()> {
            Err("injected startup write failure".into())
        }
    }
    let mut manager = cell.borrow_mut();
    let saved = manager.model.clone();
    let original_enabled = manager.requested_enabled;
    let original_shown = manager.desktop_session.boxes_visible();
    let original_startup = manager.startup.take();
    let layout = serde_json::to_value(manager.model.config())?;
    let assert_visibility = |manager: &Manager, expected: bool| -> AppResult<()> {
        for state in manager.boxes.values() {
            let state = state.borrow();
            for surface in [state.front, state.back] {
                let visible =
                    unsafe { GetWindowLongPtrW(surface, GWL_STYLE) as u32 & WS_VISIBLE != 0 };
                if visible != expected || state.shown != expected {
                    return Err("盒子双表面的显示状态不一致".into());
                }
            }
        }
        Ok(())
    };
    let result = (|| -> AppResult<()> {
        manager.set_enabled(true)?;
        for _ in 0..6 {
            manager.toggle_boxes();
            assert_visibility(&manager, false)?;
            // Reattach without making hidden windows visible.
            for state in manager.boxes.values() {
                host::recover(state);
            }
            assert_visibility(&manager, false)?;
            manager.toggle_boxes();
            assert_visibility(&manager, true)?;
        }
        if serde_json::to_value(manager.model.config())? != layout {
            return Err("临时隐藏改变了持久布局".into());
        }
        manager.set_enabled(false)?;
        assert_visibility(&manager, false)?;
        manager.desktop_session.toggle_boxes();
        assert!(!manager.desktop_session.enabled());
        manager.set_enabled(true)?;
        assert_visibility(&manager, true)?;
        manager.set_boxes_visible(false);
        // Transient namespace failure restores icons while preserving user intent.
        manager.shell_ready = false;
        manager.desktop_session.disable()?;
        manager.update_visibility();
        manager.set_enabled(true)?;
        assert_visibility(&manager, false)?;
        manager.shell_ready = true;
        manager.set_enabled(true)?;
        assert_visibility(&manager, false)?;
        manager.set_boxes_visible(true);
        manager.startup = Some(Box::new(FailedStartup));
        let draft = SettingsDraft {
            double_click_desktop: true,
            enabled: false,
            shown: false,
            hotkey: false,
            shortcuts: manager.model.config().preferences.shortcuts.clone(),
            page: Default::default(),
            appearance: settings::snapshot(&manager).appearance,
            docks: settings::snapshot(&manager).docks,
            layers: settings::snapshot(&manager).layers,
            layer_defaults: manager
                .model
                .config()
                .default_box_stack()
                .into_iter()
                .rev()
                .collect(),
            animation_fps: crate::domain::preferences::FrameRate::Fps120,
            startup: Some(true),
            startup_note: String::new(),
            error: String::new(),
        };
        if settings::apply(&mut manager, &draft).is_ok() || !manager.desktop_session.enabled() {
            return Err("启动项写入失败未回滚整理状态".into());
        }
        assert_visibility(&manager, true)?;
        if serde_json::to_value(manager.model.config())? != layout {
            return Err("设置失败仍改变了持久配置".into());
        }
        manager.startup = None;
        let hotkey = manager.hotkey.is_some();
        for rate in crate::domain::preferences::FrameRate::ALL {
            settings::apply(
                &mut manager,
                &SettingsDraft {
                    startup: None,
                    enabled: true,
                    shown: true,
                    hotkey,
                    animation_fps: rate,
                    ..draft.clone()
                },
            )?;
            if manager.model.config().preferences.animation_fps != rate
                || manager
                    .boxes
                    .values()
                    .any(|cell| cell.borrow().config.preferences.animation_fps != rate)
            {
                return Err("动画帧率没有同步到所有盒子".into());
            }
        }
        // Release and reacquire only a chord we already successfully owned.
        for double_click_desktop in [false, true] {
            settings::apply(
                &mut manager,
                &SettingsDraft {
                    double_click_desktop,
                    startup: None,
                    enabled: true,
                    shown: true,
                    hotkey,
                    ..draft.clone()
                },
            )?;
            if manager.model.config().preferences.double_click_desktop != double_click_desktop
                || settings::snapshot(&manager).double_click_desktop != double_click_desktop
            {
                return Err("常规设置没有同步空白双击开关".into());
            }
        }
        if manager.hotkey.is_some() {
            settings::apply(
                &mut manager,
                &SettingsDraft {
                    startup: None,
                    enabled: true,
                    shown: true,
                    ..draft.clone()
                },
            )?;
            if manager.hotkey.is_some() {
                return Err("快捷键关闭后未释放".into());
            }
            settings::apply(
                &mut manager,
                &SettingsDraft {
                    startup: None,
                    enabled: true,
                    shown: true,
                    hotkey: true,
                    ..draft
                },
            )?;
            if manager.hotkey.is_none() {
                return Err("快捷键未重新注册".into());
            }
        }
        Ok(())
    })();
    manager.startup = original_startup;
    manager.model = saved;
    let rate = manager.model.config().preferences.animation_fps;
    for cell in manager.boxes.values() {
        cell.borrow_mut().set_animation_fps(rate);
    }
    manager.set_enabled(original_enabled)?;
    manager.desktop_session.set_boxes_visible(original_shown);
    manager.update_visibility();
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"workspace_visibility":"passed","hidden_recovery":"passed","failed_settings_rollback":"passed","all_boxes_frame_rates":"passed","startup_registry_written":false,"hotkey_registered":manager.hotkey.as_ref().is_some_and(|set|set.count()>0),"hotkey_count":manager.hotkey.as_ref().map_or(0,|set|set.count())})
    );
    Ok(())
}

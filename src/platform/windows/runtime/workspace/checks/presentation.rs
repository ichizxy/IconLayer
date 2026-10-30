use super::*;
use crate::{
    application::{ports::FileCatalog, workspace::DisplayEdit},
    domain::presentation::{FilenameVisibility, ViewMode},
    infrastructure::catalog::FsCatalog,
};
use windows::Win32::{
    Foundation::POINTL,
    System::{Ole::*, SystemServices::MK_LBUTTON},
};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};

fn apply(manager: &RefCell<Manager>, id: GroupId, change: DisplayEdit) -> AppResult<()> {
    commands::apply(
        &mut manager.borrow_mut(),
        commands::Edit::Action(Action::Display(id, change)),
    )
    .map_err(Into::into)
}

pub(super) fn run(manager: &RefCell<Manager>) -> AppResult<()> {
    let saved = manager.borrow().model.clone();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let snapshot = FsCatalog.scan(&root);
    let targets: Vec<_> = snapshot.items.iter().map(|i| i.target.clone()).collect();
    let contents: Vec<_> = snapshot
        .items
        .iter()
        .filter(|i| i.kind != crate::domain::catalog::ItemKind::Folder)
        .map(|i| {
            let path = i.target.file_path().unwrap().to_owned();
            let bytes = std::fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect();
    let result = (|| -> AppResult<()> {
        let id = manager.borrow_mut().model.create_group(
            "显示检查".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )?;
        manager.borrow_mut().model.assign_targets(&targets, id)?;
        manager.borrow_mut().model.refresh(vec![snapshot]);
        manager.borrow_mut().sync_boxes(false)?;
        let source = manager.borrow().boxes[&id].clone();
        {
            let mut state = source.borrow_mut();
            state.app.layout.pass_blank = true;
            state.app.layout.collapsed = false;
            state.redraw();
        }
        for mode in ViewMode::ALL {
            apply(manager, id, DisplayEdit::View(mode))?;
            let state = source.borrow();
            if state.app.presentation.view != mode
                || state.icon_size != state.view.px(mode.icon_size()).clamp(16, 256) as u32
            {
                return Err("视图或图标请求尺寸未更新".into());
            }
            let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
            if region.is_null() {
                return Err("输入区域检查分配失败".into());
            }
            // SAFETY: our live window, local HRGN; delete before returning.
            let valid = unsafe {
                let mut valid = GetWindowRgn(state.front, region) > 0;
                for slot in 0..targets.len().min(state.view.rows(&state.app)) {
                    let r = state.view.item_rect(&state.app, slot);
                    valid &= PtInRegion(region, r.x + r.width / 2, r.y + r.height / 2) != 0;
                }
                DeleteObject(region);
                valid
            };
            if !valid {
                return Err("图标网格完整项目未纳入实际窗口区域".into());
            }
        }
        apply(manager, id, DisplayEdit::View(ViewMode::List))?;
        let window = source.borrow().front;
        unsafe {
            SendMessageW(
                window,
                WM_MOUSEWHEEL,
                ((120usize) << 16) | windows::Win32::System::SystemServices::MK_CONTROL.0 as usize,
                0,
            )
        };
        commands::drain(manager);
        if source.borrow().app.presentation.view != ViewMode::SmallIcons
            || source.borrow().scroll_motion.active()
        {
            return Err("Ctrl+滚轮未切换视图或错误启动滚动".into());
        }
        manager.borrow_mut().undo()?;
        if source.borrow().app.presentation.view != ViewMode::List {
            return Err("视图撤销未同步窗口".into());
        }
        super::presentation_free::run(manager, id)?;
        apply(manager, id, DisplayEdit::Lock)?;
        let before = serde_json::to_value(&source.borrow().app.layout)?;
        unsafe {
            SendMessageW(window, WM_LBUTTONDOWN, 1, (20 << 16) | 70);
            SendMessageW(window, WM_MOUSEMOVE, 1, (90 << 16) | 140);
            SendMessageW(window, WM_LBUTTONUP, 0, (90 << 16) | 140);
        }
        commands::drain(manager);
        if source.borrow().drag.is_some()
            || serde_json::to_value(&source.borrow().app.layout)? != before
        {
            return Err("固定盒子仍被移动".into());
        }
        apply(manager, id, DisplayEdit::Hide(vec![targets[0].clone()]))?;
        if source
            .borrow()
            .app
            .items
            .iter()
            .any(|i| i.target == targets[0])
        {
            return Err("隐藏图标仍在视图中".into());
        }
        manager.borrow_mut().undo()?;
        if source
            .borrow()
            .app
            .items
            .iter()
            .all(|i| i.target != targets[0])
        {
            return Err("隐藏撤销未恢复图标".into());
        }
        let names = FilenameVisibility {
            hide_shortcut_extension: true,
            ..Default::default()
        };
        commands::apply(
            &mut manager.borrow_mut(),
            commands::Edit::Action(Action::Filenames(names)),
        )?;
        manager.borrow_mut().undo()?;
        if source.borrow().app.filenames != saved.config().preferences.filenames {
            return Err("名称设置未撤销".into());
        }

        // A directory's own source is the only unmodified drag that may reorder
        // its presentation. An identical external file list must still reject.
        let dir = manager.borrow_mut().model.create_group(
            "目录排序检查".into(),
            GroupKind::Directory { root },
            BoxLayout::default(),
        )?;
        manager.borrow_mut().sync_boxes(false)?;
        let (target, point, last, first) = {
            let manager = manager.borrow();
            let state = manager.boxes[&dir].borrow();
            let r = state.view.item_rect(&state.app, 0);
            (
                state.drop_registration.as_ref().unwrap().target.clone(),
                POINTL {
                    x: state.app.layout.rect.x + r.x + 4,
                    y: state.app.layout.rect.y + r.y + 4,
                },
                state.app.items.last().unwrap().target.clone(),
                state.app.items[0].target.clone(),
            )
        };
        let port = manager.borrow().port.clone();
        let data = ole::file_data(&[last.file_path().unwrap().to_owned()])?;
        let membership = manager.borrow().model.config().manual.clone();
        let references = manager.borrow().model.config().references.clone();
        let scope = port.begin_drag(dir, vec![last.clone()]);
        unsafe {
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            target.DragEnter(&data, MK_LBUTTON, point, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("内部目录排序未返回展示效果".into());
            }
            target.Drop(&data, MK_LBUTTON, point, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("内部目录排序未提交".into());
            }
        }
        drop(scope);
        if manager.borrow().boxes[&dir].borrow().app.items[0].target != last
            || manager.borrow().boxes[&dir].borrow().app.items[1].target != first
        {
            return Err("内部拖放没有插入目标前".into());
        }
        if manager.borrow().model.config().manual != membership
            || manager.borrow().model.config().references != references
        {
            return Err("目录排序改变了真实目录的引用关系".into());
        }
        unsafe {
            let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            target.DragEnter(&data, MK_LBUTTON, point, &mut effect)?;
            target.DragLeave()?;
            if effect != DROPEFFECT_NONE {
                return Err("外部目录拖入被误认为内部排序".into());
            }
        }
        for (path, bytes) in &contents {
            if std::fs::read(path)? != *bytes {
                return Err("展示检查改变了夹具内容".into());
            }
        }
        Ok(())
    })();
    let mut state = manager.borrow_mut();
    state.port.queue.borrow_mut().clear();
    state.pending_selection = None;
    state.deferred_selection.clear();
    state.history.clear();
    state.model = saved;
    state.sync_boxes(true)?;
    state.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"presentation":"passed","six_views_input_regions":true,"ctrl_wheel_and_undo":true,"locked_geometry":true,"hide_restore":true,"directory_internal_reorder":true,"external_directory_default_rejected":true,"fixture_bytes_unchanged":true,"global_input_injected":false,"human_gestures":"not tested"})
    );
    Ok(())
}

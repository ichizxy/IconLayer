use super::*;
use crate::{
    domain::dock::{DockAnchor, DockDirection, DockOptions},
    ui::dock::DockDraft,
};
use windows::Win32::{
    Foundation::POINTL,
    System::{Ole::*, SystemServices::MK_LBUTTON},
};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
mod zoom;

fn configure(cell: &RefCell<Manager>, id: GroupId, options: DockOptions) -> AppResult<()> {
    commands::apply(
        &mut cell.borrow_mut(),
        commands::Edit::Action(Action::ConfigureDock(id, Some(options))),
    )?;
    Ok(())
}
fn point(x: i32, y: i32) -> LPARAM {
    ((x as u16 as usize) | ((y as u16 as usize) << 16)) as isize
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    cell.borrow_mut().capture_layouts()?;
    let saved = cell.borrow().model.clone();
    let shown = cell.borrow().requested_shown;
    let files: Vec<_> = saved
        .project()
        .into_iter()
        .flat_map(|g| g.items)
        .filter_map(|i| {
            i.target
                .file_path()
                .filter(|p| p.is_file())
                .map(|p| (p.to_owned(), std::fs::read(p).unwrap()))
        })
        .collect();
    let result = (|| -> AppResult<()> {
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::CreateDock("Dock 原生检查".into()),
        )?;
        let id = cell
            .borrow()
            .model
            .config()
            .groups
            .iter()
            .find(|g| g.name == "Dock 原生检查")
            .ok_or("Dock 未创建")?
            .id;
        cell.borrow_mut().set_boxes_visible(true);
        let source = cell.borrow().boxes[&id].clone();
        let path = files.first().ok_or("Dock 检查需要夹具文件")?.0.clone();
        let (target, handle) = {
            let state = source.borrow();
            (
                state
                    .drop_registration
                    .as_ref()
                    .ok_or("Dock 未注册 OLE")?
                    .target
                    .clone(),
                POINTL {
                    x: state.app.layout.rect.x + state.view.px(18),
                    y: state.app.layout.rect.y + state.view.px(16),
                },
            )
        };
        let data = ole::file_data(std::slice::from_ref(&path))?;
        unsafe {
            let mut effect = DROPEFFECT_LINK | DROPEFFECT_MOVE | DROPEFFECT_COPY;
            target.DragEnter(&data, MK_LBUTTON, handle, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("Dock 手柄没有保留映射拖入入口".into());
            }
            target.Drop(&data, MK_LBUTTON, handle, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("Dock 映射放下效果错误".into());
            }
        }
        if cell.borrow().model.config().manual.get(&path) != Some(&id) {
            return Err("Dock 映射未提交".into());
        }
        let all: Vec<_> = saved
            .project()
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.target))
            .collect();
        cell.borrow_mut().model.assign_targets(&all, id)?;
        cell.borrow_mut().sync_boxes(false)?;
        for anchor in [
            DockAnchor::Bottom,
            DockAnchor::Top,
            DockAnchor::Left,
            DockAnchor::Right,
            DockAnchor::Free,
        ] {
            configure(
                cell,
                id,
                DockOptions {
                    anchor,
                    direction: DockDirection::Vertical,
                    max_length: 240,
                    show_names: true,
                    ..Default::default()
                },
            )?;
            let state = source.borrow();
            let dock = state
                .app
                .presentation
                .dock
                .as_ref()
                .ok_or("Dock 显示选项未到达窗口")?;
            let expected = dock.options.geometry(
                state.app.items.len(),
                &state.app.layout,
                &desktop::monitors(),
            );
            let mut actual = RECT::default();
            unsafe {
                GetWindowRect(state.front, &mut actual);
            }
            if state.app.layout.rect != expected
                || actual.right - actual.left != expected.width
                || actual.bottom - actual.top != expected.height
                || state.icon_size != state.view.icon_size(&state.app).clamp(16, 256) as u32
            {
                return Err("Dock 实际几何或图标请求大小不一致".into());
            }
            let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
            if region.is_null() {
                return Err("Dock 区域分配失败".into());
            }
            let valid = unsafe {
                let mut valid = GetWindowRgn(state.front, region) > 0;
                for y in (0..state.view.height(&state.app)).step_by(3) {
                    for x in (0..state.app.layout.rect.width).step_by(3) {
                        valid &= (PtInRegion(region, x, y) != 0)
                            == state.view.interactive(&state.app, x, y);
                    }
                }
                DeleteObject(region);
                valid
            };
            if !valid {
                return Err("Dock 原生输入区域和完整项目命中不一致".into());
            }
            if state
                .view
                .hit(&state.app, expected.width - 1, expected.height - 1)
                != Hit::Outside
            {
                return Err("Dock 圆角外仍接收输入".into());
            }
        }
        configure(
            cell,
            id,
            DockOptions {
                max_length: 120,
                ..Default::default()
            },
        )?;
        let front = source.borrow().front;
        unsafe {
            SendMessageW(
                front,
                WM_MOUSEWHEEL,
                ((120usize) << 16) | windows::Win32::System::SystemServices::MK_CONTROL.0 as usize,
                0,
            );
        }
        commands::drain(cell);
        if source
            .borrow()
            .app
            .presentation
            .dock
            .as_ref()
            .unwrap()
            .options
            .icon_size
            != 56
            || source.borrow().scroll_motion.active()
        {
            return Err("Dock Ctrl+滚轮未独立调整图标".into());
        }
        cell.borrow_mut().undo()?;
        if source
            .borrow()
            .app
            .presentation
            .dock
            .as_ref()
            .unwrap()
            .options
            .icon_size
            != 48
        {
            return Err("Dock 图标尺寸未撤销".into());
        }
        let shell = source.borrow_mut().shell.take();
        let coordinate = {
            let state = source.borrow();
            let rect = state.view.item_rect(&state.app, 0);
            point(rect.x + rect.width / 2, rect.y + rect.height / 2)
        };
        // Shell is detached from this own fixture surface, so successful routing
        // yields the local unavailable message and cannot actually open a file.
        unsafe {
            SendMessageW(front, WM_LBUTTONDOWN, 1, coordinate);
            SendMessageW(front, WM_LBUTTONUP, 0, coordinate);
        }
        if source.borrow().app.status != "Shell 服务不可用" {
            source.borrow_mut().shell = shell;
            return Err("Dock 单击没有进入打开用例".into());
        }
        source.borrow_mut().app.status = "double ignored".into();
        unsafe {
            SendMessageW(front, WM_LBUTTONDBLCLK, 0, coordinate);
        }
        if source.borrow().app.status != "double ignored" {
            source.borrow_mut().shell = shell;
            return Err("Dock 单击模式重复处理双击".into());
        }
        source.borrow_mut().app.status = "modifier selection".into();
        unsafe {
            SendMessageW(
                front,
                WM_LBUTTONDOWN,
                1 | windows::Win32::System::SystemServices::MK_SHIFT.0 as usize,
                coordinate,
            );
            SendMessageW(front, WM_LBUTTONUP, 0, coordinate);
        }
        let selection_only = source.borrow().app.status == "modifier selection";
        source.borrow_mut().shell = shell;
        if !selection_only {
            return Err("Dock 选择修饰键松开后错误打开".into());
        }
        commands::drain(cell);
        cell.borrow_mut().history.clear();
        let mut layout = source.borrow().app.layout.clone();
        layout.rect.x -= 30;
        layout.rect.y -= 40;
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::Action(Action::Layout(id, layout)),
        )?;
        if cell.borrow().model.config().presentation[&id]
            .dock
            .as_ref()
            .unwrap()
            .options
            .anchor
            != DockAnchor::Free
        {
            return Err("Dock 拖动未释放停靠".into());
        }
        cell.borrow_mut().undo()?;
        if source
            .borrow()
            .app
            .presentation
            .dock
            .as_ref()
            .unwrap()
            .options
            .anchor
            != DockAnchor::Bottom
        {
            return Err("Dock 停靠布局未单步撤销".into());
        }
        let mut draft = settings::snapshot(&cell.borrow());
        let row = draft.docks.iter_mut().find(|d| d.id == id).unwrap();
        row.draft = DockDraft {
            options: Some(DockOptions {
                anchor: DockAnchor::Right,
                ..Default::default()
            }),
            locked: true,
            opacity: 1,
            pass_blank: true,
        };
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        if !source.borrow().app.presentation.locked
            || !source.borrow().app.layout.pass_blank
            || source.borrow().app.layout.opacity != 1
        {
            return Err("Dock 分层设置未应用控制值".into());
        }
        let before = serde_json::to_vec(cell.borrow().model.config())?;
        draft
            .docks
            .iter_mut()
            .find(|d| d.id == id)
            .unwrap()
            .draft
            .options
            .as_mut()
            .unwrap()
            .icon_size = 0;
        draft.enabled = false;
        draft.hotkey = false;
        if settings::apply(&mut cell.borrow_mut(), &draft).is_ok()
            || serde_json::to_vec(cell.borrow().model.config())? != before
            || !cell.borrow().requested_enabled
        {
            return Err("非法 Dock 设置未在副作用前拒绝".into());
        }
        zoom::run(cell, id, &source)?;
        configure(cell, id, DockOptions::default())?;
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::Action(Action::ConfigureDock(id, None)),
        )?;
        if source.borrow().app.presentation.dock.is_some()
            || source.borrow().app.layout.rect.height != BoxLayout::default().rect.height
        {
            return Err("关闭 Dock 未恢复完整盒子布局".into());
        }
        for (path, bytes) in &files {
            if std::fs::read(path)? != *bytes {
                return Err("Dock 检查改变了夹具文件".into());
            }
        }
        Ok(())
    })();
    let mut manager = cell.borrow_mut();
    manager.port.queue.borrow_mut().clear();
    manager.history.clear();
    manager.pending_selection = None;
    manager.deferred_selection.clear();
    manager.model = saved;
    manager.restore_layouts();
    manager.sync_boxes(true)?;
    manager.set_boxes_visible(shown);
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"dock":"passed","native_geometry_and_full_item_regions":true,"five_anchors":true,"mapping_drop_no_file_move":true,"control_wheel_undo":true,"single_click_routing_without_shell_open":true,"modifier_selection_only":true,"settings_prevalidation":true,"box_layout_restored":true,"files_unchanged":true,"real_mouse_and_visuals":"not tested"})
    );
    Ok(())
}

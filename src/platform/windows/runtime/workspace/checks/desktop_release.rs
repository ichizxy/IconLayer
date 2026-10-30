use super::*;
use windows::Win32::{
    Foundation::POINTL,
    System::{Ole::*, SystemServices::MK_LBUTTON},
};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};

fn native_holes(receivers: &super::super::super::desktop_drop::DesktopTargets) -> AppResult<usize> {
    let mut checked = 0;
    for cell in &receivers.windows {
        let state = cell.borrow();
        let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
        if region.is_null() {
            return Err("检查区域分配失败".into());
        }
        let result = (|| -> AppResult<()> {
            if unsafe { GetWindowRgn(state.front, region) } <= 0 {
                return Err("桌面接收区域不可读".into());
            }
            for hole in &state.app.desktop_drop_holes {
                let left = hole.x.max(0);
                let top = hole.y.max(0);
                let right = (hole.x + hole.width).min(state.app.layout.rect.width);
                let bottom = (hole.y + hole.height).min(state.view.height(&state.app));
                if right > left && bottom > top {
                    let x = (left + right) / 2;
                    let y = (top + bottom) / 2;
                    if unsafe { PtInRegion(region, x, y) } != 0
                        || state.view.hit(&state.app, x, y) != Hit::Outside
                    {
                        return Err("接收面遮挡原生图标/目录投放区域".into());
                    }
                    checked += 1;
                }
            }
            Ok(())
        })();
        unsafe { DeleteObject(region) };
        result?;
    }
    Ok(checked)
}

pub(super) fn run(manager: &RefCell<Manager>) -> AppResult<()> {
    let saved = manager.borrow().model.clone();
    let (group, item) = manager
        .borrow()
        .model
        .project()
        .into_iter()
        .find_map(|g| {
            g.items
                .into_iter()
                .find(|i| i.target.file_path().is_some_and(|p| p.is_file()))
                .map(|i| (g.group.id, i))
        })
        .ok_or("需要真实工程夹具文件")?;
    let path = item.target.file_path().unwrap().to_owned();
    let bytes = std::fs::read(&path)?;
    let port = manager.borrow().port.clone();
    let monitor = desktop::monitors()
        .into_iter()
        .find(|m| m.primary)
        .ok_or("没有主显示器")?;
    let point = POINTL {
        x: monitor.work.x + monitor.work.width / 2,
        y: monitor.work.y + monitor.work.height / 2,
    };
    let mut native_exclusions = 0;
    let result = (|| -> AppResult<()> {
        let source = port.begin_drag(group, vec![item.target.clone()]);
        let receivers = super::super::super::desktop_drop::DesktopTargets::new(&port)?;
        let cell = receivers
            .windows
            .iter()
            .find(|c| c.borrow().app.layout.rect.contains(point.x, point.y))
            .ok_or("没有桌面拖放入口")?
            .clone();
        let (target, window) = {
            let state = cell.borrow();
            (
                state.drop_registration.as_ref().unwrap().target.clone(),
                state.front,
            )
        };
        let (data, mut effect) = ole::source_data(std::slice::from_ref(&item.target))?;
        unsafe {
            target.DragEnter(&data, MK_LBUTTON, point, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("拖回桌面错误地提供物理移动效果".into());
            }
            native_exclusions = native_holes(&receivers)?;
            target.Drop(&data, MK_LBUTTON, point, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("桌面展示归属未提交".into());
            }
        }
        drop(receivers);
        drop(source);
        if unsafe { IsWindow(window) } != 0 {
            return Err("拖放完成仍留有空白输入接收面".into());
        }
        let id = manager.borrow().model.config().classify(&item);
        if manager.borrow().boxes.contains_key(&id)
            || manager.borrow().model.config().presentation[&id]
                .desktop
                .is_none()
        {
            return Err("原生桌面归属不应创建自绘或输入窗口".into());
        }
        if std::fs::read(&path)? != bytes {
            return Err("拖回桌面修改了真实文件".into());
        }
        // The item can return to a normal box without a physical file transfer.
        port.map_drop(std::slice::from_ref(&item.target), group)?;
        if manager.borrow().model.config().classify(&item) != group {
            return Err("散放图标无法放回盒子".into());
        }
        let before = serde_json::to_value(manager.borrow().model.config())?;
        let source = port.begin_drag(group, vec![item.target.clone()]);
        let receivers = super::super::super::desktop_drop::DesktopTargets::new(&port)?;
        let windows: Vec<_> = receivers.windows.iter().map(|c| c.borrow().front).collect();
        drop(receivers);
        drop(source);
        if serde_json::to_value(manager.borrow().model.config())? != before
            || windows.iter().any(|w| unsafe { IsWindow(*w) } != 0)
        {
            return Err("取消拖放改变归属或遗留输入窗口".into());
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
        serde_json::json!({"desktop_release":"passed","same_source_destination_not_transferred":true,"custom_loose_windows":0,"native_item_regions_excluded_after_redraw":native_exclusions,"return_to_box":true,"cancel_destroys_receivers":true,"fixture_bytes_unchanged":true,"native_desktop_appearance":"separate read-only comparison","human_mouse_gesture":"not tested"})
    );
    Ok(())
}

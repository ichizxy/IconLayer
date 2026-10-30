//! Uses only the workspace fixture catalog; no physical file operation.
use super::*;
mod drag;
mod visibility;
use windows::Win32::{
    Foundation::POINTL,
    System::{Ole::*, SystemServices::MK_LBUTTON},
};
use windows_sys::Win32::Graphics::Gdi::*;
fn point(x: i32, y: i32) -> LPARAM {
    ((x as u16 as usize) | ((y as u16 as usize) << 16)) as isize
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    cell.borrow_mut().capture_layouts()?;
    let saved = cell.borrow().model.clone();
    let saved_open = cell.borrow().folder_open.clone();
    let files: Vec<_> = saved
        .project()
        .into_iter()
        .flat_map(|p| p.items)
        .filter_map(|i| i.target.file_path().map(ToOwned::to_owned))
        .filter(|p| p.is_file())
        .map(|p| std::fs::read(&p).map(|b| (p, b)))
        .collect::<Result<_, _>>()?;
    let path = files.first().ok_or("虚拟文件夹检查需要夹具文件")?.0.clone();
    let result = (|| -> AppResult<()> {
        for cycle in 0..6 {
            commands::apply(
                &mut cell.borrow_mut(),
                commands::Edit::CreateDock(format!("虚拟文件夹检查 {cycle}")),
            )?;
            let root = cell.borrow().model.config().groups.last().unwrap().id;
            let child =
                cell.borrow_mut()
                    .model
                    .create_folder(root, "工作".into(), BoxLayout::default())?;
            let grand = cell.borrow_mut().model.create_folder(
                child,
                "项目".into(),
                BoxLayout::default(),
            )?;
            cell.borrow_mut().sync_boxes(false)?;
            if cycle == 0 {
                drag::run(cell, root, child, grand)?;
                visibility::run(cell, root, child, grand)?;
            }
            if cell.borrow().boxes.contains_key(&child) || cell.borrow().boxes.contains_key(&grand)
            {
                return Err("未打开文件夹提前创建窗口".into());
            }
            let root_state = cell.borrow().boxes[&root].clone();
            let (front, rect, target, screen) = {
                let s = root_state.borrow();
                let index = s.app.folder_index(child).ok_or("Dock 缺少文件夹入口")?;
                let rect = s.view.item_rect(&s.app, index - s.view.first_index(&s.app));
                let x = rect.x + rect.width / 2;
                let y = rect.y + rect.height / 2;
                if s.view.hit(&s.app, x, y) != Hit::Folder(child) {
                    return Err("Dock 文件夹没有完整命中".into());
                }
                let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
                if region.is_null() {
                    return Err(std::io::Error::last_os_error().into());
                }
                let inside =
                    unsafe { GetWindowRgn(s.front, region) != 0 && PtInRegion(region, x, y) != 0 };
                unsafe {
                    DeleteObject(region);
                }
                if !inside {
                    return Err("Dock 文件夹被输入区域排除".into());
                }
                (
                    s.front,
                    rect,
                    s.drop_registration
                        .as_ref()
                        .ok_or("Dock 没有 OLE")?
                        .target
                        .clone(),
                    POINTL {
                        x: s.app.layout.rect.x + x,
                        y: s.app.layout.rect.y + y,
                    },
                )
            };
            let data = ole::file_data(std::slice::from_ref(&path))?;
            unsafe {
                let mut effect = DROPEFFECT_LINK | DROPEFFECT_MOVE | DROPEFFECT_COPY;
                target.DragEnter(&data, MK_LBUTTON, screen, &mut effect)?;
                if effect != DROPEFFECT_LINK {
                    return Err("拖到虚拟文件夹未选择映射效果".into());
                }
                target.Drop(&data, MK_LBUTTON, screen, &mut effect)?;
                if effect != DROPEFFECT_LINK {
                    return Err("虚拟文件夹放下效果错误".into());
                }
            }
            if cell.borrow().model.config().manual.get(&path) != Some(&child) {
                return Err("文件夹图标投放没有进入子级".into());
            }
            unsafe {
                SendMessageW(
                    front,
                    WM_LBUTTONDOWN,
                    MK_LBUTTON.0 as usize,
                    point(rect.x + rect.width / 2, rect.y + rect.height / 2),
                );
                SendMessageW(
                    front,
                    WM_MOUSEMOVE,
                    MK_LBUTTON.0 as usize,
                    point(rect.x + rect.width / 2 + 100, rect.y + rect.height / 2),
                );
                SendMessageW(
                    front,
                    WM_LBUTTONUP,
                    0,
                    point(rect.x + rect.width / 2, rect.y + rect.height / 2),
                );
            }
            commands::drain(cell);
            if cell.borrow().boxes.contains_key(&child) {
                return Err("拖动文件夹误触发打开".into());
            }
            unsafe {
                SendMessageW(
                    front,
                    WM_LBUTTONDOWN,
                    MK_LBUTTON.0 as usize,
                    point(rect.x + rect.width / 2, rect.y + rect.height / 2),
                );
                SendMessageW(
                    front,
                    WM_LBUTTONUP,
                    0,
                    point(rect.x + rect.width / 2, rect.y + rect.height / 2),
                );
            }
            commands::drain(cell);
            let child_state = cell
                .borrow()
                .boxes
                .get(&child)
                .cloned()
                .ok_or("Dock 单击没有打开文件夹")?;
            let child_front = child_state.borrow().front;
            if !child_state.borrow().app.keyboard_active {
                return Err("虚拟目录打开后未收到键盘焦点状态".into());
            }
            let grand_rect = {
                let s = child_state.borrow();
                let index = s.app.folder_index(grand).ok_or("子文件夹入口缺失")?;
                s.view.item_rect(&s.app, index - s.view.first_index(&s.app))
            };
            unsafe {
                SendMessageW(
                    child_front,
                    WM_LBUTTONDBLCLK,
                    0,
                    point(
                        grand_rect.x + grand_rect.width / 2,
                        grand_rect.y + grand_rect.height / 2,
                    ),
                );
            }
            commands::drain(cell);
            let grand_front = cell
                .borrow()
                .boxes
                .get(&grand)
                .ok_or("双击未打开多级文件夹")?
                .borrow()
                .front;
            unsafe {
                SendMessageW(grand_front, WM_KEYDOWN, 27, 0);
            }
            commands::drain(cell);
            if cell.borrow().boxes.contains_key(&grand) || unsafe { IsWindow(grand_front) } != 0 {
                return Err("Esc 未释放文件夹窗口".into());
            }
            cell.borrow_mut().close_folder(child)?;
            if cell.borrow().boxes.contains_key(&child) || unsafe { IsWindow(child_front) } != 0 {
                return Err("关闭未释放子文件夹窗口".into());
            }
            commands::apply(
                &mut cell.borrow_mut(),
                commands::Edit::Action(Action::ReparentFolder(child, Some(2), None)),
            )?;
            if cell.borrow().model.config().folder_label(grand) != "文档 / 工作 / 项目" {
                return Err("移动父级未更新层级路径".into());
            }
            commands::apply(&mut cell.borrow_mut(), commands::Edit::Dissolve(child))?;
            if cell.borrow().model.config().manual.get(&path) != Some(&2)
                || cell.borrow().model.config().folder_parent(grand) != Some(2)
            {
                return Err("解散未提升映射/子文件夹".into());
            }
            let mut m = cell.borrow_mut();
            m.model = saved.clone();
            m.folder_open = saved_open.clone();
            m.sync_boxes(true)?;
            if unsafe { IsWindow(front) } != 0 {
                return Err("文件夹测试遗留根窗口".into());
            }
        }
        for (path, bytes) in &files {
            if std::fs::read(path)? != *bytes {
                return Err("文件夹整理改变了夹具文件".into());
            }
        }
        Ok(())
    })();
    let mut m = cell.borrow_mut();
    m.port.queue.borrow_mut().clear();
    m.history.clear();
    m.pending_selection = None;
    m.deferred_selection.clear();
    m.model = saved;
    m.folder_open = saved_open;
    m.sync_boxes(true)?;
    result?;
    println!(
        "{}",
        serde_json::json!({"virtual_folder_native_entry_mapping_open_close_promote":true,"cycles":6,"physical_file_operations":false,"human_gestures":"not tested"})
    );
    Ok(())
}

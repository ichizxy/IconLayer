use super::*;
use crate::domain::appearance::{Appearance, Rgb};
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
struct Keyboard([u8; 256]);
impl Drop for Keyboard {
    fn drop(&mut self) {
        unsafe {
            SetKeyboardState(self.0.as_ptr());
        }
    }
}
fn pointer(window: HWND, message: u32, p: (i32, i32)) {
    unsafe {
        SendMessageW(
            window,
            message,
            if message == WM_LBUTTONDOWN { 1 } else { 0 },
            (p.0 as u16 as usize | ((p.1 as u16 as usize) << 16)) as isize,
        );
    }
}
fn region(cell: &RefCell<State>) -> AppResult<()> {
    let state = cell.borrow();
    let area = unsafe { CreateRectRgn(0, 0, 0, 0) };
    if area.is_null() {
        return Err("外观区域分配失败".into());
    }
    let valid = unsafe {
        let mut valid = GetWindowRgn(state.front, area) > 0;
        for y in (0..state.view.height(&state.app)).step_by(4) {
            for x in (0..state.app.layout.rect.width).step_by(4) {
                valid &= (PtInRegion(area, x, y) != 0) == state.view.interactive(&state.app, x, y);
            }
        }
        DeleteObject(area);
        valid
    };
    if valid {
        Ok(())
    } else {
        Err("外观后的原生区域与完整项目/边缘不一致".into())
    }
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    cell.borrow_mut().capture_layouts()?;
    let saved = cell.borrow().model.clone();
    let shown = cell.borrow().requested_shown;
    let result = (|| -> AppResult<()> {
        let id = cell
            .borrow()
            .model
            .project()
            .into_iter()
            .find(|g| !g.items.is_empty() && g.presentation.desktop.is_none())
            .ok_or("外观检查需要夹具项目")?
            .group
            .id;
        let source = cell.borrow().boxes[&id].clone();
        let mut draft = settings::snapshot(&cell.borrow());
        let mut custom = Appearance::light();
        custom.title.color = Rgb::new(180, 20, 40);
        custom.body.color = Rgb::new(20, 100, 60);
        custom.corner_radius = 24;
        draft
            .appearance
            .boxes
            .iter_mut()
            .find(|b| b.id == id)
            .unwrap()
            .value = Some(custom.clone());
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        if source.borrow().app.appearance != custom {
            return Err("单盒外观未投影到实际窗口".into());
        }
        region(&source)?;
        // Begin from an actually collapsed input/visual pair, then remove its
        // caption. The full saved height must be restored without a dead strip.
        let full_height = source.borrow().app.layout.rect.height;
        {
            let mut state = source.borrow_mut();
            state.app.layout.collapsed = true;
            state.redraw();
        }
        cell.borrow_mut().capture_layouts()?;
        draft = settings::snapshot(&cell.borrow());
        custom.title_visible = false;
        draft
            .appearance
            .boxes
            .iter_mut()
            .find(|b| b.id == id)
            .unwrap()
            .value = Some(custom.clone());
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        let (front, click) = {
            let state = source.borrow();
            let rect = state.view.item_rect(&state.app, 0);
            let mut actual = RECT::default();
            unsafe {
                GetWindowRect(state.front, &mut actual);
            }
            if state.app.layout.collapsed
                || state.view.has_title(&state.app)
                || state.view.has_status(&state.app)
                || actual.bottom - actual.top != full_height
                || state.view.viewport(&state.app).y != state.view.px(12)
            {
                return Err("无标题栏未释放标题/状态布局或保留折叠高度".into());
            }
            (
                state.front,
                (rect.x + rect.width / 2, rect.y + rect.height / 2),
            )
        };
        region(&source)?;
        let mut keyboard = Keyboard([0; 256]);
        unsafe {
            if GetKeyboardState(keyboard.0.as_mut_ptr()) == 0 {
                return Err("不能读取本线程键盘状态".into());
            }
            let mut keys = keyboard.0;
            keys[VK_MENU as usize] = 0x80;
            if SetKeyboardState(keys.as_ptr()) == 0 {
                return Err("不能设置本线程 Alt 状态".into());
            }
        }
        let before = source.borrow().app.layout.rect;
        pointer(front, WM_LBUTTONDOWN, click);
        if source.borrow().drag.is_none() || source.borrow().pending_item_drag.is_some() {
            return Err("无标题栏 Alt+项目没有进入移动或误发起文件拖动".into());
        }
        source.borrow_mut().drag.as_mut().unwrap().start.x -= 11;
        pointer(front, WM_MOUSEMOVE, click);
        pointer(front, WM_LBUTTONUP, click);
        drop(keyboard);
        commands::drain(cell);
        let mut actual = RECT::default();
        unsafe {
            GetWindowRect(front, &mut actual);
        }
        if source.borrow().app.layout.rect.x != before.x + 11 || actual.left != before.x + 11 {
            return Err("无标题栏捕获移动没有连续到达实际窗口".into());
        }
        cell.borrow_mut().set_boxes_visible(false);
        source.borrow_mut().destroy_surfaces();
        cell.borrow_mut().recover();
        if source.borrow().shown {
            return Err("无标题栏隐藏重建意外显示".into());
        }
        cell.borrow_mut().set_boxes_visible(true);
        region(&source)?;
        if source.borrow().app.appearance != custom {
            return Err("外观在窗口重建后丢失".into());
        }
        {
            use windows::Win32::{
                Foundation::POINTL,
                System::{Ole::*, SystemServices::MK_LBUTTON},
            };
            let (target, path, edge) = {
                let mut state = source.borrow_mut();
                state.app.layout.pass_blank = true;
                state.redraw();
                (
                    state
                        .drop_registration
                        .as_ref()
                        .ok_or("无标题栏未注册 OLE")?
                        .target
                        .clone(),
                    state
                        .app
                        .items
                        .first()
                        .and_then(|i| i.target.file_path())
                        .ok_or("需要夹具文件")?
                        .to_owned(),
                    POINTL {
                        x: state.app.layout.rect.x + state.view.px(2),
                        y: state.app.layout.rect.y + state.view.px(90),
                    },
                )
            };
            cell.borrow_mut().capture_layouts()?;
            let data = ole::file_data(std::slice::from_ref(&path))?;
            unsafe {
                let mut effect = DROPEFFECT_LINK | DROPEFFECT_COPY | DROPEFFECT_MOVE;
                target.DragEnter(&data, MK_LBUTTON, edge, &mut effect)?;
                if effect != DROPEFFECT_LINK {
                    return Err("无标题栏穿透时边缘没有保留拖入入口".into());
                }
                target.Drop(&data, MK_LBUTTON, edge, &mut effect)?;
                if effect != DROPEFFECT_LINK {
                    return Err("无标题栏边缘没有提交映射".into());
                }
            }
            if cell.borrow().model.config().manual.get(&path) != Some(&id) {
                return Err("无标题栏边缘未添加映射".into());
            }
            region(&source)?;
        }
        let mut invalid = settings::snapshot(&cell.borrow());
        invalid.enabled = false;
        invalid.hotkey = false;
        invalid.appearance.global.corner_radius = 49;
        let before = serde_json::to_vec(cell.borrow().model.config())?;
        if settings::apply(&mut cell.borrow_mut(), &invalid).is_ok()
            || serde_json::to_vec(cell.borrow().model.config())? != before
            || !cell.borrow().requested_enabled
        {
            return Err("非法外观在副作用前未拒绝".into());
        }
        cell.borrow_mut().history.clear();
        let mut unified = settings::snapshot(&cell.borrow());
        unified.appearance.global = Appearance::light();
        for item in &mut unified.appearance.boxes {
            item.value = None;
        }
        settings::apply(&mut cell.borrow_mut(), &unified)?;
        if source.borrow().app.appearance != Appearance::light()
            || !source.borrow().view.has_title(&source.borrow().app)
        {
            return Err("统一外观未恢复标题或未清除覆盖".into());
        }
        cell.borrow_mut().undo()?;
        if source.borrow().app.appearance != custom
            || source.borrow().view.has_title(&source.borrow().app)
        {
            return Err("统一外观未单步撤销".into());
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
        serde_json::json!({"appearance":"passed","single_box_and_shared":true,"titleless_full_window_and_regions":true,"titleless_edge_mapping_entry":true,"alt_drag_owned_window_only":true,"hidden_recovery":true,"prevalidation_before_side_effects":true,"unified_style_undo":true,"global_input_injected":false,"visual_theme_acceptance":"not tested"})
    );
    Ok(())
}

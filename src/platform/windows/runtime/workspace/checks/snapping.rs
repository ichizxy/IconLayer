use super::*;
use crate::domain::layout_snap::{GridStep, SnapOptions};

pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let monitors = desktop::monitors();
    let monitor = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .ok_or("没有显示器")?;
    let id = *cell.borrow().boxes.keys().next().ok_or("没有测试盒子")?;
    let result = (|| -> AppResult<()> {
        let options = SnapOptions {
            edges: false,
            grid: GridStep::Sixteen,
        };
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::Action(Action::Display(
                id,
                crate::application::workspace::DisplayEdit::Snapping(options),
            )),
        )?;
        if cell.borrow().boxes[&id].borrow().app.presentation.snapping != options {
            return Err("吸附设置未到达实际窗口".into());
        }
        cell.borrow_mut().history.clear();
        let surface = cell.borrow().boxes[&id].clone();
        let step = ((16 * monitor.dpi + 48) / 96) as i32;
        let (front, expanded_height, before_width) = {
            let mut state = surface.borrow_mut();
            let original = state.app.layout.rect;
            state.app.layout.monitor.clone_from(&monitor.name);
            state.app.layout.rect.x = monitor.work.x + step * 2 + 5;
            state.app.layout.rect.y = monitor.work.y + step * 2 + 5;
            state.drag = Some(Drag {
                start: POINT::default(),
                rect: original,
                edges: (false, false, false, false),
            });
            (state.front, original.height, original.width)
        };
        unsafe {
            SendMessageW(front, WM_LBUTTONUP, 0, 0);
        }
        commands::drain(cell);
        {
            let state = surface.borrow();
            let mut actual = RECT::default();
            if unsafe { GetWindowRect(front, &mut actual) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            if state.app.layout.rect.x != monitor.work.x + step * 2
                || state.app.layout.rect.y != monitor.work.y + step * 2
                || actual.left != state.app.layout.rect.x
                || actual.top != state.app.layout.rect.y
                || state.app.layout.rect.width != before_width
                || state.app.layout.rect.height != expanded_height
            {
                return Err("松开鼠标后的原生盒子未与网格/尺寸一致".into());
            }
        }
        if cell.borrow().history.len() != 1 {
            return Err("吸附拖动未合并成一次撤销".into());
        }
        cell.borrow_mut().undo()?;
        if cell.borrow().model.config().presentation[&id].snapping != options {
            return Err("撤销布局错误地清除了吸附偏好".into());
        }
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::Action(Action::Display(
                id,
                crate::application::workspace::DisplayEdit::Snapping(SnapOptions {
                    edges: true,
                    grid: GridStep::Off,
                }),
            )),
        )?;
        {
            let mut state = surface.borrow_mut();
            state.app.layout.collapsed = true;
            state.app.layout.monitor.clone_from(&monitor.name);
            let title = state.view.height(&state.app);
            state.app.layout.rect.x = monitor.work.x + 2 * step + 5;
            state.app.layout.rect.y = monitor.work.y + monitor.work.height - title - 6;
            state.drag = Some(Drag {
                start: POINT::default(),
                rect: state.app.layout.rect,
                edges: (false, false, false, false),
            });
        }
        unsafe {
            SendMessageW(front, WM_LBUTTONUP, 0, 0);
        }
        commands::drain(cell);
        {
            let mut state = surface.borrow_mut();
            let title = state.view.height(&state.app);
            let mut actual = RECT::default();
            if unsafe { GetWindowRect(front, &mut actual) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            if state.app.layout.rect.y + title != monitor.work.y + monitor.work.height
                || state.app.layout.rect.height != expanded_height
                || actual.bottom != monitor.work.y + monitor.work.height
                || actual.bottom - actual.top != title
            {
                return Err("折叠盒子未按可见标题吸附或破坏了展开高度".into());
            }
            state.app.layout.rect.x += 5;
            let unchanged = state.app.layout.rect;
            let drag = Drag {
                start: POINT::default(),
                rect: unchanged,
                edges: (false, false, false, false),
            };
            super::super::super::layout_drag::finish(&mut state, &drag, true);
            if state.app.layout.rect != unchanged {
                return Err("Alt 临时关闭吸附失败".into());
            }
            state.app.presentation.locked = true;
            super::super::super::layout_drag::finish(&mut state, &drag, false);
            if state.app.layout.rect != unchanged {
                return Err("固定盒子仍被吸附移动".into());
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
    manager.save();
    result?;
    println!(
        "{}",
        serde_json::json!({"layout_snapping":"passed","native_mouse_up_grid":true,"single_undo_step":true,"collapsed_visible_bounds":true,"bypass_and_lock":true,"global_input_injected":false,"physical_mixed_dpi":"not tested"})
    );
    Ok(())
}

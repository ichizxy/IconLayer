//! Actual sibling HWND order, input pairing and recovery. Only our fixture
//! model and owned windows change; no external input, file or shell mutation.
use super::*;
use crate::domain::layers::LayerChange;
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;

fn verify(manager: &Manager) -> AppResult<()> {
    let host = desktop::find_host().ok_or("没有桌面宿主")?.parent;
    let mut sibling = unsafe { GetWindow(host, GW_CHILD) };
    for id in manager.model.config().surface_stack().into_iter().rev() {
        let state = manager.boxes.get(&id).ok_or("层序缺少对应窗口")?.borrow();
        for window in [state.front, state.back] {
            if sibling != window
                || !state.owns_surface(window)
                || unsafe { GetParent(window) } != host
                || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0
            {
                return Err(format!("盒子 {id} 的真实窗口/输入层序错误").into());
            }
            sibling = unsafe { GetWindow(sibling, GW_HWNDNEXT) };
        }
    }
    Ok(())
}
fn change(cell: &RefCell<Manager>, id: GroupId, direction: LayerChange) -> AppResult<()> {
    commands::apply(
        &mut cell.borrow_mut(),
        commands::Edit::Action(Action::Layer(id, direction)),
    )?;
    verify(&cell.borrow())
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    cell.borrow_mut().capture_layouts()?;
    let saved = cell.borrow().model.clone();
    let shown = cell.borrow().requested_shown;
    let result = (|| -> AppResult<()> {
        let ids = cell.borrow().model.config().box_stack();
        let (&a, &b) = (
            ids.first().ok_or("没有测试盒子")?,
            ids.get(1).ok_or("需要两个测试盒子")?,
        );
        let monitors = desktop::monitors();
        let monitor = monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| monitors.first())
            .ok_or("没有显示器")?;
        for id in [a, b] {
            let mut layout = BoxLayout::default();
            layout.monitor.clone_from(&monitor.name);
            layout.rect.x = monitor.work.x + 48;
            layout.rect.y = monitor.work.y + 48;
            cell.borrow_mut()
                .model
                .update_layout(id, layout, &monitors)?;
        }
        cell.borrow_mut().restore_layouts();
        cell.borrow_mut().sync_boxes(true)?;
        cell.borrow_mut().set_boxes_visible(true);
        change(cell, b, LayerChange::Front)?;
        change(cell, a, LayerChange::Front)?;
        // Scoped native hit test inspects the actual desktop children even if a
        // normal application currently covers this screen point.
        let (host, top, point) = {
            let manager = cell.borrow();
            let state = manager.boxes[&a].borrow();
            (
                state.host,
                state.front,
                POINT {
                    x: state.app.layout.rect.x + state.view.px(55),
                    y: state.app.layout.rect.y + state.view.px(20),
                },
            )
        };
        let mut local = point;
        unsafe {
            ScreenToClient(host, &mut local);
        }
        if unsafe { ChildWindowFromPointEx(host, local, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT) }
            != top
        {
            return Err("重叠标题未命中最前盒子的完整输入面".into());
        }
        let before = cell.borrow().model.config().box_stack();
        let rear = cell.borrow().boxes[&b].clone();
        let (front, click) = {
            let state = rear.borrow();
            (
                state.front,
                (state.view.px(55) as usize | (state.view.px(20) as usize) << 16) as isize,
            )
        };
        unsafe {
            SendMessageW(front, WM_LBUTTONDOWN, 1, click);
            SendMessageW(front, WM_LBUTTONUP, 0, click);
        }
        commands::drain(cell);
        if cell.borrow().model.config().box_stack() != before {
            return Err("单击覆盖了保存的层序".into());
        }
        verify(&cell.borrow())?;
        // Reject an inconsistent owner before touching even the first HWND.
        let surface = cell.borrow().boxes[&a].clone();
        let host_before = surface.borrow().host;
        surface.borrow_mut().host = null_mut();
        let rejected = cell.borrow().restack().is_err();
        surface.borrow_mut().host = host_before;
        if !rejected {
            return Err("层序接口没有拒绝无效宿主".into());
        }
        verify(&cell.borrow())?;
        for _ in 0..100 {
            if cell.borrow().restack()? {
                return Err("空闲重复层序检查仍修改窗口".into());
            }
        }
        cell.borrow_mut().set_boxes_visible(false);
        verify(&cell.borrow())?;
        rear.borrow_mut().destroy_surfaces();
        cell.borrow_mut().recover();
        if cell.borrow().boxes[&b].borrow().shown {
            return Err("隐藏期间重建意外显示盒子".into());
        }
        verify(&cell.borrow())?;
        cell.borrow_mut().set_boxes_visible(true);
        verify(&cell.borrow())?;
        let port = cell.borrow().port.clone();
        let targets = super::super::super::desktop_drop::DesktopTargets::new(&port)?;
        verify(&cell.borrow())?;
        let handles: Vec<_> = targets.windows.iter().map(|s| s.borrow().front).collect();
        drop(targets);
        if handles.iter().any(|w| unsafe { IsWindow(*w) } != 0) {
            return Err("临时拖出接收面未释放".into());
        }
        verify(&cell.borrow())?;
        cell.borrow_mut().history.clear();
        let order = cell.borrow().model.config().box_stack();
        let mut draft = settings::snapshot(&cell.borrow());
        draft.layers.reverse();
        settings::apply(&mut cell.borrow_mut(), &draft)?;
        let mut expected = order.clone();
        expected.reverse();
        if cell.borrow().model.config().box_stack() != expected {
            return Err("设置页没有应用真实层序".into());
        }
        verify(&cell.borrow())?;
        cell.borrow_mut().undo()?;
        if cell.borrow().model.config().box_stack() != order {
            return Err("层序设置未单步撤销".into());
        }
        verify(&cell.borrow())?;
        commands::apply(
            &mut cell.borrow_mut(),
            commands::Edit::Action(Action::ResetLayers),
        )?;
        if !cell.borrow().model.config().layer_order.is_empty() {
            return Err("默认层序未清理显式覆盖".into());
        }
        verify(&cell.borrow())?;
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
        serde_json::json!({"box_layers":"passed","native_sibling_and_input_order":true,"click_preserves_order":true,"hidden_recovery":true,"temporary_drop_surfaces":true,"settings_and_undo":true,"idle_reorders":0,"global_input_injected":false,"human_overlap_visuals":"not tested"})
    );
    Ok(())
}

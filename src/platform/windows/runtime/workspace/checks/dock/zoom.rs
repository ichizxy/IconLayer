//! Native region/animation/OLE checks on owned fixture windows only.
use super::*;
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    Input::KeyboardAndMouse::{TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
};
fn region_matches(state: &State) -> AppResult<()> {
    let region = unsafe { CreateRectRgn(0, 0, 0, 0) };
    if region.is_null() {
        return Err("Dock 区域分配失败".into());
    }
    let result = (|| -> AppResult<()> {
        if unsafe { GetWindowRgn(state.front, region) } == 0 {
            return Err("Dock 输入区域不可读".into());
        }
        let rects = state.view.dock_interactive_rects(&state.app);
        for y in 0..state.view.height(&state.app) {
            let expected = state.view.dock_spans(&state.app, y, &rects);
            for x in 0..state.app.layout.rect.width {
                let actual = unsafe { PtInRegion(region, x, y) } != 0;
                if actual != expected.iter().any(|(a, b)| x >= *a && x < *b) {
                    return Err("放大 Dock 输入区域与显示命中不一致".into());
                }
            }
        }
        Ok(())
    })();
    unsafe {
        DeleteObject(region);
    }
    result
}
pub(super) fn run(cell: &RefCell<Manager>, id: GroupId, source: &RefCell<State>) -> AppResult<()> {
    configure(
        cell,
        id,
        DockOptions {
            zoom: true,
            zoom_percent: 250,
            influence_radius: 180,
            transition_ms: 140,
            name_size: 26,
            show_names: true,
            single_click: false,
            max_length: 960,
            ..Default::default()
        },
    )?;
    let (window, rest, icon, xy) = {
        let mut state = source.borrow_mut();
        state.app.layout.pass_blank = true;
        state.redraw();
        region_matches(&state)?;
        let icon = state.view.icon_rect(&state.app, 0);
        let rect = state.view.item_rect(&state.app, 0);
        (
            state.front,
            state.view.dock_visible_rect(&state.app),
            icon,
            (rect.x + rect.width / 2, rect.y + rect.height / 2),
        )
    };
    unsafe {
        SendMessageW(window, WM_MOUSEMOVE, 0, point(xy.0, xy.1));
    }
    {
        let mut state = source.borrow_mut();
        if !state.dock_motion.active() || state.scroll_clock.is_none() {
            return Err("Dock 悬停没有使用动画时钟".into());
        }
        state.advance_scroll(std::time::Duration::from_millis(140));
        let peak = state.view.icon_rect(&state.app, 0);
        if peak.width <= icon.width
            || state.view.dock_visible_rect(&state.app).height <= rest.height
            || state.dock_motion.active()
            || state.scroll_clock.is_some()
        {
            return Err("Dock 放大未完成或静止后仍保留时钟".into());
        }
        if state.icon_size != state.view.px(120).clamp(16, 256) as u32 {
            return Err("Dock 图标没有按峰值一次请求栅格".into());
        }
        region_matches(&state)?;
        let target = state
            .drop_registration
            .as_ref()
            .ok_or("放大 Dock 缺少 OLE")?
            .target
            .clone();
        let position = POINTL {
            x: state.app.layout.rect.x + peak.x + peak.width / 2,
            y: state.app.layout.rect.y + peak.y + peak.height / 2,
        };
        let path = state.app.items[0]
            .target
            .file_path()
            .ok_or("Dock 需要文件夹具")?
            .to_owned();
        let data = ole::file_data(&[path])?;
        drop(state);
        unsafe {
            let mut effect = DROPEFFECT_LINK | DROPEFFECT_MOVE;
            target.DragEnter(&data, MK_LBUTTON, position, &mut effect)?;
            target.DragLeave()?;
            if effect != DROPEFFECT_LINK {
                return Err("放大项目区域没有接收分类映射投放".into());
            }
        }
    }
    unsafe {
        SendMessageW(window, WM_MOUSELEAVE, 0, 0);
    }
    {
        let mut state = source.borrow_mut();
        state.advance_scroll(std::time::Duration::from_millis(140));
        if state.app.dock_hover.strength != 0.0 || state.scroll_clock.is_some() {
            return Err("Dock 离开后未恢复静止".into());
        }
        region_matches(&state)?;
        state.update_dock_hover(Some(xy));
        state.advance_scroll(std::time::Duration::from_millis(30));
        state.set_shown(false);
        if state.scroll_clock.is_some()
            || state.dock_motion.active()
            || state.app.dock_hover.strength != 0.0
        {
            return Err("隐藏 Dock 没有停止放大并释放时钟".into());
        }
        state.update_dock_hover(Some(xy));
        if state.scroll_clock.is_some() {
            return Err("隐藏 Dock 仍启动悬停动画".into());
        }
        state.set_shown(true);
    }
    unsafe {
        let mut request = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_CANCEL | TME_LEAVE,
            hwndTrack: window,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut request);
    }
    println!(
        "{}",
        serde_json::json!({"dock_zoom_native_regions_animation_ole":true,"peak_raster_one_request_size":true,"hover_leave_hide_release_clock":true,"native_item_input_full_region":true,"shell_open_or_file_move":false,"actual_mouse_visuals":"not manually tested"})
    );
    Ok(())
}

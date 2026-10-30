use super::*;
use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
use windows_sys::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
};

/// Deterministic native checks, not a visual/wallpaper compatibility verdict.
/// No mouse injection, no user files, no changes to desktop icon visibility.
pub(super) fn run(cell: &RefCell<State>) -> AppResult<()> {
    super::icon_check::run()?;
    check_scroll(cell)?;
    let mut state = cell.borrow_mut();
    if state.tooltip.is_none() {
        return Err("原生检查失败：完整名称提示控件未创建".into());
    }
    let original = state.app.layout.clone();
    let mut positions = Vec::new();
    // SAFETY: GetWindowRect/GetParent/GetGuiResources read owned live handles.
    unsafe {
        if GetParent(state.front) != state.host || GetParent(state.back) != state.host {
            return Err("原生检查失败：窗口没有挂载到桌面宿主".into());
        }
        for monitor in desktop::monitors() {
            state.app.layout.rect.x = monitor.work.x + 60;
            state.app.layout.rect.y = monitor.work.y + 80;
            state.update_display(false);
            for collapsed in [false, true] {
                state.app.layout.collapsed = collapsed;
                state.redraw();
                // Translation must update both surfaces without recomposing
                // the frame, including the collapsed case on every monitor.
                state.app.layout.rect.x += 23;
                state.app.layout.rect.y += 17;
                super::layout_drag::translate(&state)?;
                let expected = state.app.layout.rect;
                let height = state.view.height(&state.app);
                for window in [state.back, state.front] {
                    let mut actual: RECT = zeroed();
                    if GetWindowRect(window, &mut actual) == 0 {
                        return Err(std::io::Error::last_os_error().into());
                    }
                    if actual.left != expected.x
                        || actual.top != expected.y
                        || actual.right - actual.left != expected.width
                        || actual.bottom - actual.top != height
                    {
                        return Err(format!(
                            "窗口几何不一致: expected=({}, {}, {}, {}), actual=({}, {}, {}, {})",
                            expected.x,
                            expected.y,
                            expected.width,
                            height,
                            actual.left,
                            actual.top,
                            actual.right - actual.left,
                            actual.bottom - actual.top
                        )
                        .into());
                    }
                }
            }
            positions.push(monitor.name);
        }
        state.app.layout = original;
        state.update_display(false);
        let before_gdi = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        let before_user = GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS);
        let redraw_started = std::time::Instant::now();
        for iteration in 0..30 {
            state.app.layout.pass_blank = iteration % 2 == 0;
            state.app.layout.opacity = if iteration % 3 == 0 { 0 } else { 130 };
            state.app.set_scroll_position((iteration % 20) as f64 + 0.5);
            state.redraw();
        }
        let redraw_micros = redraw_started.elapsed().as_micros() / 30;
        let after_gdi = GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS);
        let after_user = GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS);
        if before_gdi != after_gdi || before_user != after_user {
            return Err(format!(
                "资源计数发生变化 GDI {before_gdi}->{after_gdi}, USER {before_user}->{after_user}"
            )
            .into());
        }
        state.app.layout.pass_blank = false;
        state.app.layout.opacity = 130;
        state.app.set_scroll_position(0.0);
        state.redraw();
        if state.region_input {
            for pass in [false, true] {
                state.app.layout.pass_blank = pass;
                state.redraw();
                let region = CreateRectRgn(0, 0, 0, 0);
                if region.is_null() {
                    return Err(std::io::Error::last_os_error().into());
                }
                if GetWindowRgn(state.front, region) == 0 {
                    DeleteObject(region);
                    return Err("读取输入区域失败".into());
                }
                let mut correct = true;
                for y in (0..state.view.height(&state.app)).step_by(3) {
                    for x in (0..state.app.layout.rect.width).step_by(3) {
                        correct &= (PtInRegion(region, x, y) != 0)
                            == state.view.interactive(&state.app, x, y);
                    }
                }
                DeleteObject(region);
                if !correct {
                    return Err("原生输入区域与项目/穿透几何不一致".into());
                }
            }
            state.app.layout.pass_blank = false;
            state.redraw();
        }
        drop(state);
        // Simulate loss of our surfaces, without touching Explorer or wallpaper.
        let (front, back) = {
            let state = cell.borrow();
            (state.front, state.back)
        };
        DestroyWindow(front);
        DestroyWindow(back);
        // Model a recycled handle by pointing the destroyed surfaces at another
        // owned box. Recovery must create replacements without destroying it.
        let mut other = State::new(
            BoxSession::preview("句柄隔离检查".into()),
            cell.borrow().host,
            Config::default(),
            false,
        );
        other.controller = cell.borrow().controller;
        other.region_input = cell.borrow().region_input;
        let other = Rc::new(RefCell::new(other));
        other.borrow_mut().identity = Rc::as_ptr(&other);
        host::recover(&other);
        let (other_front, other_back) = {
            let state = other.borrow();
            (state.front, state.back)
        };
        if other_front.is_null() || other_back.is_null() {
            other.borrow_mut().destroy_surfaces();
            return Err("无法创建隔离检查窗口".into());
        }
        cell.borrow_mut().front = other_front;
        cell.borrow_mut().back = other_back;
        host::recover(cell);
        let isolated = IsWindow(other_front) != 0
            && IsWindow(other_back) != 0
            && other.borrow().owns_surface(other_front)
            && other.borrow().owns_surface(other_back);
        other.borrow_mut().destroy_surfaces();
        if !isolated {
            return Err("恢复时误操作了另一个盒子的窗口".into());
        }
        let state = cell.borrow();
        if IsWindow(state.front) == 0 || IsWindow(state.back) == 0 || state.tooltip.is_none() {
            return Err("重建盒子窗口失败".into());
        }
        if let Some(error) = &state.error {
            return Err(error.clone().into());
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "native_checks": "passed", "desktop_parent": true, "position_and_collapse": positions,
                "region_input":state.region_input, "region_geometry":if state.region_input {"passed"} else {"not applicable"},
            "redraws": 30, "tooltip_recreated": true, "gdi_before": before_gdi, "gdi_after": after_gdi,
                "average_redraw_microseconds": redraw_micros,
                "user_before": before_user, "user_after": after_user, "own_surface_recreation": true,
                "recycled_handle_isolation": true,
                "cached_surface_translation": true,
                "smooth_scroll_and_fractional_input": true,
                "wallpaper_animation": "requires human verification", "mouse_passthrough": "requires human verification",
                "explorer_restart": "not performed"
            }))?
        );
    }
    Ok(())
}

fn check_scroll(cell: &RefCell<State>) -> AppResult<()> {
    let (window, old_scroll, collapsed) = {
        let mut state = cell.borrow_mut();
        let saved = (
            state.front,
            state.app.scroll_position(),
            state.app.layout.collapsed,
        );
        state.app.layout.collapsed = false;
        state.app.set_scroll_position(0.0);
        state.stop_scroll();
        saved
    };
    // Calls our own window procedure; no global mouse input or user files.
    let result = (|| -> AppResult<()> {
        for (delta, expected) in [
            (-120i16, 1.0),
            (-30, 1.25),
            (-30, 1.5),
            (-30, 1.75),
            (-30, 2.0),
            (120, 1.0),
        ] {
            unsafe {
                SendMessageW(window, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, 0);
            }
            let before = cell.borrow().app.scroll_position();
            cell.borrow_mut()
                .advance_scroll(std::time::Duration::from_millis(45));
            let middle = cell.borrow().app.scroll_position();
            if middle == before || middle == expected {
                return Err("滚轮没有产生连续中间位置".into());
            }
            cell.borrow_mut()
                .advance_scroll(std::time::Duration::from_secs(1));
            if (cell.borrow().app.scroll_position() - expected).abs() > 0.0001
                || cell.borrow().scroll_tick.is_some()
            {
                return Err("滚轮终点或动画计时器释放检查失败".into());
            }
        }
        cell.borrow_mut().app.layout.collapsed = true;
        unsafe {
            SendMessageW(window, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
        }
        if cell.borrow().app.scroll_position() != 1.0 || cell.borrow().scroll_motion.active() {
            return Err("折叠盒子意外改变滚动位置".into());
        }
        Ok(())
    })();
    let mut state = cell.borrow_mut();
    state.app.layout.collapsed = collapsed;
    state.app.set_scroll_position(old_scroll);
    state.stop_scroll();
    state.redraw();
    result
}

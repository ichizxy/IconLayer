use super::*;

/// Recreate only our child surfaces after a shell-host change. Never spawn WorkerW,
/// restart Explorer, hide wallpaper windows, or fall back to a topmost app window.
pub(super) fn recover(cell: &RefCell<State>) {
    if cell.borrow().standalone {
        return;
    }
    let Some(desktop) = desktop::find_host() else {
        let mut state = cell.borrow_mut();
        state.recovery_attempt += 1;
        if state.recovery_attempt <= 8 {
            // SAFETY: live private controller; timer exists only during recovery.
            unsafe {
                SetTimer(state.controller, 2, 500 * state.recovery_attempt, None);
            }
        }
        return;
    };
    let mut state = cell.borrow_mut();
    state.stop_scroll();
    // SAFETY: all native calls operate on owned child windows on their UI thread.
    unsafe {
        if state.host != desktop.parent
            || !state.owns_surface(state.front)
            || !state.owns_surface(state.back)
        {
            state.drop_registration = None;
            state.tooltip = None;
            if state.owns_surface(state.front) {
                DestroyWindow(state.front);
            }
            if state.owns_surface(state.back) {
                DestroyWindow(state.back);
            }
            state.front = null_mut();
            state.back = null_mut();
            let class = wide(instance::CLASS);
            let instance = GetModuleHandleW(null());
            let previous =
                SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(desktop.parent));
            let pointer = cell as *const RefCell<State>;
            state.back = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                wide("Desktop Organizer visual").as_ptr(),
                WS_CHILD,
                0,
                0,
                1,
                1,
                desktop.parent,
                null_mut(),
                instance,
                pointer.cast(),
            );
            state.front = CreateWindowExW(
                state.front_style(),
                class.as_ptr(),
                wide("桌面整理 · 原型").as_ptr(),
                WS_CHILD,
                0,
                0,
                1,
                1,
                desktop.parent,
                null_mut(),
                instance,
                pointer.cast(),
            );
            if !previous.is_null() {
                SetThreadDpiAwarenessContext(previous);
            }
            if state.front.is_null() || state.back.is_null() {
                state.error = Some(format!(
                    "桌面宿主恢复失败: {}",
                    std::io::Error::last_os_error()
                ));
                PostMessageW(state.controller, WM_CLOSE, 0, 0);
                return;
            }
            state.host = desktop.parent;
            state.tooltip = Tooltip::new(state.front).ok();
            if state.workspace.is_some() {
                match drag_drop::register(&state) {
                    Ok(registration) => state.drop_registration = Some(registration),
                    Err(error) => state.error = Some(format!("文件拖入注册失败：{error}")),
                }
            }
        }
        state.update_display(true);
        state.redraw();
        for window in [state.back, state.front] {
            SetWindowPos(
                window,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE
                    | SWP_NOSIZE
                    | SWP_NOACTIVATE
                    | if state.shown {
                        SWP_SHOWWINDOW
                    } else {
                        SWP_HIDEWINDOW
                    },
            );
        }
    }
}

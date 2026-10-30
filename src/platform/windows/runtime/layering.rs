//! Only our token-checked child surfaces are reordered, on their owning UI thread.
//! No top-level/Explorer/wallpaper HWND is moved, activated, hidden or made topmost.
use super::*;
fn valid(cell: &RefCell<State>, window: HWND, parent: HWND) -> bool {
    let Ok(state) = cell.try_borrow() else {
        return false;
    };
    let mut process = 0;
    unsafe {
        state.host == parent
            && state.owns_surface(window)
            && GetParent(window) == parent
            && GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_CHILD != 0
            && GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0
            && {
                GetWindowThreadProcessId(window, &mut process);
                process == std::process::id()
            }
    }
}
pub(super) fn arrange(boxes: Vec<Rc<RefCell<State>>>) -> AppResult<bool> {
    if boxes.is_empty() {
        return Ok(false);
    }
    let parent = desktop::find_host()
        .ok_or("桌面宿主暂不可用，层序将在恢复后重试")?
        .parent;
    let mut surfaces = Vec::with_capacity(boxes.len() * 2);
    for cell in &boxes {
        let state = cell
            .try_borrow()
            .map_err(|_| "盒子正在处理输入，暂不能调整层序")?;
        for window in [state.back, state.front] {
            surfaces.push((cell.clone(), window));
        }
    }
    // Validate the whole request before making any native change. No RefCell
    // borrow survives SetWindowPos, which can synchronously reenter our callbacks.
    if surfaces
        .iter()
        .any(|(cell, window)| !valid(cell, *window, parent))
    {
        return Err("盒子窗口正在恢复，层序暂未应用".into());
    }
    let mut sibling = unsafe { GetWindow(parent, GW_CHILD) };
    let mut matches = true;
    // Bounded prefix comparison, never an unbounded traversal of foreign HWNDs.
    for (_, window) in surfaces.iter().rev() {
        if sibling != *window {
            matches = false;
            break;
        }
        sibling = unsafe { GetWindow(sibling, GW_HWNDNEXT) };
    }
    if matches {
        return Ok(false);
    }
    for (cell, window) in surfaces {
        if !valid(&cell, window, parent) {
            return Err("层序应用时盒子窗口已变化，等待恢复".into());
        }
        if unsafe {
            SetWindowPos(
                window,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    Ok(true)
}

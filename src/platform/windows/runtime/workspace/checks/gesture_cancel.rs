use super::*;
use crate::platform::windows::runtime::folders::Press;

// Exercise real HWND dispatch without moving the user's pointer or injecting
// global input. Seed the in-flight state just after a simulated move/resize.
pub(super) fn run(first: &RefCell<State>, second: &RefCell<State>) -> AppResult<()> {
    let window = first.borrow().front;
    let other = second.borrow().front;
    let original = first.borrow().app.layout.rect;
    for message in [WM_KEYDOWN, WM_CANCELMODE, WM_CAPTURECHANGED, WM_KILLFOCUS] {
        unsafe { SetFocus(window) };
        {
            let mut state = first.borrow_mut();
            state.drag = Some(Drag {
                start: POINT::default(),
                rect: original,
                edges: (false, true, true, false),
            });
            state.app.layout.rect.x += 20;
            state.app.layout.rect.width += 30;
            state.pending_item_drag = Some(drag_drop::PendingDrag {
                start: (0, 0),
                targets: vec![state.app.items[0].target.clone()],
                click_only: None,
                activate: true,
            });
            state.pending_folder = Some(Press {
                id: 0,
                start: (0, 0),
                dragged: false,
            });
            state.app.selection_box = Some(Rect {
                x: 1,
                y: 1,
                width: 20,
                height: 20,
            });
            state.redraw();
        }
        unsafe {
            SetCapture(window);
            if message == WM_KILLFOCUS {
                SetFocus(other);
            } else if message == WM_CAPTURECHANGED {
                SetCapture(other);
            } else {
                SendMessageW(window, message, VK_ESCAPE as usize, 0);
            }
        }
        {
            let state = first.borrow();
            if state.has_gesture()
                || state.app.selection_box.is_some()
                || state.app.layout.rect != original
            {
                return Err(format!("取消消息 {message} 遗留手势或未恢复布局").into());
            }
            for surface in [state.front, state.back] {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(surface, &mut rect) } == 0
                    || rect.left != original.x
                    || rect.top != original.y
                    || rect.right - rect.left != original.width
                {
                    return Err(format!("取消消息 {message} 未恢复前后表面几何").into());
                }
            }
        }
        unsafe { ReleaseCapture() };
    }
    // Successful release must remove Drag before releasing capture; otherwise
    // WM_CAPTURECHANGED would roll back a valid committed movement.
    {
        let mut state = first.borrow_mut();
        state.drag = Some(Drag {
            start: POINT::default(),
            rect: original,
            edges: (false, false, false, false),
        });
        state.app.layout.rect.x += 20;
        state.redraw();
    }
    unsafe {
        SetCapture(window);
        SendMessageW(window, WM_LBUTTONUP, 0, 0);
    }
    if first.borrow().has_gesture() || first.borrow().app.layout.rect == original {
        return Err("正常松手被取消路径回滚".into());
    }
    {
        let mut state = first.borrow_mut();
        state.app.layout.rect = original;
        state.redraw();
    }
    println!(
        "{}",
        serde_json::json!({"gesture_cancel_window_messages":"passed", "escape_cancel_capture_focus":true, "surfaces_restored":true, "release_commits":true, "global_input_injected":false})
    );
    Ok(())
}

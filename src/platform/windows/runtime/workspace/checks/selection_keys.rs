use super::*;

struct ThreadKeys([u8; 256]);
impl Drop for ThreadKeys {
    fn drop(&mut self) {
        // Restores only this UI thread's keyboard-state table, not physical keys.
        unsafe {
            SetKeyboardState(self.0.as_ptr());
        }
    }
}
pub(super) fn run(first: &RefCell<State>, second: &RefCell<State>) -> AppResult<()> {
    unsafe {
        let mut original = [0; 256];
        if GetKeyboardState(original.as_mut_ptr()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let _saved = ThreadKeys(original);
        let mut keys = [0u8; 256];
        if SetKeyboardState(keys.as_ptr()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let window = first.borrow().front;
        SetFocus(window);
        SendMessageW(window, WM_KEYDOWN, VK_END as usize, 0);
        if first.borrow().app.selected != [2] || !second.borrow().app.selected.is_empty() {
            return Err("End 未选择末项或清除其他盒选择".into());
        }
        SendMessageW(window, WM_KEYDOWN, VK_HOME as usize, 0);
        SendMessageW(window, WM_KEYDOWN, VK_DOWN as usize, 0);
        if first.borrow().app.selected != [1] {
            return Err("Home/Down 未按列表导航".into());
        }
        keys[VK_CONTROL as usize] = 0x80;
        if SetKeyboardState(keys.as_ptr()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        SendMessageW(window, WM_KEYDOWN, VK_DOWN as usize, 0);
        {
            let state = first.borrow();
            if state.app.selected != [1]
                || state.app.focused.as_ref() != Some(&state.app.items[2].target)
            {
                return Err("Ctrl 方向键未保持选择并移动焦点".into());
            }
        }
        SendMessageW(window, WM_KEYDOWN, VK_SPACE as usize, 0);
        if first.borrow().app.selected != [1, 2] {
            return Err("Ctrl+Space 未切换焦点选择".into());
        }
        keys[VK_SHIFT as usize] = 0x80;
        if SetKeyboardState(keys.as_ptr()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        SendMessageW(window, WM_KEYDOWN, VK_HOME as usize, 0);
        if first
            .borrow()
            .app
            .selected
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            != BTreeSet::from([0, 1, 2])
        {
            return Err("Ctrl+Shift 未扩展选择范围".into());
        }
        let second_window = second.borrow().front;
        SetFocus(second_window);
        if first.borrow().app.keyboard_active || !second.borrow().app.keyboard_active {
            return Err("焦点切换未更新可见焦点状态".into());
        }
        keys.fill(0);
        if SetKeyboardState(keys.as_ptr()) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        super::gesture_cancel::run(first, second)?;
        super::activation_keys::run(first, second)?;
    }
    println!(
        "{}",
        serde_json::json!({"keyboard_window_messages":"passed","home_end_arrows":true,"ctrl_focus_space":true,"ctrl_shift_range":true,"focus_loss":true,"global_input_injected":false,"physical_keys":"not tested"})
    );
    Ok(())
}

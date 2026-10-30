use super::*;

pub(in crate::platform::windows::dialog) fn verify_show() -> AppResult<()> {
    let state = ();
    let window = Window::new(
        &state,
        "DesktopOrganizer.DialogShowCheck.v1",
        "对话框显示检查",
        120,
        60,
        Some(DefWindowProcW),
    )?;
    // First ShowWindow in this process, including a launcher supplying SW_HIDE.
    // Never activate or move focus; destroy immediately after the visibility check.
    window.show()
}

impl Window<'_> {
    /// Exercise the actual form, hidden, without altering monitor settings/focus.
    pub(in crate::platform::windows::dialog) fn verify_layout(&self) -> AppResult<()> {
        let original_dpi = self.layout.geometry.borrow().dpi;
        let controls = self.layout.controls.borrow().clone();
        let values: Vec<_> = controls.iter().map(|c| snapshot(c.handle)).collect();
        for dpi in [96u32, 120, 144, 192, 288, 96, 144, 96, original_dpi] {
            let mut bounds: RECT = unsafe { zeroed() };
            unsafe {
                GetWindowRect(self.handle, &mut bounds);
            }
            // Only this owned window receives a simulated notification. The OS
            // display DPI does not change and this is not a mixed-DPI verdict.
            unsafe {
                SendMessageW(
                    self.handle,
                    WM_DPICHANGED,
                    ((dpi as usize) << 16) | dpi as usize,
                    &bounds as *const RECT as isize,
                );
            }
            if let Some(error) = self.layout.error.borrow_mut().take() {
                return Err(error.into());
            }
            if self.layout.geometry.borrow().dpi != dpi {
                return Err("对话框没有应用新 DPI".into());
            }
            let mut font: LOGFONTW = unsafe { zeroed() };
            if unsafe {
                GetObjectW(
                    self.layout.font.get(),
                    size_of::<LOGFONTW>() as i32,
                    (&mut font as *mut LOGFONTW).cast(),
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            if font.lfHeight != -(((14 * dpi + 48) / 96) as i32) {
                return Err("字体未随 DPI 更新".into());
            }
            for (control, value) in controls.iter().zip(&values) {
                let expected = self.layout.geometry.borrow().control(control.logical);
                let actual = client_bounds(self.handle, control.handle)?;
                // Combo boxes choose their closed height from native font metrics;
                // the supplied height describes the dropdown, so compare x/y/w.
                if actual.x != expected.x
                    || actual.y != expected.y
                    || actual.width != expected.width
                {
                    return Err(format!("控件 DPI 几何不一致: {actual:?} / {expected:?}").into());
                }
                if snapshot(control.handle) != *value {
                    return Err("DPI 切换改变了用户输入或选择".into());
                }
                if unsafe { SendMessageW(control.handle, WM_GETFONT, 0, 0) }
                    != self.layout.font.get() as isize
                {
                    return Err("控件仍使用旧字体".into());
                }
            }
        }
        // Shrink only our hidden window to exercise horizontal/vertical overflow.
        unsafe {
            SetWindowPos(
                self.handle,
                null_mut(),
                0,
                0,
                380,
                240,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        let last = controls.last().ok_or("表单没有控件")?.handle;
        self.layout.reveal_control(self.handle, last);
        let bounds = client_bounds(self.handle, last)?;
        let size = self.layout.geometry.borrow().client;
        if bounds.x < 0
            || bounds.y < 0
            || bounds.x + bounds.width > size[0]
            || bounds.y + bounds.height > size[1]
        {
            return Err("缩小后保存/取消按钮无法滚动到视口".into());
        }
        let first = controls[0].handle;
        self.layout.reveal_control(self.handle, first);
        let bounds = client_bounds(self.handle, first)?;
        if bounds.y < 0 || bounds.y + bounds.height > size[1] {
            return Err("无法滚回表单顶部".into());
        }
        unsafe {
            SendMessageW(self.handle, WM_DISPLAYCHANGE, 0, 0);
        }
        if let Some(error) = self.layout.error.borrow_mut().take() {
            return Err(error.into());
        }
        Ok(())
    }
}
fn snapshot(control: HWND) -> (String, Option<LRESULT>) {
    let mut class = [0u16; 64];
    let length = unsafe { GetClassNameW(control, class.as_mut_ptr(), class.len() as i32) };
    let class = String::from_utf16_lossy(&class[..length.max(0) as usize]);
    let message = match class.to_ascii_uppercase().as_str() {
        "COMBOBOX" => Some(CB_GETCURSEL),
        "LISTBOX" => Some(LB_GETCURSEL),
        "BUTTON" => Some(BM_GETCHECK),
        "EDIT" => Some(windows_sys::Win32::UI::Controls::EM_GETSEL),
        "MSCTLS_HOTKEY32" => Some(windows_sys::Win32::UI::Controls::HKM_GETHOTKEY),
        _ => None,
    };
    (
        text(control),
        message.map(|m| unsafe { SendMessageW(control, m, 0, 0) }),
    )
}
fn client_bounds(parent: HWND, child: HWND) -> AppResult<Rect> {
    let mut bounds: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(child, &mut bounds) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut point = POINT {
        x: bounds.left,
        y: bounds.top,
    };
    if unsafe { ScreenToClient(parent, &mut point) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(Rect {
        x: point.x,
        y: point.y,
        width: bounds.right - bounds.left,
        height: bounds.bottom - bounds.top,
    })
}

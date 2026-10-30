use super::*;
pub(in crate::platform::windows::blank_input) fn probe(
    controller: HWND,
    parent: HWND,
) -> AppResult<bool> {
    for _ in 0..6 {
        let owner = Surfaces::create_at(controller, parent)?;
        let handles: Vec<_> = owner.windows.iter().map(|w| w.window).collect();
        owner.show()?;
        for window in &handles {
            use windows_sys::Win32::Graphics::Gdi::*;
            let region = unsafe { CreateRectRgn(0, 0, 1, 1) };
            if region.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let empty = unsafe { GetWindowRgn(*window, region) == NULLREGION };
            unsafe {
                DeleteObject(region);
            }
            if !empty {
                return Err("恢复面仍然遮挡桌面背景输入".into());
            }
        }
        for window in &handles {
            let ex = unsafe { GetWindowLongPtrW(*window, GWL_EXSTYLE) } as u32;
            let style = unsafe { GetWindowLongPtrW(*window, GWL_STYLE) } as u32;
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(*window, &mut pid);
            }
            if pid != std::process::id()
                || unsafe { GetParent(*window) } != parent
                || ex & WS_EX_TOPMOST != 0
                || ex & WS_EX_NOREDIRECTIONBITMAP == 0
                || ex & WS_EX_NOACTIVATE == 0
                || style & WS_VISIBLE == 0
                || unsafe { IsWindowVisible(*window) } != 0
            {
                return Err("隔离恢复窗口样式或父窗口错误".into());
            }
            for message in [WM_COMMAND, WM_LBUTTONDBLCLK, WM_CLOSE] {
                unsafe {
                    SendMessageW(*window, message, SHOW, 0);
                }
                let mut msg = unsafe { zeroed() };
                if unsafe {
                    PeekMessageW(
                        &mut msg,
                        controller,
                        super::super::RESTORE,
                        super::super::RESTORE,
                        PM_REMOVE,
                    )
                } == 0
                {
                    return Err("恢复窗口没有发送显示桌面请求".into());
                }
            }
            if unsafe { SendMessageW(*window, WM_MOUSEACTIVATE, 0, 0) } != MA_NOACTIVATE as isize {
                return Err("恢复窗口会激活".into());
            }
        }
        let menu = menu()?;
        let mut text = [0u16; 32];
        let count = unsafe { GetMenuItemCount(menu) };
        let length =
            unsafe { GetMenuStringW(menu, 0, text.as_mut_ptr(), text.len() as i32, MF_BYPOSITION) };
        let command = unsafe { GetMenuItemID(menu, 0) };
        unsafe {
            DestroyMenu(menu);
        }
        if count != 1
            || command as usize != SHOW
            || String::from_utf16_lossy(&text[..length.max(0) as usize]) != "显示桌面"
        {
            return Err("隐藏桌面菜单不止一个显示桌面命令".into());
        }
        drop(owner);
        if handles.iter().any(|w| unsafe { IsWindow(*w) } != 0) {
            return Err("隔离恢复窗口没有释放".into());
        }
    }
    Ok(true)
}

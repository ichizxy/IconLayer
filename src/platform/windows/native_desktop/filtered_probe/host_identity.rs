use super::*;

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(window, message, w, l) }
}
struct Impostor {
    root: HWND,
    view: HWND,
    original_parent: HWND,
    instance: HINSTANCE,
}
impl Drop for Impostor {
    fn drop(&mut self) {
        unsafe {
            // Restore the owned fixture view before destroying its temporary host.
            if !self.view.is_invalid() {
                let _ = SetParent(self.view, Some(self.original_parent));
            }
            let _ = DestroyWindow(self.root);
            let _ = UnregisterClassW(windows::core::w!("WorkerW"), Some(self.instance));
        }
    }
}

/// A genuine Shell control in our process must never become the desktop host,
/// even under a lookalike WorkerW. No Explorer windows are modified.
pub(super) fn verify(shell_view: &IShellView) -> AppResult<()> {
    let before = super::super::super::desktop::find_host().map(|h| h.parent as usize);
    unsafe {
        let window = shell_view.GetWindow()?;
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process != std::process::id() {
            return Err("隔离测试只能操作自己的 Shell 窗口".into());
        }
        let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
            std::ptr::null(),
        ));
        let definition = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(procedure),
            lpszClassName: windows::core::w!("WorkerW"),
            ..Default::default()
        };
        if RegisterClassW(&definition) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let root = match CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            windows::core::w!("WorkerW"),
            windows::core::w!("Fixture desktop lookalike"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            640,
            480,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(root) => root,
            Err(error) => {
                let _ = UnregisterClassW(windows::core::w!("WorkerW"), Some(instance));
                return Err(error.into());
            }
        };
        let mut guard = Impostor {
            root,
            view: HWND::default(),
            original_parent: HWND::default(),
            instance,
        };
        let parent = SetParent(window, Some(root))?;
        guard.view = window;
        guard.original_parent = parent;
        if GetParent(window)? != root {
            return Err("隔离测试未能创建自有桌面相似宿主".into());
        }
        if super::super::super::desktop::find_host().map(|h| h.parent as usize) != before {
            return Err("将其他进程的相似视图当成了系统桌面".into());
        }
        drop(guard);
    }
    Ok(())
}

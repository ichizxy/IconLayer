use super::*;
use crate::platform::windows::desktop;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
const CLASS: PCWSTR = windows::core::w!("DesktopOrganizer.NativeFilterPreview.v1");
const OWNER: PCWSTR = windows::core::w!("DesktopOrganizer.NativeFilterPreview.Owner.v1");
const CLOSED: u32 = WM_APP + 37;
mod input;
pub(super) use input::Receiver;
struct Dpi(DPI_AWARENESS_CONTEXT);
impl Drop for Dpi {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}

pub(super) struct PreviewWindow {
    window: HWND,
    instance: HINSTANCE,
    token: Box<u8>,
    property_set: bool,
    _dpi: Dpi,
}
unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            crate::platform::windows::native_desktop::input_site::READY => {
                input::dispatch(window);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_CLOSE => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_TIMER if w.0 == 1 => {
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                    CLOSED,
                    0,
                    0,
                );
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, w, l),
        }
    }
}
impl PreviewWindow {
    pub fn create(read_only: bool) -> AppResult<Self> {
        Self::create_inner(read_only, false, false)
    }
    pub fn glass() -> AppResult<Self> {
        Self::create_inner(true, true, false)
    }
    pub fn collection() -> AppResult<Self> {
        // Keep only the caption/close button interactive. The caller disables
        // the native child before showing; real items stay read-only.
        Self::create_inner(true, true, true)
    }
    fn create_inner(read_only: bool, glass: bool, closable: bool) -> AppResult<Self> {
        let desktop = desktop::find_host().ok_or("桌面宿主不可用")?;
        let parent = HWND(desktop.parent);
        let context = Dpi(unsafe {
            SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(desktop.parent))
        });
        let monitors = desktop::monitors();
        let monitor = monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| monitors.first())
            .ok_or("没有显示器")?;
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            let definition = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&definition) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            let mut point = POINT {
                x: monitor.work.x + (monitor.work.width - 640).max(0) / 2,
                y: monitor.work.y + (monitor.work.height - 480).max(0) / 2,
            };
            if !glass
                && !windows::Win32::Graphics::Gdi::ScreenToClient(parent, &mut point).as_bool()
            {
                let _ = UnregisterClassW(CLASS, Some(instance));
                return Err(windows::core::Error::from_thread().into());
            }
            let window = match CreateWindowExW(
                WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | if glass {
                        WINDOW_EX_STYLE::default()
                    } else {
                        WS_EX_NOREDIRECTIONBITMAP
                    },
                CLASS,
                if closable {
                    windows::core::w!("原生集合预览（只读，× 退出）")
                } else if read_only {
                    windows::core::w!("系统项目原生视图试验（只读，自动退出）")
                } else {
                    windows::core::w!("原生过滤视图试验（仅临时夹具，× 退出）")
                },
                (if glass {
                    WS_POPUP
                        | if closable {
                            WS_CAPTION | WS_SYSMENU
                        } else {
                            WINDOW_STYLE::default()
                        }
                } else {
                    WS_CHILD | WS_CAPTION | WS_SYSMENU
                }) | WS_CLIPCHILDREN
                    | if read_only && !closable {
                        WS_DISABLED
                    } else {
                        WINDOW_STYLE::default()
                    },
                point.x,
                point.y,
                640,
                480,
                Some(parent),
                None,
                Some(instance),
                None,
            ) {
                Ok(window) => window,
                Err(error) => {
                    let _ = UnregisterClassW(CLASS, Some(instance));
                    return Err(error.into());
                }
            };
            let mut owner = Self {
                window,
                instance,
                token: Box::new(0),
                property_set: false,
                _dpi: context,
            };
            SetPropW(
                window,
                OWNER,
                Some(HANDLE((&*owner.token as *const u8).cast_mut().cast())),
            )?;
            owner.property_set = true;
            if glass {
                // This disposable owned popup stays at the bottom and disabled;
                // it never becomes topmost or replaces/hides Explorer's view.
                SetWindowPos(
                    window,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )?;
            }
            Ok(owner)
        }
    }
    pub fn handle(&self) -> HWND {
        self.window
    }
    pub fn alive(&self) -> bool {
        unsafe { GetPropW(self.window, OWNER).0 == (&*self.token as *const u8).cast_mut().cast() }
    }
    pub fn show(&self, smoke: bool) -> AppResult<()> {
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
            // STARTUPINFO may override the first ShowWindow when a launcher
            // starts hidden. Do not mistake a hidden host for a visible trial.
            if !IsWindowVisible(self.window).as_bool() {
                SetWindowPos(
                    self.window,
                    None,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )?;
            }
            if !IsWindowVisible(self.window).as_bool() {
                return Err("原生试验窗口未真正显示".into());
            }
            if smoke && SetTimer(Some(self.window), 1, 3000, None) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
        }
        Ok(())
    }
}
impl Drop for PreviewWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.property_set || self.alive() {
                let _ = DestroyWindow(self.window);
            }
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
    }
}
pub(super) fn is_closed_message(message: &MSG) -> bool {
    message.hwnd.is_invalid() && message.message == CLOSED
}

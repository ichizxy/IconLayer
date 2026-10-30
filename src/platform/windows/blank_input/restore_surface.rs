//! Own transparent desktop-layer recovery surfaces, present only while hidden.
use crate::application::AppResult;
use std::{
    mem::zeroed,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::ScreenToClient,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
const CLASS: &str = "DesktopOrganizer.HiddenDesktopRestore.v1";
const COOKIE: &str = "DesktopOrganizer.HiddenDesktopRestore.Owner.v1";
const SHOW: usize = 1;
mod checks;
pub(super) use checks::probe;
fn wide(value: &str) -> Vec<u16> {
    super::super::wide(value)
}
struct Owned {
    window: HWND,
    cookie: Rc<u8>,
}
pub(in crate::platform::windows) struct Surfaces {
    windows: Vec<Owned>,
    module: HMODULE,
}
struct Dpi(DPI_AWARENESS_CONTEXT);
mod context_menu;
pub(in crate::platform::windows) use context_menu::ContextMenu;
impl Drop for Dpi {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}
impl Surfaces {
    pub fn create(controller: HWND) -> AppResult<Self> {
        let host = super::super::desktop::find_host().ok_or("桌面恢复入口暂不可用")?;
        Self::create_at(controller, host.parent)
    }
    pub(in crate::platform::windows::blank_input) fn create_at(
        controller: HWND,
        parent: HWND,
    ) -> AppResult<Self> {
        let _dpi =
            Dpi(unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(parent)) });
        if _dpi.0.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let module = unsafe { GetModuleHandleW(null()) };
        let class = wide(CLASS);
        let definition = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: module,
            lpszClassName: class.as_ptr(),
            style: CS_DBLCLKS,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            ..unsafe { zeroed() }
        };
        if unsafe { RegisterClassW(&definition) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut owner = Self {
            windows: Vec::new(),
            module,
        };
        for monitor in super::super::desktop::monitors() {
            let mut point = POINT {
                x: monitor.bounds.x,
                y: monitor.bounds.y,
            };
            if unsafe { ScreenToClient(parent, &mut point) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    wide("显示桌面").as_ptr(),
                    WS_CHILD,
                    point.x,
                    point.y,
                    monitor.bounds.width,
                    monitor.bounds.height,
                    parent,
                    null_mut(),
                    module,
                    null(),
                )
            };
            if window.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let owned = Owned {
                window,
                cookie: Rc::new(0),
            };
            unsafe {
                SetWindowLongPtrW(window, GWLP_USERDATA, controller as isize);
            }
            let success = unsafe {
                SetPropW(
                    window,
                    wide(COOKIE).as_ptr(),
                    (&*owned.cookie as *const u8).cast_mut().cast(),
                )
            };
            owner.windows.push(owned);
            if success == 0 {
                unsafe {
                    DestroyWindow(window);
                }
                return Err(std::io::Error::last_os_error().into());
            }
            let region = unsafe { windows_sys::Win32::Graphics::Gdi::CreateRectRgn(0, 0, 0, 0) };
            if region.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            if unsafe { windows_sys::Win32::Graphics::Gdi::SetWindowRgn(window, region, 0) } == 0 {
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::DeleteObject(region);
                }
                return Err(std::io::Error::last_os_error().into());
            }
        }
        if owner.windows.is_empty() {
            return Err("没有可用屏幕，未隐藏桌面".into());
        }
        Ok(owner)
    }
    pub fn show(&self) -> AppResult<()> {
        for owned in &self.windows {
            if !owned.valid() {
                return Err("桌面恢复入口已失效".into());
            }
            if unsafe {
                SetWindowPos(
                    owned.window,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        Ok(())
    }
}
impl Owned {
    fn valid(&self) -> bool {
        unsafe {
            GetPropW(self.window, wide(COOKIE).as_ptr())
                == (&*self.cookie as *const u8).cast_mut().cast()
        }
    }
}
impl Drop for Surfaces {
    fn drop(&mut self) {
        for owned in &self.windows {
            if owned.valid() {
                unsafe {
                    DestroyWindow(owned.window);
                }
            }
        }
        unsafe {
            UnregisterClassW(wide(CLASS).as_ptr(), self.module);
        }
    }
}
fn menu() -> AppResult<HMENU> {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        if AppendMenuW(menu, MF_STRING, SHOW, wide("显示桌面").as_ptr()) == 0 {
            DestroyMenu(menu);
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(menu)
    }
}
unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let controller = GetWindowLongPtrW(window, GWLP_USERDATA) as HWND;
        let restore = || {
            if !controller.is_null() {
                PostMessageW(controller, super::RESTORE, 0, 0);
            }
        };
        match message {
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = zeroed();
                windows_sys::Win32::Graphics::Gdi::BeginPaint(window, &mut paint);
                windows_sys::Win32::Graphics::Gdi::EndPaint(window, &paint);
                return 0;
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_LBUTTONDBLCLK | WM_CLOSE => {
                restore();
                return 0;
            }
            WM_CONTEXTMENU => {
                if let Ok(menu) = menu() {
                    let mut point = POINT {
                        x: l as u16 as i16 as i32,
                        y: (l >> 16) as u16 as i16 as i32,
                    };
                    if l == -1 {
                        GetCursorPos(&mut point);
                    }
                    SetForegroundWindow(window);
                    let command = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        point.x,
                        point.y,
                        0,
                        window,
                        null(),
                    );
                    DestroyMenu(menu);
                    if command as usize == SHOW {
                        restore();
                    }
                    PostMessageW(window, WM_NULL, 0, 0);
                }
                return 0;
            }
            WM_COMMAND if w & 0xffff == SHOW => {
                restore();
                return 0;
            }
            WM_NCDESTROY => {
                RemovePropW(window, wide(COOKIE).as_ptr());
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            }
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}

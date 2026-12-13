//! The tray owner is an ordinary hidden top-level window so it receives
//! TaskbarCreated. Desktop children and the existing status/watchdog HWND
//! keep their original roles and lifecycle.

use super::{
    tray::{AppIcons, Tray, TrayAction},
    *,
};
use windows::core::PCWSTR;

const CLASS: PCWSTR = w!("DesktopOrganizer.DesktopDrawing.Control.v1");
pub(super) const NEW_BOX: u32 = WM_APP + 0x59;
pub(super) const SET_PLACEMENT: u32 = WM_APP + 0x5a;

pub(super) fn create_box(hwnd: HWND, layer: &Window) {
    layer.organize(hwnd, organization::Intent::Create);
}

pub(super) fn set_window_icon(window: HWND, icons: &AppIcons) {
    unsafe {
        SendMessageW(
            window,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icons.large().0 as isize)),
        );
        SendMessageW(
            window,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(icons.small().0 as isize)),
        );
    }
}

struct State {
    tray: RefCell<Tray>,
    controller: HWND,
    placement: Rc<Cell<organizer::DesktopPlacementMode>>,
}

pub(super) struct TrayOwner {
    window: HWND,
    instance: HINSTANCE,
    state: Box<State>,
    icons: AppIcons,
}

impl TrayOwner {
    pub(super) fn register(controller: HWND) -> Result<Self> {
        let icons = AppIcons::new()?;
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(control),
                lpszClassName: CLASS,
                hIcon: icons.large(),
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            let window = match CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                w!("桌面绘制"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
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
            set_window_icon(window, &icons);
            let tray = match Tray::add(window, instance, &icons) {
                Ok(tray) => tray,
                Err(error) => {
                    let _ = DestroyWindow(window);
                    let _ = UnregisterClassW(CLASS, Some(instance));
                    return Err(error);
                }
            };
            let state = Box::new(State {
                tray: RefCell::new(tray),
                controller,
                placement: Rc::default(),
            });
            SetWindowLongPtrW(window, GWLP_USERDATA, &*state as *const State as isize);
            Ok(Self {
                window,
                instance,
                state,
                icons,
            })
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.state.tray.borrow().is_ready()
    }

    pub(super) fn window(&self) -> HWND {
        self.window
    }

    pub(super) fn icons(&self) -> &AppIcons {
        &self.icons
    }

    pub(super) fn placement(&self) -> Rc<Cell<organizer::DesktopPlacementMode>> {
        self.state.placement.clone()
    }
}

impl Drop for TrayOwner {
    fn drop(&mut self) {
        self.state.tray.get_mut().remove();
        unsafe {
            SetWindowLongPtrW(self.window, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.window);
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
    }
}

unsafe extern "system" fn control(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
        if let Some(state) = state.as_ref() {
            if message == WM_CLOSE || message == WM_ENDSESSION && w.0 != 0 {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            if let Ok(mut tray) = state.tray.try_borrow_mut()
                && (message == tray::MESSAGE || message == tray.taskbar_created())
            {
                if let Some(action) = tray.handle(message, w, l, state.placement.get()) {
                    dispatch_action(state.controller, action);
                }
                return LRESULT(0);
            }
        }
        DefWindowProcW(window, message, w, l)
    }
}

pub(super) fn dispatch_action(controller: HWND, action: TrayAction) {
    unsafe {
        match action {
            TrayAction::NewBox => {
                let _ = PostMessageW(Some(controller), NEW_BOX, WPARAM(0), LPARAM(0));
            }
            TrayAction::SetPlacement(mode) => {
                let value = usize::from(mode == organizer::DesktopPlacementMode::Free);
                let _ = PostMessageW(Some(controller), SET_PLACEMENT, WPARAM(value), LPARAM(0));
            }
            TrayAction::OpenSettings => {
                let _ = PostMessageW(Some(controller), settings::OPEN, WPARAM(0), LPARAM(0));
            }
            TrayAction::RestoreAndExit => PostQuitMessage(0),
            TrayAction::Unavailable => PostQuitMessage(2),
        }
    }
}

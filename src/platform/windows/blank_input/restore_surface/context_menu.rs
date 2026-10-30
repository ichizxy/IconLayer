use super::*;
use crate::domain::desktop_gesture::Point;
/// An owned cookie keeps the identity allocation alive across the menu's
/// nested loop, even when another action destroys its original HWND.
pub(in crate::platform::windows) struct ContextMenu {
    owner: Owned,
    point: Point,
}
impl Surfaces {
    pub fn context_menu(&self, point: Point) -> Option<ContextMenu> {
        let owner = self.windows.iter().find(|w| w.valid())?;
        Some(ContextMenu {
            owner: Owned {
                window: owner.window,
                cookie: owner.cookie.clone(),
            },
            point,
        })
    }
}
impl ContextMenu {
    pub fn show(self) {
        if !self.owner.valid() {
            return;
        }
        let _dpi = Dpi(unsafe {
            SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(self.owner.window))
        });
        if let Ok(menu) = menu() {
            // Caller must release Manager's RefCell borrow before this native
            // nested loop. The cookie is checked again before sending a result.
            let command = unsafe {
                SetForegroundWindow(self.owner.window);
                TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    self.point.x,
                    self.point.y,
                    0,
                    self.owner.window,
                    null(),
                )
            };
            unsafe {
                DestroyMenu(menu);
            }
            if command as usize == SHOW && self.owner.valid() {
                unsafe {
                    SendMessageW(self.owner.window, WM_COMMAND, SHOW, 0);
                }
            }
            if self.owner.valid() {
                unsafe {
                    PostMessageW(self.owner.window, WM_NULL, 0, 0);
                }
            }
        }
    }
}

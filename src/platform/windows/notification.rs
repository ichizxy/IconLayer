use std::sync::{Arc, Mutex};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

/// Owns the right to post to one UI window. Drop this before destroying the window.
/// The lock serializes invalidation with a worker's last PostMessage, preventing
/// a detached slow Shell call from posting to a recycled HWND. HWND-addressed
/// messages also remain deliverable inside native menu/dialog message loops.
pub(super) struct UiNotification {
    target: Arc<Mutex<Option<(usize, u32)>>>,
}
impl UiNotification {
    pub fn new(window: HWND, message: u32) -> Self {
        Self {
            target: Arc::new(Mutex::new(Some((window as usize, message)))),
        }
    }
    pub fn notifier(&self) -> impl Fn() + Send + 'static {
        let target = self.target.clone();
        move || {
            if let Ok(target) = target.lock() {
                if let Some((window, message)) = *target {
                    // SAFETY: UI owner invalidates under this same lock before destruction.
                    unsafe {
                        PostMessageW(window as HWND, message, 0, 0);
                    }
                }
            }
        }
    }
}
impl Drop for UiNotification {
    fn drop(&mut self) {
        if let Ok(mut target) = self.target.lock() {
            *target = None;
        }
    }
}

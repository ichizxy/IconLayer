//! Only the preview's message receiver, not an input hook. The callback is
//! cloned before invocation so nested teardown cannot free an active closure.
use super::*;
use std::rc::Rc;
const PROPERTY: PCWSTR = windows::core::w!("DesktopOrganizer.NativePreview.Input.v1");
struct Handler(Rc<dyn Fn()>);
pub(in crate::platform::windows::native_desktop::filtered_probe::preview) struct Receiver {
    window: HWND,
    handler: Box<Handler>,
}
impl Receiver {
    pub fn new(window: HWND, callback: Rc<dyn Fn()>) -> AppResult<Self> {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        if process != std::process::id()
            || thread != unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() }
        {
            return Err("原生预览接收器拒绝外部窗口".into());
        }
        let receiver = Self {
            window,
            handler: Box::new(Handler(callback)),
        };
        unsafe {
            SetPropW(
                window,
                PROPERTY,
                Some(HANDLE(
                    (&*receiver.handler as *const Handler).cast_mut().cast(),
                )),
            )?;
        }
        Ok(receiver)
    }
}
pub(super) unsafe fn dispatch(window: HWND) {
    // SAFETY: the UI-thread owner removes the property before freeing Handler.
    // No borrow or pointer into that allocation survives the callback.
    let pointer = unsafe { GetPropW(window, PROPERTY) }.0.cast::<Handler>();
    if !pointer.is_null() {
        let callback = unsafe { (*pointer).0.clone() };
        callback();
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        unsafe {
            if GetPropW(self.window, PROPERTY).0
                == (&*self.handler as *const Handler).cast_mut().cast()
            {
                let _ = RemovePropW(self.window, PROPERTY);
            }
        }
    }
}

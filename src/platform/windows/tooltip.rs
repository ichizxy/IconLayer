use super::wide;
use crate::{application::AppResult, domain::layout::Rect};
use std::{
    cell::Cell,
    mem::{size_of, zeroed},
    ptr::null_mut,
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{
        Controls::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) struct Tooltip {
    window: HWND,
    owner: HWND,
    text: Vec<u16>,
    rect: Rect,
    alive: Rc<Cell<HWND>>,
}
impl Tooltip {
    pub fn new(owner: HWND) -> AppResult<Self> {
        // SAFETY: all controls belong to this UI thread. Tooltip is dropped before owner.
        unsafe {
            let controls = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            };
            if InitCommonControlsEx(&controls) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                std::ptr::null(),
                WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                owner,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            if window.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            let alive = Rc::new(Cell::new(window));
            let native_reference = Rc::into_raw(alive.clone());
            if SetWindowSubclass(window, Some(lifetime_proc), 1, native_reference as usize) == 0 {
                drop(Rc::from_raw(native_reference));
                DestroyWindow(window);
                return Err("无法跟踪提示窗口生命周期".into());
            }
            let mut tooltip = Self {
                window,
                owner,
                text: wide(""),
                rect: Rect::default(),
                alive,
            };
            let info = tooltip.info();
            if SendMessageW(window, TTM_ADDTOOLW, 0, &info as *const _ as isize) == 0 {
                return Err(
                    format!("无法注册完整名称提示: {}", std::io::Error::last_os_error()).into(),
                );
            }
            SendMessageW(window, TTM_SETMAXTIPWIDTH, 0, 700);
            SendMessageW(window, TTM_SETDELAYTIME, TTDT_INITIAL as usize, 500);
            SendMessageW(window, TTM_SETDELAYTIME, TTDT_AUTOPOP as usize, 15000);
            Ok(tooltip)
        }
    }
    fn info(&mut self) -> TTTOOLINFOW {
        // SAFETY: zero represents unused optional fields; text stays in this object.
        let mut info: TTTOOLINFOW = unsafe { zeroed() };
        info.cbSize = size_of::<TTTOOLINFOW>() as u32;
        info.uFlags = TTF_SUBCLASS;
        info.hwnd = self.owner;
        info.uId = 1;
        info.lpszText = self.text.as_mut_ptr();
        info.rect = RECT {
            left: self.rect.x,
            top: self.rect.y,
            right: self.rect.x + self.rect.width,
            bottom: self.rect.y + self.rect.height,
        };
        info
    }
    pub fn show_for(&mut self, text: &str, rect: Rect) {
        if self.alive.get().is_null() {
            return;
        }
        let text = wide(text);
        if text == self.text && rect == self.rect {
            return;
        }
        let _previous = std::mem::replace(&mut self.text, text);
        self.rect = rect;
        let info = self.info();
        // SAFETY: synchronous update; retained text buffer remains valid.
        unsafe {
            SendMessageW(self.window, TTM_POP, 0, 0);
            SendMessageW(self.window, TTM_NEWTOOLRECTW, 0, &info as *const _ as isize);
            SendMessageW(
                self.window,
                TTM_UPDATETIPTEXTW,
                0,
                &info as *const _ as isize,
            );
        }
    }
    pub fn clear(&mut self) {
        self.show_for("", Rect::default());
    }
}
impl Drop for Tooltip {
    fn drop(&mut self) {
        // SAFETY: owned UI-thread HWND, possibly already destroyed with its owner.
        unsafe {
            if self.alive.get() == self.window {
                DestroyWindow(self.window);
            }
        }
    }
}

unsafe extern "system" fn lifetime_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    reference: usize,
) -> LRESULT {
    // The subclass owns exactly one Rc reference until WM_NCDESTROY, including
    // when Explorer destroys the parent first. Recycled HWNDs cannot be mistaken
    // for this control. Callback and owner are confined to the same UI thread.
    unsafe {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(window, Some(lifetime_proc), id);
            let alive = Rc::from_raw(reference as *const Cell<HWND>);
            alive.set(null_mut());
            return DefSubclassProc(window, message, w, l);
        }
        DefSubclassProc(window, message, w, l)
    }
}

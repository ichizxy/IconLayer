//! Isolated checks by default; real desktop changes require the separate mode.
use super::*;
use crate::application::AppResult;
use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
mod real;
pub(in crate::platform::windows) use real::run as real_desktop;
struct Window(HWND);
impl Window {
    fn new() -> AppResult<Self> {
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                super::super::wide("STATIC").as_ptr(),
                super::super::wide("blank input isolated probe").as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        if window.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(window))
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
pub(super) fn pump() {
    unsafe {
        let mut msg = std::mem::zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
pub(super) fn wait(mut ready: impl FnMut() -> AppResult<bool>) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        pump();
        if ready()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("桌面显隐检查超时".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
pub(in crate::platform::windows) fn run() -> AppResult<serde_json::Value> {
    let controller = Window::new()?;
    let parent = Window::new()?;
    let counts = || unsafe {
        use windows_sys::Win32::System::Threading::*;
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    };
    let cycle = || -> AppResult<()> {
        restore_surface::probe(controller.0, parent.0)?;
        observer::probe(controller.0)?;
        feature::probe(controller.0, parent.0)?;
        pump();
        Ok(())
    };
    cycle()?;
    let before = counts();
    cycle()?;
    let after = counts();
    if before != after {
        return Err(format!("空白显隐检查资源增长 {before:?} → {after:?}").into());
    }
    Ok(
        serde_json::json!({"isolated_windows":true,"observer_lifecycle":true,
        "restore_surfaces_empty_input_regions":true,
        "simulated_icon_lifecycle":true,"real_desktop_hidden":false,
        "gdi_user_before":before,"gdi_user_after":after,
        "physical_mouse_double_click_tested":false,"files_changed":false}),
    )
}

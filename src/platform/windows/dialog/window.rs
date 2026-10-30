//! Owned dialog resources and DPI-aware layout; state outlives the window.
use super::*;
use crate::{domain::layout::Rect, ui::dialog_layout::DialogLayout};
use std::marker::PhantomData;
use windows_sys::Win32::UI::Controls::SetScrollInfo;
use windows_sys::Win32::UI::HiDpi::*;
mod checks;
pub(super) use checks::verify_show;

const STYLE: u32 = WS_CAPTION | WS_SYSMENU | WS_VSCROLL | WS_HSCROLL | WS_CLIPCHILDREN;
const EX_STYLE: u32 = WS_EX_DLGMODALFRAME;
const SUBCLASS: usize = 1;

pub(super) struct DpiContext(DPI_AWARENESS_CONTEXT);
impl DpiContext {
    pub fn per_monitor() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
    fn for_window(window: HWND) -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window)) })
    }
}
impl Drop for DpiContext {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}
#[derive(Clone, Copy)]
struct Control {
    handle: HWND,
    logical: [i32; 4],
}
struct Layout {
    geometry: RefCell<DialogLayout>,
    controls: RefCell<Vec<Control>>,
    font: Cell<HFONT>,
    alive: Cell<bool>,
    arranging: Cell<bool>,
    error: RefCell<Option<String>>,
}
impl Layout {
    fn arrange(&self, window: HWND) {
        if self.arranging.replace(true) {
            return;
        }
        // Scrollbars alter client size; converge before moving the controls.
        for _ in 0..3 {
            let mut client: RECT = unsafe { zeroed() };
            unsafe {
                GetClientRect(window, &mut client);
            }
            let (extent, offset) = {
                let mut model = self.geometry.borrow_mut();
                model.resize([client.right, client.bottom]);
                (model.extent(), model.offset)
            };
            for (axis, bar) in [(0, SB_HORZ), (1, SB_VERT)] {
                let page = if axis == 0 {
                    client.right
                } else {
                    client.bottom
                };
                let info = SCROLLINFO {
                    cbSize: size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_RANGE | SIF_PAGE | SIF_POS,
                    nMin: 0,
                    nMax: extent[axis] - 1,
                    nPage: page.max(0) as u32,
                    nPos: offset[axis],
                    nTrackPos: 0,
                };
                unsafe {
                    SetScrollInfo(window, bar, &info, 1);
                }
            }
        }
        let positions: Vec<_> = self
            .controls
            .borrow()
            .iter()
            .map(|c| (c.handle, self.geometry.borrow().control(c.logical)))
            .collect();
        for (child, r) in positions {
            unsafe {
                SetWindowPos(
                    child,
                    null_mut(),
                    r.x,
                    r.y,
                    r.width,
                    r.height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        unsafe {
            InvalidateRect(window, null(), 1);
        }
        self.arranging.set(false);
    }
    fn dpi_changed(&self, window: HWND, dpi: u32, suggested: RECT) -> AppResult<()> {
        if self.geometry.borrow().dpi != dpi {
            let font = font(dpi)?;
            self.geometry.borrow_mut().change_dpi(dpi);
            let old = self.font.replace(font);
            let controls = self.controls.borrow().clone();
            for c in controls {
                unsafe {
                    SendMessageW(c.handle, WM_SETFONT, font as usize, 1);
                }
            }
            if !old.is_null() {
                unsafe {
                    DeleteObject(old);
                }
            }
        }
        let area = work_area(unsafe { MonitorFromRect(&suggested, MONITOR_DEFAULTTONEAREST) })?;
        let r = Rect {
            x: suggested.left,
            y: suggested.top,
            width: suggested.right - suggested.left,
            height: suggested.bottom - suggested.top,
        }
        .fit(area);
        if unsafe {
            SetWindowPos(
                window,
                null_mut(),
                r.x,
                r.y,
                r.width,
                r.height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        self.arrange(window);
        Ok(())
    }
    fn scroll(&self, window: HWND, axis: usize, command: i32) {
        let mut info: SCROLLINFO = unsafe { zeroed() };
        info.cbSize = size_of::<SCROLLINFO>() as u32;
        info.fMask = SIF_TRACKPOS;
        unsafe {
            GetScrollInfo(window, if axis == 0 { SB_HORZ } else { SB_VERT }, &mut info);
        }
        let changed = {
            let mut model = self.geometry.borrow_mut();
            let current = model.offset[axis];
            let line = model.px(28);
            let page = model.client[axis].max(line);
            let next = match command {
                SB_LINEUP => current - line,
                SB_LINEDOWN => current + line,
                SB_PAGEUP => current - page,
                SB_PAGEDOWN => current + page,
                SB_TOP => 0,
                SB_BOTTOM => model.maximum(axis),
                SB_THUMBPOSITION | SB_THUMBTRACK => info.nTrackPos,
                _ => current,
            };
            model.scroll_to(axis, next)
        };
        if changed {
            self.arrange(window);
        }
    }
    fn reveal_focus(&self, window: HWND) {
        let child = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() };
        self.reveal_control(window, child);
    }
    fn reveal_control(&self, window: HWND, mut child: HWND) {
        if child.is_null() || child == window {
            return;
        }
        unsafe {
            while !GetParent(child).is_null() && GetParent(child) != window {
                child = GetParent(child);
            }
            if GetParent(child) != window {
                return;
            }
            let mut bounds: RECT = zeroed();
            if GetWindowRect(child, &mut bounds) == 0 {
                return;
            }
            let mut origin = POINT {
                x: bounds.left,
                y: bounds.top,
            };
            if ScreenToClient(window, &mut origin) == 0 {
                return;
            }
            let changed = {
                let mut model = self.geometry.borrow_mut();
                let r = Rect {
                    x: origin.x + model.offset[0],
                    y: origin.y + model.offset[1],
                    width: bounds.right - bounds.left,
                    height: bounds.bottom - bounds.top,
                };
                model.reveal(r)
            };
            if changed {
                self.arrange(window);
            }
        }
    }
    fn recover(&self, window: HWND) -> AppResult<()> {
        let mut current: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(window, &mut current) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let dpi = unsafe { GetDpiForWindow(window) }.max(96);
        let extent = {
            let mut model = self.geometry.borrow().clone();
            model.change_dpi(dpi);
            model.extent()
        };
        let mut size = RECT {
            left: 0,
            top: 0,
            right: extent[0],
            bottom: extent[1],
        };
        if unsafe {
            AdjustWindowRectExForDpi(
                &mut size,
                STYLE & !(WS_HSCROLL | WS_VSCROLL),
                0,
                EX_STYLE,
                dpi,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        current.right = current.left + size.right - size.left;
        current.bottom = current.top + size.bottom - size.top;
        self.dpi_changed(window, dpi, current)
    }
}
pub(super) struct Window<'a> {
    pub handle: HWND,
    layout: Box<Layout>,
    module: HMODULE,
    class: Vec<u16>,
    _state: PhantomData<&'a ()>,
}
impl<'a> Window<'a> {
    /// Width/height describe content at 96 DPI, excluding the title bar.
    pub fn new<T>(
        state: &'a T,
        name: &str,
        title: &str,
        width: i32,
        height: i32,
        procedure: WNDPROC,
    ) -> AppResult<Self> {
        let _context = DpiContext::per_monitor();
        unsafe {
            let module = GetModuleHandleW(null());
            let class = wide(name);
            let mut cursor: POINT = zeroed();
            GetCursorPos(&mut cursor);
            let area = work_area(MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST))?;
            let definition = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: procedure,
                hInstance: module,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
                lpszClassName: class.as_ptr(),
                ..zeroed()
            };
            if RegisterClassExW(&definition) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(std::io::Error::last_os_error().into());
            }
            // Create hidden on the selected monitor, then ask for its actual DPI.
            let handle = CreateWindowExW(
                EX_STYLE,
                class.as_ptr(),
                wide(title).as_ptr(),
                STYLE,
                area.x + area.width / 2,
                area.y + area.height / 2,
                1,
                1,
                null_mut(),
                null_mut(),
                module,
                (state as *const T).cast(),
            );
            if handle.is_null() {
                UnregisterClassW(class.as_ptr(), module);
                return Err(std::io::Error::last_os_error().into());
            }
            let dpi = GetDpiForWindow(handle).max(96);
            let layout = Box::new(Layout {
                geometry: RefCell::new(DialogLayout::new([width, height], dpi)),
                controls: RefCell::new(Vec::new()),
                font: Cell::new(null_mut()),
                alive: Cell::new(true),
                arranging: Cell::new(false),
                error: RefCell::new(None),
            });
            let result = Self {
                handle,
                layout,
                module,
                class,
                _state: PhantomData,
            };
            result.layout.font.set(font(dpi)?);
            if SetWindowSubclass(
                handle,
                Some(layout_proc),
                SUBCLASS,
                &*result.layout as *const Layout as usize,
            ) == 0
            {
                return Err("无法注册对话框 DPI 处理".into());
            }
            let extent = result.layout.geometry.borrow().extent();
            let mut outer = RECT {
                left: 0,
                top: 0,
                right: extent[0],
                bottom: extent[1],
            };
            if AdjustWindowRectExForDpi(
                &mut outer,
                STYLE & !(WS_VSCROLL | WS_HSCROLL),
                0,
                EX_STYLE,
                dpi,
            ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            let w = outer.right - outer.left;
            let h = outer.bottom - outer.top;
            let x = area.x + (area.width - w).max(0) / 2;
            let y = area.y + (area.height - h).max(0) / 2;
            result.layout.dpi_changed(
                handle,
                dpi,
                RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                },
            )?;
            Ok(result)
        }
    }
    pub fn control(
        &self,
        kind: &str,
        text: &str,
        style: u32,
        id: usize,
        logical: [i32; 4],
    ) -> AppResult<HWND> {
        let _context = DpiContext::for_window(self.handle);
        let r = self.layout.geometry.borrow().control(logical);
        unsafe {
            let handle = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                r.x,
                r.y,
                r.width,
                r.height,
                self.handle,
                id as HMENU,
                self.module,
                null(),
            );
            if handle.is_null() {
                return Err(std::io::Error::last_os_error().into());
            }
            self.layout
                .controls
                .borrow_mut()
                .push(Control { handle, logical });
            SendMessageW(handle, WM_SETFONT, self.layout.font.get() as usize, 1);
            Ok(handle)
        }
    }
    fn show(&self) -> AppResult<()> {
        unsafe {
            // STARTUPINFO may override the process's first ShowWindow call with
            // SW_HIDE (for example when a launcher hides the console). A form
            // explicitly requested by the user must still become visible.
            ShowWindow(self.handle, SW_SHOWNOACTIVATE);
            if IsWindowVisible(self.handle) == 0
                && SetWindowPos(
                    self.handle,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            if IsWindowVisible(self.handle) == 0 {
                return Err("对话框无法显示".into());
            }
        }
        Ok(())
    }
    pub fn run(&self, done: &Cell<bool>, focus: HWND) -> AppResult<()> {
        self.show()?;
        unsafe {
            SetForegroundWindow(self.handle);
            SetFocus(focus);
            self.layout.reveal_focus(self.handle);
            let mut message: MSG = zeroed();
            while !done.get() && self.layout.alive.get() {
                if let Some(error) = self.layout.error.borrow_mut().take() {
                    return Err(error.into());
                }
                let result = GetMessageW(&mut message, null_mut(), 0, 0);
                if result < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                if result == 0 {
                    PostQuitMessage(message.wParam as i32);
                    break;
                }
                let previous = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
                if IsDialogMessageW(self.handle, &message) == 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                if previous != windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus() {
                    self.layout.reveal_focus(self.handle);
                }
            }
        }
        Ok(())
    }
}
impl Drop for Window<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.layout.alive.get() {
                DestroyWindow(self.handle);
            }
            if !self.layout.font.get().is_null() {
                DeleteObject(self.layout.font.get());
            }
            UnregisterClassW(self.class.as_ptr(), self.module);
        }
    }
}
unsafe extern "system" fn layout_proc(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: Box<Layout> is stable until DestroyWindow returns. Callback and
    // owner are on one UI thread; WM_NCDESTROY prevents recycled HWND access.
    unsafe {
        let layout = &*(data as *const Layout);
        match message {
            WM_NCDESTROY => {
                layout.alive.set(false);
                RemoveWindowSubclass(window, Some(layout_proc), id);
            }
            WM_DPICHANGED if l != 0 => {
                if let Err(error) =
                    layout.dpi_changed(window, (w & 0xffff) as u32, *(l as *const RECT))
                {
                    *layout.error.borrow_mut() = Some(error.to_string());
                }
                return 0;
            }
            WM_SIZE => layout.arrange(window),
            WM_DISPLAYCHANGE => {
                if let Err(error) = layout.recover(window) {
                    *layout.error.borrow_mut() = Some(error.to_string());
                }
                return 0;
            }
            WM_SETTINGCHANGE if w == SPI_SETWORKAREA as usize => {
                if let Err(error) = layout.recover(window) {
                    *layout.error.borrow_mut() = Some(error.to_string());
                }
                return 0;
            }
            WM_VSCROLL | WM_HSCROLL => {
                layout.scroll(
                    window,
                    if message == WM_HSCROLL { 0 } else { 1 },
                    (w & 0xffff) as i32,
                );
                return 0;
            }
            WM_MOUSEWHEEL => {
                let delta = (w >> 16) as u16 as i16;
                if delta != 0 {
                    let changed = {
                        let mut model = layout.geometry.borrow_mut();
                        let next = model.offset[1] - model.px(56) * i32::from(delta) / 120;
                        model.scroll_to(1, next)
                    };
                    if changed {
                        layout.arrange(window);
                        return 0;
                    }
                }
            }
            _ => {}
        }
        DefSubclassProc(window, message, w, l)
    }
}
fn work_area(monitor: HMONITOR) -> AppResult<Rect> {
    let mut info: MONITORINFO = unsafe { zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(Rect {
        x: info.rcWork.left,
        y: info.rcWork.top,
        width: info.rcWork.right - info.rcWork.left,
        height: info.rcWork.bottom - info.rcWork.top,
    })
}
fn font(dpi: u32) -> AppResult<HFONT> {
    let height = -(((14u64 * u64::from(dpi) + 48) / 96).min(i32::MAX as u64) as i32);
    let font = unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            DEFAULT_PITCH as u32,
            wide("Microsoft YaHei UI").as_ptr(),
        )
    };
    if font.is_null() {
        Err(std::io::Error::last_os_error().into())
    } else {
        Ok(font)
    }
}
pub(super) fn text(window: HWND) -> String {
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(window).max(0) as usize + 1];
        let length =
            GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buffer[..length])
    }
}

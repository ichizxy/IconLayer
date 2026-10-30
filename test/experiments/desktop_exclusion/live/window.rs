use super::*;
use std::cell::Cell;

pub struct Frame {
    pub hwnd: HWND,
    pub state: Box<State>,
}
pub struct State {
    pub desired: Cell<RECT>,
    pub applied: Cell<RECT>,
    pub closed: Cell<bool>,
    pub reset: Cell<bool>,
    pub interactions: Cell<u32>,
    pub member_count: Cell<usize>,
    pub drag_finished: Cell<bool>,
    drag: Cell<Option<(POINT, RECT, bool)>>,
    work: RECT,
    minimum: POINT,
}
impl Frame {
    pub fn new(parent: HWND, rect: RECT, work: RECT) -> Result<Self> {
        let state = Box::new(State {
            desired: Cell::new(rect),
            applied: Cell::new(rect),
            closed: Cell::new(false),
            reset: Cell::new(false),
            interactions: Cell::new(0),
            member_count: Cell::new(2),
            drag_finished: Cell::new(false),
            drag: Cell::new(None),
            work,
            minimum: POINT {
                x: rect.right - rect.left,
                y: rect.bottom - rect.top,
            },
        });
        unsafe {
            let instance = HINSTANCE(
                windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null())
                    .cast(),
            );
            let class = windows::core::w!("DesktopOrganizerLiveNativeFenceTest");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                style: CS_DBLCLKS,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_thread().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                windows::core::w!("原生围栏单盒试验"),
                WS_CHILD,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                Some(parent),
                None,
                Some(instance),
                Some((&*state as *const State).cast()),
            )
            .map_err(|e| format!("CreateWindowExW: {e}"))?;
            let frame = Self { hwnd, state };
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 225, LWA_ALPHA)
                .map_err(|e| format!("Frame alpha: {e}"))?;
            frame.state.applied.set(RECT::default());
            frame.apply(rect)?;
            Ok(frame)
        }
    }
    pub fn apply(&self, rect: RECT) -> Result<()> {
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        unsafe {
            let previous = self.state.applied.get();
            let resized =
                width != previous.right - previous.left || height != previous.bottom - previous.top;
            if resized {
                let full = CreateRectRgn(0, 0, width, height);
                let content = CreateRectRgn(3, 34, width - 3, height - 3);
                CombineRgn(Some(full), Some(full), Some(content), RGN_DIFF);
                let _ = DeleteObject(HGDIOBJ(content.0));
                // Region ownership transfers only when SetWindowRgn succeeds.
                if SetWindowRgn(self.hwnd, Some(full), true) == 0 {
                    let _ = DeleteObject(HGDIOBJ(full.0));
                    return Err("SetWindowRgn failed".into());
                }
            }
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                rect.left,
                rect.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            self.state.applied.set(rect);
            if resized {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
        Ok(())
    }
    pub fn dragging(&self) -> bool {
        self.state.drag.get().is_some()
    }
    pub fn set_count(&self, count: usize) {
        if self.state.member_count.replace(count) != count {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }
    pub fn content_is_hole(&self) -> bool {
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            let rect = self.state.applied.get();
            let valid = GetWindowRgn(self.hwnd, region).0 != 0
                && PtInRegion(region, 10, 10).as_bool()
                && !PtInRegion(
                    region,
                    (rect.right - rect.left) / 2,
                    (rect.bottom - rect.top) / 2,
                )
                .as_bool();
            let _ = DeleteObject(HGDIOBJ(region.0));
            valid
        }
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let state = &*ptr;
        match msg {
            WM_CLOSE => {
                state.closed.set(true);
                let _ = ShowWindow(hwnd, SW_HIDE);
                return LRESULT(0);
            }
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_LBUTTONDBLCLK => {
                state.reset.set(true);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let rect = state.applied.get();
                let x = lp.0 as i16 as i32;
                let y = (lp.0 >> 16) as i16 as i32;
                if y < 34 && x > rect.right - rect.left - 34 {
                    state.closed.set(true);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    return LRESULT(0);
                }
                let mut cursor = POINT::default();
                let _ = GetCursorPos(&mut cursor);
                state.drag.set(Some((cursor, rect, y >= 34)));
                state.interactions.set(state.interactions.get() + 1);
                windows_sys::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd.0);
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                if let Some((start, original, resize)) = state.drag.get() {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let dx = p.x - start.x;
                    let dy = p.y - start.y;
                    let mut next = original;
                    if resize {
                        next.right = (original.right + dx)
                            .clamp(original.left + state.minimum.x, state.work.right);
                        next.bottom = (original.bottom + dy)
                            .clamp(original.top + state.minimum.y, state.work.bottom);
                    } else {
                        let w = original.right - original.left;
                        let h = original.bottom - original.top;
                        next.left =
                            (original.left + dx).clamp(state.work.left, state.work.right - w);
                        next.top = (original.top + dy).clamp(state.work.top, state.work.bottom - h);
                        next.right = next.left + w;
                        next.bottom = next.top + h;
                    }
                    state.desired.set(next);
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if state.drag.take().is_some() {
                    state.drag_finished.set(true);
                }
                let _ = windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if state.drag.take().is_some() {
                    state.drag_finished.set(true);
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                let mut rect = RECT::default();
                let _ = GetClientRect(hwnd, &mut rect);
                let brush = CreateSolidBrush(COLORREF(0x00946438));
                FillRect(dc, &rect, brush);
                let _ = DeleteObject(HGDIOBJ(brush.0));
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0xffffff));
                SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                let mut text: Vec<u16> = format!(
                    "原生围栏 · {} 项  |  实时跟随 / 拖入拖出",
                    state.member_count.get()
                )
                .encode_utf16()
                .collect();
                let mut title = RECT {
                    left: 10,
                    top: 0,
                    right: rect.right - 36,
                    bottom: 34,
                };
                DrawTextW(
                    dc,
                    &mut text,
                    &mut title,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
                );
                let mut close: Vec<u16> = "×".encode_utf16().collect();
                let mut close_rect = RECT {
                    left: rect.right - 34,
                    top: 0,
                    right: rect.right,
                    bottom: 34,
                };
                DrawTextW(
                    dc,
                    &mut close,
                    &mut close_rect,
                    DT_SINGLELINE | DT_CENTER | DT_VCENTER,
                );
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

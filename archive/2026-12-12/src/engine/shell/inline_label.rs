//! Explorer edits the label at the icon, with a wrapping, centered Unicode EDIT.
//! Our live icon surface is an alpha-composited child of WorkerW. A border-only
//! owned popup keeps GDI/IME visible without baking a second edit into that layer.
use crate::{Result, desktop::Profile, input::Rect, render::Visual};
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::*,
        UI::{
            Controls::{EM_GETLINECOUNT, EM_LIMITTEXT, EM_SETSEL},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse as keys,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const MAX_NAME: usize = 32_767;

pub(crate) struct LabelAnchor {
    center: i32,
    above: i32,
    below: i32,
    max_width: i32,
    min_width: i32,
    caret_room: i32,
    work: Rect,
    font: LOGFONTW,
    pad: i32,
}
impl LabelAnchor {
    pub(crate) fn new(v: &Visual, p: &Profile) -> Self {
        let label = v.label_bounds(Some(v.item.id));
        let width = (p.grid.step.x + p.px(3)).max(label.right - label.left + 2);
        let center = (v.icon.left + v.icon.right) / 2;
        Self {
            center: center + 1,
            above: v.icon.top - 1,
            below: v.icon.bottom + p.px(1),
            max_width: width,
            min_width: p.px(27),
            caret_room: p.px(8),
            work: p.grid.bounds,
            font: p.font,
            pad: p.px(1),
        }
    }
}
const RESIZE: u32 = WM_APP + 37;
struct Session {
    done: Cell<Option<bool>>,
    composing: Cell<bool>,
    line: i32,
    pad: i32,
    center: i32,
    left: i32,
    right: i32,
    min_width: i32,
    caret_room: i32,
    font: HFONT,
    below: i32,
    above: i32,
    top: i32,
    bottom: i32,
    width: i32,
}
impl Session {
    unsafe fn resize(&self, edit: HWND) {
        unsafe {
            let mut text = vec![0; GetWindowTextLengthW(edit) as usize + 1];
            let len = GetWindowTextW(edit, &mut text) as usize;
            let dc = GetDC(Some(edit));
            let old = SelectObject(dc, self.font.into());
            let mut extent = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &text[..len], &mut extent);
            SelectObject(dc, old);
            ReleaseDC(Some(edit), dc);
            let width =
                (extent.cx + self.caret_room).clamp(self.min_width.min(self.width), self.width);
            let x = (self.center - width / 2).clamp(self.left, self.right - width);
            let mut old_rect = RECT::default();
            let _ = GetWindowRect(edit, &mut old_rect);
            if old_rect.right - old_rect.left != width {
                let _ = SetWindowPos(
                    edit,
                    None,
                    x,
                    old_rect.top,
                    width,
                    old_rect.bottom - old_rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            let lines = SendMessageW(edit, EM_GETLINECOUNT, None, None).0.max(1) as i32;
            let h = (self.line * lines + self.pad * 2).min(self.bottom - self.top);
            let y = if self.below + h <= self.bottom {
                self.below
            } else {
                self.above - h
            };
            let _ = SetWindowPos(
                edit,
                None,
                x,
                y.clamp(self.top, self.bottom - h),
                width,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}
unsafe extern "system" fn on_edit(
    raw: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    w: usize,
    l: isize,
    id: usize,
    data: usize,
) -> isize {
    unsafe {
        let s = &*(data as *const Session);
        let edit = HWND(raw);
        match msg {
            WM_IME_STARTCOMPOSITION => s.composing.set(true),
            WM_IME_ENDCOMPOSITION => s.composing.set(false),
            WM_KEYDOWN
                if !s.composing.get() && matches!(w as u16, keys::VK_RETURN | keys::VK_ESCAPE) =>
            {
                s.done.set(Some(w as u16 == keys::VK_RETURN));
                let _ = PostMessageW(Some(edit), WM_NULL, WPARAM(0), LPARAM(0));
                return 0;
            }
            WM_KILLFOCUS if s.done.get().is_none() => {
                s.done.set(Some(true));
                let _ = PostMessageW(Some(edit), WM_NULL, WPARAM(0), LPARAM(0));
            }
            WM_NCDESTROY => {
                s.done.set(Some(false));
                RemoveWindowSubclass(raw, Some(on_edit), id);
            }
            RESIZE => {
                s.resize(edit);
                return 0;
            }
            _ => (),
        }
        let result = DefSubclassProc(raw, msg, w, l);
        if matches!(
            msg,
            WM_CHAR
                | WM_KEYDOWN
                | WM_CLEAR
                | WM_CUT
                | WM_PASTE
                | WM_UNDO
                | WM_IME_COMPOSITION
                | WM_SETTEXT
                | windows::Win32::UI::Controls::EM_REPLACESEL
        ) {
            let _ = PostMessageW(Some(edit), RESIZE, WPARAM(0), LPARAM(0));
        }
        result
    }
}
pub(super) fn edit(
    owner: HWND,
    a: &LabelAnchor,
    label: &[u16],
    end: usize,
) -> Result<Option<Vec<u16>>> {
    unsafe {
        let mut offset = POINT::default();
        ClientToScreen(owner, &mut offset).ok()?;
        let width = a.max_width.min(a.work.right - a.work.left);
        let x = offset.x + (a.center - width / 2).clamp(a.work.left, a.work.right - width);
        let below = offset.y + a.below;
        let initial: Vec<_> = label.iter().copied().chain(Some(0)).collect();
        let edit = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("EDIT"),
            PCWSTR(initial.as_ptr()),
            WS_POPUP | WS_BORDER | WINDOW_STYLE((ES_CENTER | ES_MULTILINE | ES_AUTOVSCROLL) as u32),
            x,
            below,
            width,
            32,
            Some(owner),
            None,
            None,
            None,
        )?;
        struct Handles(HWND, HFONT);
        impl Drop for Handles {
            fn drop(&mut self) {
                unsafe {
                    if IsWindow(Some(self.0)).as_bool() {
                        let _ = DestroyWindow(self.0);
                    }
                    if !self.1.is_invalid() {
                        let _ = DeleteObject(self.1.into());
                    }
                }
            }
        }
        let handles = Handles(edit, CreateFontIndirectW(&a.font));
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(handles.1.0 as usize)),
            Some(LPARAM(1)),
        );
        let dc = GetDC(Some(edit));
        let old = SelectObject(dc, handles.1.into());
        let mut metrics = TEXTMETRICW::default();
        let measured = GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        ReleaseDC(Some(edit), dc);
        measured.ok()?;
        let session = Session {
            done: Cell::new(None),
            composing: Cell::new(false),
            line: metrics.tmHeight.max(1),
            pad: a.pad.max(2),
            center: offset.x + a.center,
            left: offset.x + a.work.left,
            right: offset.x + a.work.right,
            min_width: a.min_width,
            caret_room: a.caret_room,
            font: handles.1,
            below,
            above: offset.y + a.above,
            top: offset.y + a.work.top,
            bottom: offset.y + a.work.bottom,
            width,
        };
        if SetWindowSubclass(
            edit.0,
            Some(on_edit),
            1,
            &session as *const Session as usize,
        ) == 0
        {
            return Err("不能接收文件名输入".into());
        }
        // Keep the subclass state alive through every exit, including a quit message.
        let result = (|| -> Result<Option<Vec<u16>>> {
            session.resize(edit);
            SendMessageW(edit, EM_LIMITTEXT, Some(WPARAM(MAX_NAME)), None);
            let _ = ShowWindow(edit, SW_SHOW);
            keys::SetFocus(edit.0);
            if keys::GetFocus() != edit.0 {
                return Err("文件名编辑框未取得键盘焦点".into());
            }
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(end as isize)));
            while session.done.get().is_none() {
                let mut m = MSG::default();
                let status = GetMessageW(&mut m, None, 0, 0).0;
                if status < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                if status == 0 {
                    PostQuitMessage(m.wParam.0 as i32);
                    return Ok(None);
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            if session.done.get() != Some(true) || !IsWindow(Some(edit)).as_bool() {
                return Ok(None);
            }
            let mut value = vec![0; GetWindowTextLengthW(edit) as usize + 1];
            let n = GetWindowTextW(edit, &mut value);
            value.truncate(n as usize);
            Ok(Some(value))
        })();
        RemoveWindowSubclass(edit.0, Some(on_edit), 1);
        if keys::GetFocus() == edit.0 && IsWindow(Some(owner)).as_bool() {
            keys::SetFocus(owner.0);
        }
        drop(handles);
        result
    }
}

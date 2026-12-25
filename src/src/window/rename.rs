//! Owned EDIT stays above the layered surface, including when Explorer
//! parents that surface. No separate label is painted during editing.
use super::*;
use crate::{model::Frame, pixels::Dib, text::Font};
use file_policy::names::{self, Edit, MAX_UTF16};
use std::path::Path;
use windows::Win32::UI::Controls::{
    EM_GETLINECOUNT, EM_GETRECT, EM_GETSEL, EM_LIMITTEXT, EM_POSFROMCHAR, EM_SCROLLCARET,
    EM_SETMARGINS, EM_SETSEL,
};

#[cfg(test)]
pub(super) mod tests;

pub(super) fn extension_changed(old: &str, new: &str) -> bool {
    fn extension(s: &str) -> Option<&str> {
        Path::new(s).extension()?.to_str()
    }
    names::extension_changed(extension(old), extension(new))
}

pub(super) fn confirm_extension(owner: HWND, item: &Bound, next: &str) -> AppResult<bool> {
    let leaf = Path::new(&item.source)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("无效文件名")?;
    let text =
        format!("更改文件扩展名可能会导致文件不可用。\n\n确定要将“{leaf}”重命名为“{next}”吗？");
    #[cfg(not(test))]
    if crate::session::isolated() {
        return Err("缺少扩展名确认测试计划".into());
    }
    #[cfg(test)]
    let _driver = tests::PromptDriver::start(owner)?;
    let choice = unsafe {
        MessageBoxW(
            Some(owner),
            &HSTRING::from(text),
            w!("重命名"),
            MB_ICONWARNING | MB_OKCANCEL | MB_DEFBUTTON2,
        )
    };
    Ok(choice == IDOK)
}

fn edit_name<'a>(leaf: &'a str, display: &str, directory: bool) -> Edit<'a> {
    let stem = Path::new(leaf)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or(leaf);
    Edit::new(leaf, stem, display, directory)
}

fn read_name(hwnd: HWND, name: &Edit<'_>) -> AppResult<Option<String>> {
    let mut buf = [0u16; MAX_UTF16 + 1];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
    if n != 0 && unsafe { GetWindowTextLengthW(hwnd) } as usize != n {
        return Err("文件名过长".into());
    }
    name.finish(&buf[..n]).map_err(|_| "无效文件名".into())
}

#[derive(Clone, Copy)]
enum Align {
    AboveIcon,
    BelowIcon,
    Row,
}

struct Placement {
    anchor: POINT,
    align: Align,
    work: RECT,
    width: i32,
    line: i32,
}

impl Placement {
    fn at(
        owner: HWND,
        frame: &Frame,
        bounds: crate::model::Rect,
        width: i32,
        line: i32,
        row: Option<crate::model::Rect>,
    ) -> AppResult<Self> {
        let (align, x, y, width) = if let Some(cell) = row {
            (
                Align::Row,
                cell.left,
                cell.middle().y,
                cell.right - cell.left,
            )
        } else if frame.label.top < frame.icon.top {
            (
                Align::AboveIcon,
                frame.label.middle().x,
                frame.label.bottom,
                width,
            )
        } else {
            (
                Align::BelowIcon,
                frame.label.middle().x,
                frame.label.top,
                width,
            )
        };
        let mut anchor = POINT {
            x: x - bounds.left,
            y: y - bounds.top,
        };
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            ClientToScreen(owner, &mut anchor).ok().map_err(error)?;
            GetMonitorInfoW(
                MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .ok()
            .map_err(error)?;
        }
        Ok(Self {
            anchor,
            align,
            work: monitor.rcWork,
            width,
            line,
        })
    }

    fn rect(&self, width: i32, lines: i32) -> RECT {
        let work = self.work;
        let w = width.min(work.right - work.left);
        let h = (self.line * lines.max(1) + 4).min(work.bottom - work.top);
        let center = self.anchor.x - w / 2 + 1;
        let (x, y) = match self.align {
            Align::Row => (self.anchor.x, self.anchor.y - h / 2),
            Align::AboveIcon => (center, self.anchor.y - h + 2),
            Align::BelowIcon => (center, self.anchor.y - 1),
        };
        let left = x.clamp(work.left, work.right - w);
        let top = y.clamp(work.top, work.bottom - h);
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        }
    }
}

struct Sizing {
    placement: Placement,
    measure: Dib,
    padding: i32,
    last: Vec<u16>,
    row_width: i32,
}

impl Sizing {
    fn new(hwnd: HWND, placement: Placement, font: &Font) -> AppResult<Self> {
        let measure = Dib::new(1, 1)?;
        let mut window = RECT::default();
        let mut format = RECT::default();
        unsafe {
            SelectObject(measure.dc, font.0.into());
            GetWindowRect(hwnd, &mut window).map_err(error)?;
            SendMessageW(hwnd, EM_GETRECT, None, Some(LPARAM((&raw mut format) as _)));
        }
        // EDIT's margins depend on the installed icon font and theme.
        let padding = window.right - window.left - (format.right - format.left);
        let mut sizing = Self {
            placement,
            measure,
            padding,
            last: Vec::new(),
            row_width: window.right - window.left,
        };
        sizing.update(hwnd)?;
        Ok(sizing)
    }

    fn update(&mut self, hwnd: HWND) -> AppResult<()> {
        let mut buf = [0u16; MAX_UTF16 + 1];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        if self.last == buf[..n] {
            return Ok(());
        }
        self.last.clear();
        self.last.extend_from_slice(&buf[..n]);
        let p = &self.placement;
        let row = matches!(p.align, Align::Row);
        let mut r = RECT {
            right: if n == 0 && row { 0 } else { p.width },
            ..Default::default()
        };
        let layout = if row {
            DT_SINGLELINE
        } else {
            DT_WORDBREAK | DT_EDITCONTROL
        };
        unsafe {
            if n > 0
                && DrawTextW(
                    self.measure.dc,
                    &mut buf[..n],
                    &mut r,
                    layout | DT_NOPREFIX | DT_CALCRECT,
                ) == 0
            {
                return Err("无法测量重命名文字".into());
            }
            let width = if row {
                // Leave roughly one ideograph ahead of the caret. Stop
                // resizing at the column edge; EDIT then scrolls in place.
                (r.right + self.padding + p.line)
                    .clamp(4 * p.line, 22 * p.line)
                    .min(p.width)
            } else {
                // Keep the desktop's short-name floor and word wrapping.
                r.right.clamp((p.width + 4) / 4, p.width) + self.padding
            };
            let fit = |lines| {
                let rect = p.rect(width, lines);
                SetWindowPos(
                    hwnd,
                    None,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
                .map_err(error)
            };
            if row {
                if width != self.row_width {
                    fit(1)?;
                    self.row_width = width;
                }
                // EDIT can retain a fractional first glyph after backspacing
                // a scrolled name. Reveal the start once it fits again,
                // without resetting the text, undo history or caret.
                if n > 0
                    && r.right + self.padding < width
                    && (SendMessageW(hwnd, EM_POSFROMCHAR, None, None).0 as i16) < 0
                {
                    let sel = SendMessageW(hwnd, EM_GETSEL, None, None).0;
                    let caret = sel & 0xffff;
                    if caret == sel >> 16 {
                        SendMessageW(hwnd, EM_SETSEL, None, None);
                        SendMessageW(hwnd, EM_SCROLLCARET, None, None);
                        SendMessageW(
                            hwnd,
                            EM_SETSEL,
                            Some(WPARAM(caret as usize)),
                            Some(LPARAM(caret)),
                        );
                    }
                }
                return Ok(());
            }
            let lines = (r.bottom / p.line).max(1);
            fit(lines)?;
            // EDIT can wrap fallback glyphs differently from DrawText.
            let actual = SendMessageW(hwnd, EM_GETLINECOUNT, None, None).0 as i32;
            if actual != lines {
                fit(actual)?;
            }
        }
        Ok(())
    }
}

impl Surface {
    pub(super) fn edit(
        &self,
        frame: &Frame,
        tab: Option<crate::shelf::TabId>,
        leaf: &str,
        directory: bool,
        revision: u64,
    ) -> AppResult<Option<String>> {
        use crate::render::Editing;
        let target = tab.map_or(Editing::Desktop(frame.id), |t| {
            Editing::Directory(t, frame.id)
        });
        let (bounds, dpi, native_width, label_font, name, row) = {
            let s = self.state.borrow();
            (
                s.canvas.bounds,
                if tab.is_none() {
                    s.desktop.screen(frame.id).physical_dpi.max(96)
                } else {
                    frame.dpi
                },
                s.desktop.native_title_width(),
                s.desktop.label_font().clone(),
                edit_name(
                    leaf,
                    s.items().get(frame.id).map_or(leaf, |i| i.name.as_str()),
                    directory,
                ),
                s.canvas.row_editor(&s.desktop, target)?,
            )
        };
        let (cell, font, style) = match row {
            Some((cell, font)) => (Some(cell), font, ES_LEFT | ES_AUTOHSCROLL),
            None => (
                None,
                Font::for_label(&label_font, dpi, native_width.is_some())?,
                ES_CENTER | ES_MULTILINE | ES_AUTOVSCROLL,
            ),
        };
        let width = native_width.unwrap_or_else(|| crate::model::metrics(dpi).text_width);
        let placement = Placement::at(self.hwnd, frame, bounds, width, font.line_px()?, cell)?;
        let r = placement.rect(placement.width, 1);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                &HSTRING::from(name.visible),
                WS_POPUP | WS_BORDER | WINDOW_STYLE(style as u32),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(self.hwnd),
                None,
                Some(GetModuleHandleW(None).map_err(error)?.into()),
                None,
            )
        }
        .map_err(error)?;
        let _editor = Editor { hwnd, owner: self };
        let composition = typing::EditComposition::attach(hwnd)?;
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0.0 as usize)),
                Some(LPARAM(1)),
            );
            SendMessageW(hwnd, EM_LIMITTEXT, Some(WPARAM(name.limit())), None);
            if cell.is_some() {
                // A one-pixel border + one-pixel inset matches the name mask.
                // Let EDIT scroll long names without moving the left edge.
                SendMessageW(
                    hwnd,
                    EM_SETMARGINS,
                    Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
                    Some(LPARAM(1 | (1 << 16))),
                );
            }
            let mut sizing = Sizing::new(hwnd, placement, &font)?;
            self.state.borrow_mut().canvas.editing = Some(target);
            self.redraw();
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetFocus(Some(hwnd));
            SendMessageW(
                hwnd,
                EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(name.selection as isize)),
            );
            if GetFocus() != hwnd {
                return Err("无法取得重命名焦点".into());
            }
            let mut repeated_enter = false;
            let mut fresh_input = false;
            if crate::session::isolated() {
                drive_check(self.hwnd, hwnd)?;
            }
            loop {
                if self.check_operation(revision).is_err() || !IsWindow(Some(hwnd)).as_bool() {
                    return Ok(None);
                }
                if GetFocus() != hwnd {
                    return read_name(hwnd, &name);
                }
                let mut msg = MSG::default();
                if !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() {
                    WaitMessage().map_err(error)?;
                    continue;
                }
                // Leave the first outside click in its original queue
                // position. Reposting would move it after a quick button-up.
                if msg.message == WM_QUIT {
                    return Ok(None);
                }
                if msg.hwnd != hwnd
                    // The IME candidate list may use another HWND on
                    // this queue. A click on it is still text input.
                    && (msg.hwnd == self.hwnd || !composition.state.active())
                    && matches!(
                        msg.message,
                        WM_LBUTTONDOWN
                            | WM_LBUTTONDBLCLK
                            | WM_RBUTTONDOWN
                            | WM_RBUTTONDBLCLK
                            | WM_NCLBUTTONDOWN
                            | WM_NCLBUTTONDBLCLK
                            | WM_NCRBUTTONDOWN
                            | WM_NCRBUTTONDBLCLK
                            | WM_MBUTTONDOWN
                            | WM_MBUTTONDBLCLK
                            | WM_XBUTTONDOWN
                            | WM_XBUTTONDBLCLK
                            | WM_NCMBUTTONDOWN
                            | WM_NCMBUTTONDBLCLK
                            | WM_NCXBUTTONDOWN
                            | WM_NCXBUTTONDBLCLK
                            | WM_POINTERDOWN
                    )
                {
                    composition.state.confirm_or_cancel(hwnd, VK_RETURN);
                    return read_name(hwnd, &name);
                }
                if !PeekMessageW(
                    &mut msg,
                    None,
                    0,
                    0,
                    PM_REMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE | PM_QS_PAINT,
                )
                .as_bool()
                {
                    continue;
                }
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    return Ok(None);
                }
                if crate::session::isolated()
                    && msg.hwnd == hwnd
                    && (matches!(msg.message, WM_PASTE | WM_CUT | WM_COPY | WM_CONTEXTMENU)
                        || (if msg.message == WM_CHAR {
                            msg.lParam.0 != crate::check::input::TEST_CHAR
                        } else {
                            (WM_KEYFIRST..=WM_KEYLAST).contains(&msg.message)
                                && msg.lParam.0 & !REPEAT != TEST_KEY
                        }))
                {
                    return Err("测试编辑框收到意外输入，已取消".into());
                }
                if msg.hwnd == hwnd && msg.message == WM_KEYDOWN {
                    let key = VIRTUAL_KEY(msg.wParam.0 as u16);
                    if msg.lParam.0 & REPEAT != 0
                        && (!fresh_input || matches!(key, VK_RETURN | VK_ESCAPE))
                    {
                        repeated_enter |= key == VK_RETURN;
                        continue;
                    }
                    fresh_input = true;
                    if crate::session::isolated() && !repeated_enter {
                        return Err("重命名未隔离前一菜单的按键重复".into());
                    }
                    if composition.state.confirm_or_cancel(hwnd, key) {
                        continue;
                    }
                    if crate::session::isolated() && matches!(key, VK_RETURN | VK_ESCAPE) {
                        crate::check::input::before_close(hwnd)?;
                        #[cfg(test)]
                        tests::before_close(self, hwnd)?;
                    }
                    if key == VK_A && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        continue;
                    }
                    match key {
                        VK_RETURN => return read_name(hwnd, &name),
                        VK_ESCAPE => return Ok(None),
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                if msg.hwnd == hwnd || msg.message == WM_TIMER {
                    sizing.update(hwnd)?;
                }
            }
        }
    }
}

const REPEAT: isize = 1 << 30;
const TEST_KEY: isize = 0x5153;

fn drive_check(owner: HWND, hwnd: HWND) -> AppResult<()> {
    #[cfg(test)]
    if tests::drive(owner, hwnd)? {
        return Ok(());
    }
    if crate::check::accessibility::editor(hwnd)? || crate::check::input::editor(hwnd)? {
        return Ok(());
    }
    unsafe {
        crate::check::operations::editor(hwnd);
        let (rename, path) = menu::probe::rename().ok_or("缺少重命名测试计划")?;
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).map_err(error)?;
        let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
        SendMessageW(
            hwnd,
            WM_PRINT,
            Some(WPARAM(dib.dc.0 as usize)),
            Some(LPARAM(
                (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
            )),
        );
        dib.image().save(&path)?;
        let key = if let Some(value) = rename.as_deref() {
            SetWindowTextW(hwnd, &HSTRING::from(value)).map_err(error)?;
            VK_RETURN
        } else {
            VK_ESCAPE
        };
        PostMessageW(
            Some(hwnd),
            WM_KEYDOWN,
            WPARAM(VK_RETURN.0 as usize),
            LPARAM(TEST_KEY | REPEAT),
        )
        .map_err(error)?;
        if rename.is_none()
            && let Some((down, l)) = menu::probe::outside_press()
        {
            PostMessageW(Some(owner), down, WPARAM(1), l).map_err(error)?;
            PostMessageW(Some(owner), WM_LBUTTONUP, WPARAM(0), l).map_err(error)?;
        } else {
            PostMessageW(
                Some(hwnd),
                WM_KEYDOWN,
                WPARAM(key.0 as usize),
                LPARAM(TEST_KEY),
            )
            .map_err(error)?;
        }
    }
    Ok(())
}

struct Editor<'a> {
    hwnd: HWND,
    owner: &'a Surface,
}

impl Drop for Editor<'_> {
    fn drop(&mut self) {
        self.owner.state.borrow_mut().canvas.editing = None;
        unsafe {
            let focus = GetFocus() == self.hwnd;
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            if focus && IsWindowVisible(self.owner.hwnd).as_bool() {
                let _ = SetFocus(Some(self.owner.hwnd));
            }
        }
        self.owner.redraw();
    }
}

//! Commit application commands only after the popup has been dismantled.
//! A rename is a second user decision, never an implicit undo of creation.
use super::*;
use crate::{
    menu::Action,
    operations::{Command, Outcome},
    pixels::Dib,
    text,
};
use std::path::Path;
use windows::Win32::UI::Controls::{EM_LIMITTEXT, EM_SETSEL};

impl Surface {
    pub(super) fn execute(&self, action: Action, root: &Bound, revision: u64) -> AppResult<()> {
        if crate::check::isolated() {
            crate::menu::probe::integration::commit(action, self.state.borrow().items.len());
        }
        match action {
            Action::File(cmd) => {
                let items = if matches!(
                    cmd,
                    Command::Paste | Command::PasteLink | Command::Undo | Command::Redo
                ) {
                    Vec::new()
                } else {
                    self.state.borrow().targets()
                };
                self.file_command(cmd, &items, root, revision)
            }
            Action::Refresh => self.rescan(true),
            Action::Settings => self.show_settings(revision),
            Action::ByName => self.arrange(LayoutAction::Sort(Sort::Name)),
            Action::ByType => self.arrange(LayoutAction::Sort(Sort::Type)),
            Action::Layout(action) => self.arrange(action),
            Action::New(kind) => {
                let created = kind.create(root)?;
                self.files.clear_history();
                {
                    let mut state = self.state.borrow_mut();
                    if !state.desktop.view().visible {
                        state.desktop.apply(LayoutAction::Visible)?;
                    }
                    state.desktop.clear_history();
                }
                self.check_operation(revision)?;
                self.rescan(true)?;
                self.check_operation(revision)?;
                created.validate()?;
                let frame = {
                    let mut s = self.state.borrow_mut();
                    let (id, _) = s
                        .items
                        .iter()
                        .enumerate()
                        .find(|(id, i)| {
                            i.source == created.source
                                && s.stamps[*id]
                                    .zip(created.version)
                                    .is_some_and(|(a, b)| a.same_file(&b))
                        })
                        .ok_or("已创建；当前视图尚未显示新项目，请刷新")?;
                    s.desktop.select_created(id)?;
                    s.desktop
                        .frames()
                        .into_iter()
                        .find(|f| f.id == id)
                        .ok_or("项目不可见")?
                };
                self.redraw();
                self.rename_item(&created, &frame, revision)
            }
        }
    }

    pub(super) fn refresh_cut(&self) {
        let staged = self.files.cut_items();
        let mut s = self.state.borrow_mut();
        let ids = s
            .items
            .iter()
            .enumerate()
            .filter_map(|(id, i)| {
                staged
                    .iter()
                    .any(|c| c.source == i.source && c.version == s.stamps[id])
                    .then_some(id)
            })
            .collect::<Vec<_>>();
        if s.canvas.cut != ids {
            s.canvas.cut = ids;
            drop(s);
            self.redraw();
        }
    }

    pub(super) fn file_command(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        revision: u64,
    ) -> AppResult<()> {
        self.check_operation(revision)?;
        let layout = match cmd {
            Command::Undo => Some(LayoutAction::Undo),
            Command::Redo => Some(LayoutAction::Redo),
            _ => None,
        };
        if let Some(action) = layout
            && self.state.borrow().desktop.can_apply(action)
        {
            return self.arrange(action);
        }
        if !self.files.available(cmd, items, dir) {
            self.refresh_cut();
            return Err("当前项目不支持此操作".into());
        }
        if cmd == Command::Rename {
            let [item] = items else {
                return Err("请只选择一个项目".into());
            };
            let frame = {
                let s = self.state.borrow();
                s.desktop
                    .frames()
                    .into_iter()
                    .find(|f| !f.ghost && s.items[f.id].source == item.source)
                    .ok_or("项目已改变")?
            };
            self.rename_item(item, &frame, revision)
        } else {
            self.dispatch_file(cmd, items, dir, None, revision)
        }
    }

    fn rename_item(
        &self,
        item: &Bound,
        frame: &crate::model::Frame,
        revision: u64,
    ) -> AppResult<()> {
        let parent = item.parent_directory()?;
        let name = Path::new(&item.source)
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("无效文件名")?;
        let directory = item.version.is_some_and(|v| v.is_directory());
        self.check_operation(revision)?;
        let Some(next) = self.edit(frame, name, directory, revision)? else {
            return Ok(());
        };
        if next == name {
            return Ok(());
        }
        self.dispatch_file(
            Command::Rename,
            std::slice::from_ref(item),
            &parent,
            Some(&next),
            revision,
        )
    }

    fn dispatch_file(
        &self,
        cmd: Command,
        items: &[Bound],
        dir: &Bound,
        rename: Option<&str>,
        revision: u64,
    ) -> AppResult<()> {
        self.check_operation(revision)?;
        if crate::check::isolated() {
            crate::check::operations::dispatched(cmd);
        }
        let result = self
            .files
            .execute(cmd, items, dir, rename, &|| self.check_operation(revision));
        self.finish_file(result, !matches!(cmd, Command::Copy | Command::Cut))
    }

    // A disk operation and the following reflow have distinct outcomes. Pass
    // the receipt through before a fatal scan retires the interactive surface.
    pub(super) fn finish_file(&self, result: AppResult<Outcome>, sync: bool) -> AppResult<()> {
        if sync
            && result
                .as_ref()
                .is_ok_and(|out| out.completed + out.uncertain > 0)
        {
            self.state.borrow_mut().desktop.clear_history();
        }
        self.refresh_cut();
        // Sync actual disk state even after partial or uncertain results.
        if sync && !self.closed.get() {
            self.rescan_after(true, result.as_ref().ok())?;
        }
        let outcome = result?;
        if outcome.failed != 0 || outcome.uncertain != 0 {
            return Err(format!("{}。", Self::file_summary(&outcome)));
        }
        if outcome.cancelled && outcome.completed != 0 {
            return Err(format!("已完成 {} 项，其余操作已取消。", outcome.completed));
        }
        Ok(())
    }

    pub(super) fn file_summary(outcome: &Outcome) -> String {
        let stopped = if outcome.cancelled {
            "操作已停止。"
        } else {
            ""
        };
        format!(
            "{stopped}已完成 {} 项，失败 {} 项，结果未确认 {} 项",
            outcome.completed, outcome.failed, outcome.uncertain
        )
    }

    fn edit(
        &self,
        frame: &crate::model::Frame,
        name: &str,
        directory: bool,
        revision: u64,
    ) -> AppResult<Option<String>> {
        let (bounds, dpi) = {
            let s = self.state.borrow();
            (
                s.canvas.bounds,
                s.desktop.screen(frame.id).physical_dpi.max(96),
            )
        };
        let mut pt = POINT {
            x: (frame.label.left + frame.label.right) / 2 - bounds.left,
            y: frame.label.top - bounds.top,
        };
        let font = text::Font::new(dpi)?;
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            ClientToScreen(self.hwnd, &mut pt).ok().map_err(error)?;
            GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut monitor)
                .ok()
                .map_err(error)?;
        }
        let work = monitor.rcWork;
        let w = (dpi as i32 * 2).min(work.right - work.left);
        let h = (font.line_px()? + 10).max(26).min(work.bottom - work.top);
        let x = (pt.x - w / 2).clamp(work.left, work.right - w);
        let y = (pt.y - 4).clamp(work.top, work.bottom - h);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("EDIT"),
                &HSTRING::from(name),
                WS_POPUP | WS_BORDER | WINDOW_STYLE((ES_CENTER | ES_AUTOHSCROLL) as u32),
                x,
                y,
                w,
                h,
                Some(self.hwnd),
                None,
                Some(GetModuleHandleW(None).map_err(error)?.into()),
                None,
            )
        }
        .map_err(error)?;
        let _edit = Editor {
            hwnd,
            owner: self.hwnd,
        };
        let composition = typing::EditComposition::attach(hwnd)?;
        let stem = if directory {
            name
        } else {
            Path::new(name)
                .file_stem()
                .and_then(|v| v.to_str())
                .unwrap_or(name)
        };
        unsafe {
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0.0 as usize)),
                Some(LPARAM(1)),
            );
            SendMessageW(hwnd, EM_LIMITTEXT, Some(WPARAM(255)), None);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetFocus(Some(hwnd));
            SendMessageW(
                hwnd,
                EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(stem.encode_utf16().count() as isize)),
            );
            if GetFocus() != hwnd {
                return Err("无法取得重命名焦点".into());
            }
            const REPEAT: isize = 1 << 30;
            const TEST_KEY: isize = 0x5153;
            let mut repeated_enter = false;
            let mut fresh_input = false;
            if crate::check::isolated()
                && !crate::check::accessibility::editor(hwnd)?
                && !crate::check::input::editor(hwnd)?
            {
                crate::check::operations::editor(hwnd);
                let (rename, path) = menu::probe::rename().ok_or("缺少重命名测试计划")?;
                let mut dib = Dib::new(w, h)?;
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
                    PostMessageW(Some(self.hwnd), down, WPARAM(1), l).map_err(error)?;
                    PostMessageW(Some(self.hwnd), WM_LBUTTONUP, WPARAM(0), l).map_err(error)?;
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
            loop {
                if GetFocus() != hwnd || self.check_operation(revision).is_err() {
                    return Ok(None);
                }
                let mut msg = MSG::default();
                if !PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() {
                    WaitMessage().map_err(error)?;
                    continue;
                }
                // Leave the first outside click in its original queue
                // position. Reposting would move it after a quick button-up.
                if msg.message == WM_QUIT
                    || (msg.hwnd != hwnd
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
                        ))
                {
                    return Ok(None);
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
                if crate::check::isolated()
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
                    if crate::check::isolated() && !repeated_enter {
                        return Err("重命名未隔离前一菜单的按键重复".into());
                    }
                    if composition.state.confirm_or_cancel(hwnd, key) {
                        continue;
                    }
                    if crate::check::isolated() && matches!(key, VK_RETURN | VK_ESCAPE) {
                        crate::check::input::before_close(hwnd)?;
                    }
                    if key == VK_A && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        continue;
                    }
                    match key {
                        VK_RETURN => {
                            let mut buf = [0u16; 256];
                            let n = GetWindowTextW(hwnd, &mut buf);
                            return String::from_utf16(&buf[..n as usize])
                                .map(Some)
                                .map_err(|e| e.to_string());
                        }
                        VK_ESCAPE => return Ok(None),
                        _ => {}
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

struct Editor {
    hwnd: HWND,
    owner: HWND,
}
impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            let focus = GetFocus() == self.hwnd;
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            if focus && IsWindowVisible(self.owner).as_bool() {
                let _ = SetFocus(Some(self.owner));
            }
        }
    }
}

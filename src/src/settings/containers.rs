//! One transactional editor for both presentations. Native controls own
//! keyboard, accessibility and IME. The outer surface alone persists a draft
//! or restores the original after cancellation, owner loss or a failed preview.
use crate::{
    AppResult,
    shelf::{Edge, Header, Layout, Material, Panel, PanelId, Style, Workspace},
    shell::error,
    text::Font,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_CENTERIMAGE},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, w},
};

mod form;
mod paint;
#[cfg(test)]
mod tests;
mod values;
use form::*;
use paint::Look;

// TBM_GETPOS is WM_USER in commctrl.h and omitted by windows-rs.
const GET_POS: u32 = WM_USER;

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}
fn invalidate(hwnd: HWND) {
    if !hwnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}
fn read(hwnd: HWND) -> String {
    let mut text = [0_u16; 260];
    let n = unsafe { GetWindowTextW(hwnd, &mut text) };
    String::from_utf16_lossy(&text[..n as usize])
}
fn write(hwnd: HWND, text: &str) -> AppResult<()> {
    unsafe { SetWindowTextW(hwnd, &HSTRING::from(text)) }.map_err(error)
}

pub(crate) fn edit(
    owner: HWND,
    at: POINT,
    workspace: &Workspace,
    panel: PanelId,
    preview: &mut dyn FnMut(&Workspace) -> AppResult<()>,
) -> AppResult<Option<Workspace>> {
    let mut screens = vec![];
    if !crate::check::isolated() {
        for (i, m) in crate::screens::Layout::physical()?
            .monitors
            .into_iter()
            .enumerate()
        {
            let r = m.work;
            let label = if i == 0 {
                "主显示器".to_string()
            } else {
                format!("显示器 {}", i + 1)
            };
            screens.push((
                m.id,
                format!("{label}    {} × {}", r.right - r.left, r.bottom - r.top),
            ));
        }
    }
    Dialog::open(
        owner,
        Position::monitor(at, None)?,
        workspace,
        panel,
        screens,
    )?
    .run(owner, preview)
}

struct Dialog {
    hwnd: HWND,
    panel: PanelId,
    screens: Vec<(String, String)>,
    draft: RefCell<Rc<Workspace>>,
    page: Cell<i32>,
    look: RefCell<Look>,
    syncing: Cell<bool>,
    issues: RefCell<BTreeMap<i32, String>>,
    dirty: Cell<bool>,
    answer: Cell<Option<bool>>,
    failure: RefCell<Option<String>>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (self as *const Self) as isize {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

impl Dialog {
    fn open(
        owner: HWND,
        pos: Position,
        workspace: &Workspace,
        panel: PanelId,
        screens: Vec<(String, String)>,
    ) -> AppResult<Box<Self>> {
        workspace.panel(panel).ok_or("找不到收纳盒")?;
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
            })
            .ok()
            .map_err(error)?;
        }
        let look = Look::new(pos.scale)?;
        let hwnd = pos.create(owner)?;
        let d = Box::new(Self {
            hwnd,
            panel,
            screens,
            draft: RefCell::new(Rc::new(workspace.clone())),
            page: Cell::new(PAGE),
            look: RefCell::new(look),
            syncing: Cell::new(false),
            issues: RefCell::default(),
            dirty: Cell::new(false),
            answer: Cell::default(),
            failure: RefCell::default(),
        });
        // The Box is stable for all synchronous callbacks through WM_NCDESTROY.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*d as *const Self) as isize);
        }
        for widget in &d.look.borrow().widgets {
            d.add(*widget)?;
        }
        d.arrange(pos.scale.dpi)?;
        d.sync()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            if !crate::check::isolated() {
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = SetFocus(Some(d.child(PAGE)));
            let _ = UpdateWindow(hwnd);
        }
        Ok(d)
    }

    fn child(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(self.hwnd), id) }.unwrap_or_default()
    }

    fn widget(&self, id: i32) -> Option<Widget> {
        self.look
            .borrow()
            .widgets
            .iter()
            .find(|c| c.id == id)
            .copied()
    }

    fn current(&self) -> Rc<Workspace> {
        Rc::clone(&self.draft.borrow())
    }

    fn add(&self, c: Widget) -> AppResult<()> {
        let stop = WS_GROUP | WS_TABSTOP;
        let id = c.id;
        let (class, style) = match c.kind {
            Kind::Text => (WC_STATIC, WINDOW_STYLE(SS_CENTERIMAGE.0)),
            Kind::Track(..) => (
                TRACKBAR_CLASSW,
                stop | WINDOW_STYLE(TBS_NOTICKS | TBS_FIXEDLENGTH),
            ),
            Kind::Edit | Kind::Number(..) => {
                let align = if id == NAME { 0 } else { ES_CENTER };
                (
                    WC_EDIT,
                    stop | WINDOW_STYLE((ES_AUTOHSCROLL | align) as u32),
                )
            }
            Kind::Screen => (
                WC_COMBOBOX,
                stop | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            ),
            Kind::Tab | Kind::Radio => {
                let group = if matches!(id, PAGE | MODE | EDGE | THEME | MATERIAL | HEADER) {
                    stop
                } else {
                    WINDOW_STYLE(0)
                };
                (
                    WC_BUTTON,
                    group | WINDOW_STYLE((BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32),
                )
            }
            Kind::Switch => (
                WC_BUTTON,
                stop | WINDOW_STYLE((BS_AUTOCHECKBOX | BS_PUSHLIKE) as _),
            ),
            _ if id == SAVE => (WC_BUTTON, stop | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32)),
            _ => (WC_BUTTON, stop),
        };
        let title = if matches!(c.kind, Kind::Edit | Kind::Number(..) | Kind::Screen) {
            ""
        } else {
            c.label
        };
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(title),
                WS_CHILD | style,
                0,
                0,
                0,
                0,
                Some(self.hwnd),
                Some(HMENU(id as _)),
                Some(GetModuleHandleW(None).map_err(error)?.into()),
                None,
            )
        }
        .map_err(error)?;
        match c.kind {
            Kind::Edit | Kind::Number(..) => {
                send(h, EM_SETLIMITTEXT, if id == NAME { 256 } else { 24 }, 0);
            }
            Kind::Track(lo, hi) => {
                send(h, TBM_SETRANGEMIN, 0, lo as _);
                send(h, TBM_SETRANGEMAX, 0, hi as _);
                send(h, TBM_SETPAGESIZE, 0, ((hi - lo) / 10).max(1) as _);
            }
            Kind::Screen => {
                for (_, label) in &self.screens {
                    let title = HSTRING::from(label);
                    if send(h, CB_ADDSTRING, 0, title.as_ptr() as isize) < 0 {
                        return Err("无法加载显示器列表".into());
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn arrange(&self, dpi: i32) -> AppResult<()> {
        // The actual nonclient frame can differ from the requested metrics
        // (notably across monitor transitions). Fit to the real client.
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let next = Metrics::fit(dpi, client.right, client.bottom);
        let current = self.look.borrow().scale;
        let _previous = if current != next {
            Some(self.look.replace(Look::new(next)?))
        } else {
            None
        };
        let look = self.look.borrow();
        for c in &look.widgets {
            let h = self.child(c.id);
            let r = c.area;
            let mut height = r.bottom - r.top;
            send(h, WM_SETFONT, look.font.0.0 as _, 0);
            if c.kind == Kind::Screen {
                send(h, CB_SETITEMHEIGHT, usize::MAX, (height - 6) as _);
                height = look.scale.px(240);
            }
            if matches!(c.kind, Kind::Track(..)) {
                send(h, TBM_SETTHUMBLENGTH, look.scale.px(20) as _, 0);
            }
            unsafe {
                SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
                .map_err(error)?;
                if c.kind == Kind::Screen {
                    let mut actual = RECT::default();
                    GetWindowRect(h, &mut actual).map_err(error)?;
                    let top = (r.top + r.bottom - (actual.bottom - actual.top)) / 2;
                    SetWindowPos(
                        h,
                        None,
                        r.left,
                        top,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE,
                    )
                    .map_err(error)?;
                }
            }
        }
        invalidate(self.hwnd);
        Ok(())
    }

    fn sync(&self) -> AppResult<()> {
        self.syncing.set(true);
        let ws = self.current();
        let p = ws.panel(self.panel).ok_or("找不到收纳盒")?;
        let page = self.page.get();
        let valid = self.issues.borrow().is_empty();
        let screen = self
            .screens
            .iter()
            .position(|(id, _)| id == &p.placement.screen);
        let screen_count = self.screens.len() + usize::from(screen.is_none());
        for &c in &self.look.borrow().widgets {
            let h = self.child(c.id);
            let visible = c.visible(page) && (c.id != RESET || valid);
            if visible {
                let enabled = c.enabled(p, screen_count) && (c.id != SAVE || valid);
                unsafe {
                    // Draw a muted label rather than the native embossed
                    // disabled text, which is unreadable on graphite.
                    let _ = EnableWindow(h, enabled || c.kind == Kind::Text);
                }
                match c.kind {
                    Kind::Tab | Kind::Switch | Kind::Radio => {
                        send(h, BM_SETCHECK, usize::from(c.checked(page, p)), 0);
                    }
                    Kind::Screen => {
                        let count = self.screens.len();
                        if send(h, CB_GETCOUNT, 0, 0) > count as isize {
                            send(h, CB_DELETESTRING, count, 0);
                        }
                        let index = screen.unwrap_or_else(|| {
                            send(h, CB_ADDSTRING, 0, w!("原显示器（未连接）").0 as _);
                            count
                        });
                        send(h, CB_SETCURSEL, index, 0);
                    }
                    Kind::Track(..) => {
                        send(h, TBM_SETPOS, 1, c.number(p) as _);
                    }
                    Kind::Edit | Kind::Number(..) if valid => {
                        let text = c.text(p);
                        if read(h) != text {
                            write(h, &text)?;
                        }
                    }
                    _ => {}
                }
                invalidate(h);
            }
            unsafe {
                let _ = ShowWindow(h, if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
        self.syncing.set(false);
        invalidate(self.hwnd);
        Ok(())
    }

    fn wake(&self) {
        // GetMessage may synchronously dispatch a cross-window SendMessage.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    fn changed(&self) {
        if !self.dirty.replace(true) {
            self.wake();
        }
    }

    fn input(&self, c: Widget) -> AppResult<()> {
        let text = read(self.child(c.id));
        let result = c.input(
            Rc::make_mut(&mut self.draft.borrow_mut()),
            self.panel,
            &text,
        );
        let valid = self.issues.borrow().is_empty();
        match result {
            Ok(()) => {
                self.issues.borrow_mut().remove(&c.id);
                let ws = self.current();
                let p = ws.panel(self.panel).ok_or("找不到收纳盒")?;
                if matches!(c.kind, Kind::Number(..)) && !matches!(c.id, WIDTH..=Y) {
                    let h = self.child(c.id + TRACK);
                    let v = c.number(p);
                    if send(h, GET_POS, 0, 0) != v as isize {
                        send(h, TBM_SETPOS, 1, v as _);
                    }
                } else if matches!(c.id, TINT | ACCENT) {
                    for i in 1..=6 {
                        invalidate(self.child(c.id + i));
                    }
                }
                self.changed();
            }
            Err(e) => {
                self.issues.borrow_mut().insert(c.id, e);
            }
        }
        if valid != self.issues.borrow().is_empty() {
            unsafe {
                let _ = ShowWindow(self.child(RESET), if valid { SW_HIDE } else { SW_SHOWNA });
                let _ = EnableWindow(self.child(SAVE), !valid);
            }
            invalidate(self.child(SAVE));
        }
        invalidate(self.hwnd);
        Ok(())
    }

    fn command(&self, id: i32, code: u32) -> AppResult<()> {
        if self.syncing.get() || self.answer.get().is_some() {
            return Ok(());
        }
        let Some(c) = self.widget(id).filter(|c| c.visible(self.page.get())) else {
            return Ok(());
        };
        if id != SAVE && !unsafe { IsWindowEnabled(self.child(id)) }.as_bool() {
            return Ok(());
        }
        match (c.kind, code) {
            (Kind::Edit | Kind::Number(..), EN_CHANGE) => return self.input(c),
            (Kind::Edit | Kind::Number(..), EN_KILLFOCUS | EN_SETFOCUS) => {
                invalidate(self.hwnd);
                return Ok(());
            }
            (Kind::Screen, CBN_SELENDOK) => {}
            (Kind::Screen, CBN_SELCHANGE)
                if send(self.child(SCREEN), CB_GETDROPPEDSTATE, 0, 0) == 0 => {}
            (Kind::Edit | Kind::Number(..) | Kind::Screen | Kind::Text | Kind::Track(..), _) => {
                return Ok(());
            }
            (_, BN_CLICKED) => {}
            _ => return Ok(()),
        }
        if id == CANCEL {
            self.finish(false);
            return Ok(());
        }
        if let Kind::Color(target, color) = c.kind {
            return write(self.child(target), &format!("#{color:06X}"));
        }
        let issue = self.issues.borrow().keys().next().copied();
        if let Some(bad) = issue {
            self.sync()?;
            let h = self.child(bad);
            unsafe {
                let _ = SetFocus(Some(h));
            }
            send(h, EM_SETSEL, 0, -1);
            return Ok(());
        }
        if id == SAVE {
            self.finish(true);
            return Ok(());
        }
        if c.kind == Kind::Tab {
            self.page.set(id);
            return self.sync();
        }
        if c.kind == Kind::Screen {
            let i = send(self.child(id), CB_GETCURSEL, 0, 0) as usize;
            let Some((screen, _)) = self.screens.get(i) else {
                return Ok(());
            };
            let mut ws = self.draft.borrow_mut();
            let mut place = ws
                .panel(self.panel)
                .ok_or("找不到收纳盒")?
                .placement
                .clone();
            if place.screen == *screen {
                return Ok(());
            }
            place.screen.clone_from(screen);
            Rc::make_mut(&mut ws).place(self.panel, place)?;
        } else {
            c.press(Rc::make_mut(&mut self.draft.borrow_mut()), self.panel)?;
        }
        self.sync()?;
        self.changed();
        Ok(())
    }

    fn key(&self, msg: &MSG) -> AppResult<bool> {
        let key = VIRTUAL_KEY(msg.wParam.0 as _);
        if send(self.child(SCREEN), CB_GETDROPPEDSTATE, 0, 0) != 0 {
            return Ok(false);
        }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let id = unsafe { GetDlgCtrlID(msg.hwnd) };
        let kind = self.widget(id).map(|c| c.kind);
        match key {
            VK_ESCAPE => self.finish(false),
            VK_RETURN
                if matches!(
                    kind,
                    Some(Kind::Edit | Kind::Number(..) | Kind::Screen | Kind::Track(..))
                ) =>
            {
                self.command(SAVE, BN_CLICKED)?
            }
            VK_TAB if ctrl => {
                let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let page = PAGE
                    + (self.page.get() - PAGE + if reverse { -1 } else { 1 })
                        .rem_euclid(PAGES.len() as i32);
                self.command(page, BN_CLICKED)?;
                if self.page.get() == page {
                    unsafe {
                        let _ = SetFocus(Some(self.child(page)));
                    }
                }
            }
            VK_A if ctrl && matches!(kind, Some(Kind::Edit | Kind::Number(..))) => {
                send(msg.hwnd, EM_SETSEL, 0, -1);
            }
            VK_UP | VK_DOWN if let Some(Kind::Number(lo, hi)) = kind => {
                if let Ok(v) = read(msg.hwnd).trim().parse::<i32>() {
                    let v = v
                        .saturating_add(if key == VK_UP { 1 } else { -1 })
                        .clamp(lo, hi);
                    write(msg.hwnd, &v.to_string())?;
                    send(msg.hwnd, EM_SETSEL, 0, -1);
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn finish(&self, save: bool) {
        if self.answer.get().is_none() {
            self.answer.set(Some(save));
            self.wake();
        }
    }

    fn failed(&self, e: String) {
        self.failure.replace(Some(e));
        self.finish(false);
    }

    fn run(
        &self,
        owner: HWND,
        preview: &mut dyn FnMut(&Workspace) -> AppResult<()>,
    ) -> AppResult<Option<Workspace>> {
        let mut msg = MSG::default();
        loop {
            if let Some(e) = self.failure.take() {
                return Err(e);
            }
            if self.answer.get() == Some(false) || !unsafe { IsWindow(Some(owner)) }.as_bool() {
                return Ok(None);
            }
            // Never call into the surface from a control's window procedure.
            // Rc snapshots also keep reentrant host messages off the active borrow.
            if self.dirty.take() {
                preview(&self.current()).map_err(|e| format!("无法预览收纳盒：{e}"))?;
                continue;
            }
            if self.answer.get() == Some(true) {
                return Ok(Some(Rc::unwrap_or_clone(self.draft.take())));
            }
            unsafe {
                // Keep the tray, owner recovery, OLE and animation timers responsive.
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(error(windows::core::Error::from_thread())),
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        return Ok(None);
                    }
                    _ => {}
                }
                if (msg.hwnd == self.hwnd || IsChild(self.hwnd, msg.hwnd).as_bool())
                    && ((msg.message == WM_KEYDOWN && self.key(&msg)?)
                        || IsDialogMessageW(self.hwnd, &msg).as_bool())
                {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn dpi_changed(&self, dpi: u32, r: RECT) -> AppResult<()> {
        let pos = Position::monitor(POINT::default(), Some((dpi, r)))?;
        let r = pos.window;
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .map_err(error)?;
        }
        self.arrange(pos.scale.dpi)
    }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog;
        if let Some(d) = ptr.as_ref() {
            match msg {
                WM_CLOSE => {
                    d.finish(false);
                    return LRESULT(0);
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    d.finish(false);
                }
                WM_COMMAND => {
                    if let Err(e) = d.command((w.0 & 0xffff) as i32, (w.0 >> 16) as u32) {
                        d.failed(e);
                    }
                    return LRESULT(0);
                }
                WM_HSCROLL if l.0 != 0 && !d.syncing.get() => {
                    let h = HWND(l.0 as _);
                    let id = GetDlgCtrlID(h);
                    if matches!(d.widget(id).map(|c| c.kind), Some(Kind::Track(..))) {
                        let edit = d.child(id - TRACK);
                        let n = send(h, GET_POS, 0, 0).to_string();
                        if read(edit) != n
                            && let Err(e) = write(edit, &n)
                        {
                            d.failed(e);
                        }
                    }
                    return LRESULT(0);
                }
                WM_DPICHANGED if l.0 != 0 => {
                    if let Err(e) = d.dpi_changed((w.0 & 0xffff) as u32, *(l.0 as *const RECT)) {
                        d.failed(e);
                    }
                    return LRESULT(0);
                }
                WM_NOTIFY if l.0 != 0 && (*(l.0 as *const NMHDR)).code == NM_CUSTOMDRAW => {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT && d.custom(draw) {
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                    if let Some(brush) = d.control_color(HDC(w.0 as _), HWND(l.0 as _)) {
                        return LRESULT(brush.0 as isize);
                    }
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_PAINT | WM_PRINTCLIENT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = if msg == WM_PAINT {
                        BeginPaint(hwnd, &mut ps)
                    } else {
                        HDC(w.0 as _)
                    };
                    d.background(dc);
                    if msg == WM_PAINT {
                        let _ = EndPaint(hwnd, &ps);
                    }
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

//! One transactional editor for both presentations. Native controls own
//! keyboard, accessibility and IME. The outer surface alone persists a draft
//! or restores the original after cancellation, owner loss or a failed preview.
use crate::{
    AppResult,
    settings::{Design, frame, theme},
    shelf::{
        Layout, Material, PanelId, Style, Workspace,
        edit::NumberField,
        form::{Field, Form, Kind, Metrics, Widget, adjacent_page, ids::*},
    },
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

use desktop_settings::icons::{Scope as IconScope, Shape as IconShape, Styles as IconStyles};
mod form;
mod live;
mod paint;
mod palette;
mod preview;
#[cfg(test)]
mod tests;
#[cfg(test)]
use crate::shelf::Edge;
use form::{Position, native};
use paint::Look;
use theme::rect;

// TBM_GETPOS is WM_USER in commctrl.h and omitted by windows-rs.
const GET_POS: u32 = WM_USER;

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

fn page_step(field: NumberField) -> i32 {
    let (lo, hi) = field.limits();
    ((hi - lo) / 10).max(1)
}

fn configure_track(hwnd: HWND, field: NumberField) {
    let (lo, hi) = field.limits();
    send(hwnd, TBM_SETRANGEMIN, 0, lo as _);
    send(hwnd, TBM_SETRANGEMAX, 0, hi as _);
    send(hwnd, TBM_SETPAGESIZE, 0, page_step(field) as _);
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
    design: Design,
    icons: &mut IconStyles,
    preview: &mut dyn FnMut(&Workspace) -> AppResult<()>,
) -> AppResult<Option<Workspace>> {
    let mut screens = vec![];
    if !crate::session::isolated() {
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
        Position::monitor(design, at, None)?,
        workspace,
        panel,
        screens,
    )?
    .run_with_icons(owner, icons, preview)
}

/// The motion preview has a single virtual screen, not the physical
/// monitor list. Reuse the real editing and validation session.
pub(crate) fn edit_preview(
    owner: HWND,
    at: POINT,
    workspace: &Workspace,
    panel: PanelId,
    design: Design,
    icons: &mut IconStyles,
    preview: &mut dyn FnMut(&Workspace) -> AppResult<()>,
) -> AppResult<Option<Workspace>> {
    Dialog::open(
        owner,
        Position::monitor(design, at, None)?,
        workspace,
        panel,
        vec![("stage".into(), "预览窗口".into())],
    )?
    .run_with_icons(owner, icons, preview)
}

struct Dialog {
    hwnd: HWND,
    inactive: HWND,
    caption: frame::CaptionDrag,
    panel: PanelId,
    screens: Vec<(String, String)>,
    draft: RefCell<Rc<Workspace>>,
    crop: Cell<Option<desktop_settings::icons::Crop>>,
    parent_crop: Cell<desktop_settings::icons::Crop>,
    shape: Cell<Option<IconShape>>,
    inherited: Cell<IconShape>,
    icon_style: Cell<desktop_settings::icons::Style>,
    page: Cell<i32>,
    look: RefCell<Look>,
    motion: theme::Controls,
    animate: Cell<bool>,
    live: RefCell<live::Preview>,
    over_sample: Cell<bool>,
    zero_duration: Cell<bool>,
    palette: palette::Quick,
    syncing: Cell<bool>,
    issues: RefCell<BTreeMap<i32, String>>,
    dirty: Cell<bool>,
    pending_track: Cell<bool>,
    answer: Cell<Option<bool>>,
    failure: RefCell<Option<String>>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.caption.stop(self.hwnd);
        self.motion.stop();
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
        // SW_HIDE alone leaves every page in the moving HWND tree. At high
        // refresh rates those position updates can queue seconds of DWM work.
        // An owned (not child) window keeps inactive controls and their native
        // state alive, but never moves with the dialog. DestroyWindow(hwnd)
        // also destroys this popup and every control still parked in it.
        let inactive = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                WC_STATIC,
                None,
                WS_POPUP,
                pos.window.left,
                pos.window.top,
                1,
                1,
                Some(hwnd),
                None,
                None,
                None,
            )
            .inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })
            .map_err(error)?
        };
        let d = Box::new(Self {
            hwnd,
            inactive,
            caption: frame::CaptionDrag::default(),
            panel,
            screens,
            draft: RefCell::new(Rc::new(workspace.clone())),
            crop: Default::default(),
            parent_crop: Default::default(),
            shape: Default::default(),
            inherited: Default::default(),
            icon_style: Default::default(),
            page: Cell::new(PAGE),
            motion: theme::Controls::new(hwnd, look.contrast),
            animate: Cell::new(crate::animation::motion_enabled()),
            live: RefCell::default(),
            over_sample: Cell::default(),
            zero_duration: Cell::default(),
            palette: palette::Quick::new(pos.scale.design),
            look: RefCell::new(look),
            syncing: Cell::new(false),
            issues: RefCell::default(),
            dirty: Cell::new(false),
            pending_track: Cell::new(false),
            answer: Cell::default(),
            failure: RefCell::default(),
        });
        // The Box is stable for all synchronous callbacks through WM_NCDESTROY.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*d as *const Self) as isize);
        }
        for widget in d.look.borrow().form.widgets() {
            d.add(*widget)?;
        }
        d.arrange(pos.scale.dpi)?;
        d.sync()?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            if !crate::session::isolated() {
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = SetFocus(Some(d.child(PAGE)));
            let _ = UpdateWindow(hwnd);
        }
        Ok(d)
    }

    fn child(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(self.hwnd), id).or_else(|_| GetDlgItem(Some(self.inactive), id)) }
            .unwrap_or_default()
    }

    fn widget(&self, id: i32) -> Option<Widget> {
        self.look.borrow().form.widget(id)
    }

    fn current(&self) -> Rc<Workspace> {
        Rc::clone(&self.draft.borrow())
    }

    fn add(&self, c: Widget) -> AppResult<()> {
        if c.kind == Kind::Quick {
            return self.install_palette(c.label);
        }
        let stop = WS_GROUP | WS_TABSTOP;
        let id = c.id;
        let (class, style) = match c.kind {
            Kind::Text { .. } => (WC_STATIC, WINDOW_STYLE(SS_CENTERIMAGE.0)),
            Kind::Track { .. } => (
                TRACKBAR_CLASSW,
                stop | WINDOW_STYLE(TBS_NOTICKS | TBS_FIXEDLENGTH),
            ),
            Kind::Edit(field) => {
                let align = if field == Field::Name { 0 } else { ES_CENTER };
                (
                    WC_EDIT,
                    stop | WINDOW_STYLE((ES_AUTOHSCROLL | align) as u32),
                )
            }
            Kind::Screen => (
                WC_COMBOBOX,
                stop | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            ),
            Kind::Tab | Kind::Shape | Kind::Radio { .. } => {
                let group = if c.kind.group().is_some_and(|ids| *ids.start() == id) {
                    stop
                } else {
                    WINDOW_STYLE(0)
                };
                (
                    WC_BUTTON,
                    group | WINDOW_STYLE((BS_AUTORADIOBUTTON | BS_PUSHLIKE) as u32),
                )
            }
            Kind::Switch(_) => (
                WC_BUTTON,
                stop | WINDOW_STYLE((BS_AUTOCHECKBOX | BS_PUSHLIKE) as _),
            ),
            Kind::Save => (WC_BUTTON, stop | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32)),
            _ => (WC_BUTTON, stop),
        };
        let title = if matches!(c.kind, Kind::Edit(_) | Kind::Screen) {
            ""
        } else {
            c.label
        };
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(title),
                WS_CHILD | WS_CLIPSIBLINGS | style,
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
            Kind::Edit(field) => {
                send(
                    h,
                    EM_SETLIMITTEXT,
                    if field == Field::Name { 256 } else { 24 },
                    0,
                );
            }
            Kind::Track { field, .. } => {
                theme::style_track(h)?;
                configure_track(h, field)
            }
            Kind::Screen => {
                theme::style_combo(h);
                for (_, label) in &self.screens {
                    let title = HSTRING::from(label);
                    if send(h, CB_ADDSTRING, 0, title.as_ptr() as isize) < 0 {
                        return Err("无法加载显示器列表".into());
                    }
                }
            }
            _ => {}
        }
        // EDIT and TRACKBAR can cache their notification target at creation.
        // Always create on the dialog, then park the initially inactive pages.
        if !c.visible(self.page.get()) {
            unsafe { SetParent(h, Some(self.inactive)) }.map_err(error)?;
        }
        Ok(())
    }

    fn arrange(&self, dpi: i32) -> AppResult<()> {
        // Keep parked controls at the same native DPI, without tracking moves
        // within a display. All pages share this layout and these fonts.
        unsafe {
            if GetDpiForWindow(self.inactive) != GetDpiForWindow(self.hwnd) {
                let mut r = RECT::default();
                GetWindowRect(self.hwnd, &mut r).map_err(error)?;
                SetWindowPos(
                    self.inactive,
                    None,
                    r.left + (r.right - r.left) / 2,
                    r.top + (r.bottom - r.top) / 2,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                )
                .map_err(error)?;
            }
        }
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let current = self.look.borrow().scale;
        let next = Metrics::fit(
            current.design,
            dpi,
            client.right,
            client.bottom,
            frame::HEADER,
        );
        self.motion.set_design(next.design);
        let _previous = if current != next {
            Some(self.look.replace(Look::new(next)?))
        } else {
            None
        };
        let look = self.look.borrow();
        for c in look.form.widgets() {
            if c.kind == Kind::Quick {
                self.collapse_palette()?;
                continue;
            }
            let h = self.child(c.id);
            let r = c.area;
            let mut height = r.bottom - r.top;
            send(h, WM_SETFONT, look.font.0.0 as _, 0);
            if c.kind == Kind::Screen {
                height = look.scale.px(240);
            }
            if matches!(c.kind, Kind::Track { .. }) {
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
                    send(
                        h,
                        CB_SETITEMHEIGHT,
                        usize::MAX,
                        (r.bottom - r.top - 6).max(1) as _,
                    );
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
        frame::arrange(self.hwnd, next.dpi)?;
        self.select();
        self.sync_sample()?;
        invalidate(self.hwnd);
        Ok(())
    }

    fn is_checked(&self, c: Widget, page: i32, p: &crate::shelf::Panel) -> bool {
        if c.kind == Kind::Shape {
            return c.id == ICON_SHAPE + self.shape.get().map_or(0, |s| s as i32 + 1);
        }
        c.checked(page, p)
    }
    fn select(&self) {
        let ws = self.current();
        let Some(p) = ws.panel(self.panel) else {
            return;
        };
        let page = self.page.get();
        let look = self.look.borrow();
        for &c in look.form.widgets() {
            if !c.visible(page) {
                continue;
            }
            if matches!(c.kind, Kind::Switch(_)) {
                self.motion.toggle(c.id, self.is_checked(c, page, p), true);
            } else if let Some(ids) = c.kind.group()
                && self.is_checked(c, page, p)
            {
                let enabled = unsafe { IsWindowEnabled(self.child(c.id)) }.as_bool();
                if c.kind == Kind::Tab && look.scale.side() {
                    self.motion.select_side(ids, native(c.area), enabled);
                } else {
                    self.motion.select(ids, native(c.area), enabled);
                }
            }
        }
    }

    fn duration(&self, ms: i32) {
        let zero = ms == 0;
        if self.zero_duration.replace(zero) != zero {
            self.motion.preferences(zero || self.look.borrow().contrast);
        }
    }

    fn mount_page(&self, page: i32) -> AppResult<()> {
        let old = self.page.get();
        if old == page {
            return Ok(());
        }
        let look = self.look.borrow();
        unsafe {
            let focus = GetFocus();
            for c in look.form.widgets().iter().filter(|c| c.page == old) {
                let h = self.child(c.id);
                if h == focus {
                    let _ = SetFocus(Some(self.child(page)));
                }
                let _ = ShowWindow(h, SW_HIDE);
                SetParent(h, Some(self.inactive)).map_err(error)?;
            }
            // SetParent puts controls at the front. Restore form order between
            // the page tabs and footer for Tab, radio groups and accessibility.
            let mut after = self.child(LAST_PAGE);
            for c in look.form.widgets().iter().filter(|c| c.page == page) {
                let h = self.child(c.id);
                SetParent(h, Some(self.hwnd)).map_err(error)?;
                SetWindowPos(
                    h,
                    Some(after),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
                .map_err(error)?;
                after = h;
            }
        }
        self.page.set(page);
        Ok(())
    }

    fn sync(&self) -> AppResult<()> {
        self.sync_page(self.page.get())
    }

    fn sync_page(&self, page: i32) -> AppResult<()> {
        self.syncing.set(true);
        self.mount_page(page)?;
        let ws = self.current();
        let p = ws.panel(self.panel).ok_or("找不到收纳盒")?;
        let title = if p.style.layout == Layout::Dock {
            "Dock 设置"
        } else {
            "收纳盒设置"
        };
        if read(self.hwnd) != title {
            write(self.hwnd, title)?;
        }
        invalidate(self.child(frame::CLOSE));
        self.duration(p.style.duration_ms);
        let valid = self.issues.borrow().is_empty();
        let screen = self
            .screens
            .iter()
            .position(|(id, _)| id == &p.placement.screen);
        let screen_count = self.screens.len() + usize::from(screen.is_none());
        for &c in self
            .look
            .borrow()
            .form
            .widgets()
            .iter()
            .filter(|c| c.visible(page))
        {
            let h = self.child(c.id);
            let visible = !matches!(c.kind, Kind::Reset | Kind::Quick) || valid;
            if visible {
                let enabled = c.enabled(p, screen_count)
                    && (c.kind != Kind::Save || valid)
                    && (c.kind != Kind::Adjust
                        || self.shape.get().unwrap_or(self.inherited.get()) != IconShape::Original);
                unsafe {
                    // Draw a muted label rather than the native embossed
                    // disabled text, which is unreadable on graphite.
                    let _ = EnableWindow(h, enabled || matches!(c.kind, Kind::Text { .. }));
                }
                match c.kind {
                    Kind::Text {
                        target: WIDTH | HEIGHT,
                    } => {
                        let title = c.caption(p);
                        if read(h) != title {
                            write(h, title)?;
                        }
                    }
                    Kind::Tab | Kind::Switch(_) | Kind::Shape | Kind::Radio { .. } => {
                        send(h, BM_SETCHECK, usize::from(self.is_checked(c, page, p)), 0);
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
                    Kind::Track { field, .. } => {
                        send(h, TBM_SETPOS, 1, field.get(p) as _);
                    }
                    Kind::Edit(_) if valid => {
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
        self.select();
        self.syncing.set(false);
        self.sync_sample()?;
        invalidate(self.hwnd);
        Ok(())
    }

    fn wake(&self) {
        // GetMessage may synchronously dispatch a cross-window SendMessage.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    // Keep input, values and validation synchronous. Reproject the sample
    // and notify the desktop at most once per frame during native capture.
    fn track_changed(&self, track: HWND) -> AppResult<()> {
        if (unsafe { GetCapture() } == track || self.palette.tracking_rail())
            && (self.pending_track.get() || self.motion.request())
        {
            self.pending_track.set(true);
            return Ok(());
        }
        self.pending_track.set(false);
        self.sync_sample()?;
        self.changed();
        Ok(())
    }
    fn flush_track(&self) -> AppResult<()> {
        if self.pending_track.take() {
            self.sync_sample()?;
            self.changed();
        }
        Ok(())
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
                if c.kind == Kind::Edit(Field::Number(NumberField::DurationMs)) {
                    self.duration(p.style.duration_ms);
                }
                if let Some((track, field)) = c.track() {
                    if field == NumberField::Transparency && self.palette.lifted() {
                        invalidate(self.child(QUICK));
                    }
                    let h = self.child(track);
                    let v = field.get(p);
                    if send(h, GET_POS, 0, 0) as i32 != v {
                        send(h, TBM_SETPOS, 1, v as _);
                    }
                } else if let Some(ids) = c.swatches() {
                    for id in ids {
                        invalidate(self.child(id));
                    }
                }
                if let Some((track, _)) = c.track() {
                    self.track_changed(self.child(track))?;
                } else {
                    if !matches!(c.kind, Kind::Edit(Field::Number(field)) if field.is_placement()) {
                        self.sync_sample()?;
                    }
                    self.changed();
                }
            }
            Err(e) => {
                self.issues.borrow_mut().insert(c.id, e);
            }
        }
        if valid != self.issues.borrow().is_empty() {
            unsafe {
                for id in [RESET, QUICK] {
                    let _ = ShowWindow(self.child(id), if valid { SW_HIDE } else { SW_SHOWNA });
                }
                let _ = EnableWindow(self.child(SAVE), !valid);
            }
            invalidate(self.child(SAVE));
        }
        // The sample and native controls already repaint locally.
        // Only validation changes the surrounding chrome.
        if !valid || !self.issues.borrow().is_empty() {
            invalidate(self.hwnd);
        }
        Ok(())
    }

    fn command(&self, id: i32, code: u32) -> AppResult<()> {
        if self.syncing.get() || self.answer.get().is_some() {
            return Ok(());
        }
        let Some(c) = self.widget(id).filter(|c| c.visible(self.page.get())) else {
            return Ok(());
        };
        if c.kind != Kind::Save && !unsafe { IsWindowEnabled(self.child(id)) }.as_bool() {
            return Ok(());
        }
        match (c.kind, code) {
            (Kind::Edit(_), EN_CHANGE) => return self.input(c),
            (Kind::Edit(field), EN_KILLFOCUS | EN_SETFOCUS) => {
                if let Field::Number(number) = field {
                    let h = self.child(id);
                    if code == EN_SETFOCUS {
                        send(h, EM_SETSEL, 0, -1);
                    } else {
                        // A typed inheritance stop should read just like a
                        // slider stop. Never rewrite an incomplete draft.
                        let text = read(h);
                        let lo = number.limits().0;
                        if number.parse(&text) == Some(lo) && text != number.display(lo) {
                            self.syncing.set(true);
                            let result = write(h, &number.display(lo));
                            self.syncing.set(false);
                            result?;
                        }
                    }
                }
                invalidate(self.hwnd);
                return Ok(());
            }
            (Kind::Screen, CBN_SELENDOK) => {}
            (Kind::Screen, CBN_SELCHANGE)
                if send(self.child(SCREEN), CB_GETDROPPEDSTATE, 0, 0) == 0 => {}
            (Kind::Edit(_) | Kind::Screen | Kind::Text { .. } | Kind::Track { .. }, _) => {
                return Ok(());
            }
            (_, BN_CLICKED) => {}
            _ => return Ok(()),
        }
        if c.kind == Kind::Cancel {
            self.finish(false);
            return Ok(());
        }
        if c.kind == Kind::Quick {
            return self.toggle_palette();
        }
        if let Kind::Color { color, edit, .. } = c.kind {
            return write(self.child(edit), &format!("#{color:06X}"));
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
        if c.kind == Kind::Save {
            self.finish(true);
            return Ok(());
        }
        if c.kind == Kind::Adjust {
            let result = super::crop::edit(
                self.hwnd,
                self.colors(),
                self.shape.get().unwrap_or(self.inherited.get()),
                self.parent_crop.get(),
                self.crop.get(),
            )?;
            self.crop.set(result);
            return self.sync_sample();
        }
        if c.kind == Kind::Shape {
            self.shape
                .set(IconShape::ALL.get((id - ICON_SHAPE - 1) as usize).copied());
            return self.sync();
        }
        if c.kind == Kind::Tab {
            return self.sync_page(id);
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
                .editable_placement();
            if place.screen == *screen {
                return Ok(());
            }
            place.screen.clone_from(screen);
            Rc::make_mut(&mut ws).place(self.panel, place)?;
        } else {
            c.press(
                Rc::make_mut(&mut self.draft.borrow_mut()),
                self.panel,
                self.look.borrow().scale.design,
            )?;
        }
        self.sync()?;
        self.changed();
        Ok(())
    }

    fn focus_page(&self, page: i32) -> AppResult<()> {
        self.command(page, BN_CLICKED)?;
        // Invalid fields reclaim focus and veto the navigation.
        if self.page.get() == page && self.issues.borrow().is_empty() {
            unsafe {
                let _ = SetFocus(Some(self.child(page)));
            }
        }
        Ok(())
    }

    fn key(&self, msg: &MSG) -> AppResult<bool> {
        let key = VIRTUAL_KEY(msg.wParam.0 as _);
        if send(self.child(SCREEN), CB_GETDROPPEDSTATE, 0, 0) != 0 {
            return Ok(false);
        }
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if self.palette_key(msg.hwnd, key, ctrl)? {
            return Ok(true);
        }
        let id = unsafe { GetDlgCtrlID(msg.hwnd) };
        let kind = self.widget(id).map(|c| c.kind);
        match key {
            VK_RETURN if id == frame::CLOSE => self.finish(false),
            VK_ESCAPE => self.finish(false),
            VK_RETURN
                if matches!(
                    kind,
                    Some(Kind::Edit(_) | Kind::Screen | Kind::Track { .. })
                ) =>
            {
                self.command(SAVE, BN_CLICKED)?
            }
            VK_TAB if ctrl => {
                let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                self.focus_page(adjacent_page(self.page.get(), reverse))?;
            }
            VK_UP | VK_DOWN | VK_HOME | VK_END
                if kind == Some(Kind::Tab) && self.look.borrow().scale.side() =>
            {
                self.focus_page(match key {
                    VK_HOME => PAGE,
                    VK_END => LAST_PAGE,
                    _ => adjacent_page(id, key == VK_UP),
                })?;
            }
            VK_A if ctrl && matches!(kind, Some(Kind::Edit(_))) => {
                send(msg.hwnd, EM_SETSEL, 0, -1);
            }
            VK_UP | VK_DOWN if let Some(Kind::Edit(Field::Number(field))) = kind => {
                let (lo, hi) = field.limits();
                if let Some(v) = field.parse(&read(msg.hwnd)) {
                    let next = v
                        .saturating_add(if key == VK_UP { 1 } else { -1 })
                        .clamp(lo, hi);
                    write(msg.hwnd, &field.display(next))?;
                    if let Some(c) = self.widget(id) {
                        self.motion.step(id, native(c.focus), v, next);
                    }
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
            self.caption.stop(self.hwnd);
            self.wake();
        }
    }

    fn failed(&self, e: String) {
        self.failure.replace(Some(e));
        self.finish(false);
    }

    fn run_with_icons(
        &self,
        owner: HWND,
        icons: &mut IconStyles,
        preview: &mut dyn FnMut(&Workspace) -> AppResult<()>,
    ) -> AppResult<Option<Workspace>> {
        let scope = IconScope::Panel(self.panel);
        self.crop.set(icons.crops.get(&scope).copied());
        self.parent_crop
            .set(icons.crop(IconScope::Global, IconScope::Global));
        self.shape.set(icons.shapes.get(&scope).copied());
        self.inherited
            .set(icons.shape(IconScope::Global, IconScope::Global));
        self.icon_style.set(icons.resolve(scope, IconScope::Global));
        self.sync()?;
        let result = self.run(owner, preview)?;
        if result.is_some() {
            icons.set_shape(scope, self.shape.get());
            icons.set_crop(scope, self.crop.get());
        }
        Ok(result)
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
            if self.answer.get() == Some(true) {
                self.flush_track()?;
            }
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
                    && (self.caption.filter(self.hwnd, &msg)
                        || (matches!(msg.message, WM_MOUSEWHEEL | WM_MOUSEHWHEEL)
                            && self.sample_wheel(msg.message, msg.wParam, msg.lParam))
                        || (msg.message == WM_KEYDOWN && self.key(&msg)?)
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
        let design = self.look.borrow().scale.design;
        let pos = Position::monitor(design, POINT::default(), Some((dpi, r)))?;
        let Some(r) = self.caption.resized(pos.window, pos.scale.dpi) else {
            return Ok(());
        };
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
            if d.motion.message(msg, w) {
                d.caption.frame(hwnd, &d.motion);
                let now = std::time::Instant::now();
                if let Err(e) = d.flush_track() {
                    d.failed(e);
                }
                d.sample_frame(now);
                if let Err(e) = d.palette_frame(now) {
                    d.failed(e);
                }
                return LRESULT(0);
            }
            if msg == WM_SETTINGCHANGE {
                d.animate.set(crate::animation::motion_enabled());
            }
            if let Err(e) = d.palette_host(msg, w, l) {
                d.failed(e);
            }
            if d.caption
                .message(hwnd, msg, w, l, &d.motion, || d.look.borrow().scale.dpi)
            {
                return LRESULT(0);
            }
            match msg {
                WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                    theme::refresh_system_theme();
                    let contrast = theme::high_contrast();
                    d.motion.preferences(contrast || d.zero_duration.get());
                    d.caption.request_frame(hwnd, &d.motion);
                    d.look.borrow_mut().contrast = contrast;
                    if let Err(e) = d.sync_sample() {
                        d.failed(e);
                    }
                    invalidate(d.child(frame::CLOSE));
                    invalidate(hwnd);
                    for c in d.look.borrow().form.widgets() {
                        invalidate(d.child(c.id));
                    }
                }
                WM_NCHITTEST => return frame::hit(hwnd, l, d.look.borrow().scale.dpi),
                WM_MOUSEMOVE => d.sample_hover(Some(point(l))),
                WM_MOUSELEAVE | WM_CANCELMODE => d.sample_hover(None),
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL if d.sample_wheel(msg, w, l) => return LRESULT(0),
                WM_COMMAND if w.0 == frame::CLOSE as usize => {
                    d.finish(false);
                    return LRESULT(0);
                }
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
                    if let Some(Kind::Track { edit, field }) = d.widget(id).map(|c| c.kind) {
                        if w.0 & 0xffff == TB_ENDTRACK as usize {
                            // Capture is released after the notification on
                            // some versions of comctl32. Sample it on paint.
                            invalidate(h);
                            if let Err(e) = d.flush_track() {
                                d.failed(e);
                            }
                        }
                        let edit = d.child(edit);
                        let n = field.display(send(h, GET_POS, 0, 0) as i32);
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
                    d.caption.request_frame(hwnd, &d.motion);
                    return LRESULT(0);
                }
                WM_WINDOWPOSCHANGED if let Some((dpi, area)) = d.caption.retry_size(hwnd) => {
                    let result = DefWindowProcW(hwnd, msg, w, l);
                    if let Err(e) = d.dpi_changed(dpi, area) {
                        d.failed(e);
                    }
                    return result;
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
                // WM_PRINT visits children in tab/Z order without applying
                // WS_CLIPSIBLINGS. Composite the raised control last.
                WM_PRINT if d.palette.lifted() && l.0 & PRF_CHILDREN as isize != 0 => {
                    let result = DefWindowProcW(hwnd, msg, w, l);
                    d.print_palette(HDC(w.0 as _), l.0 & PRF_NONCLIENT as isize != 0);
                    return result;
                }
                theme::COMBO | theme::COMBO_HOT if HWND(w.0 as _) == d.child(SCREEN) => {
                    return LRESULT(
                        d.combo(HWND(w.0 as _), HDC(l.0 as _), msg == theme::COMBO_HOT) as isize,
                    );
                }
                WM_PAINT | WM_PRINTCLIENT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = if msg == WM_PAINT {
                        BeginPaint(hwnd, &mut ps)
                    } else {
                        HDC(w.0 as _)
                    };
                    if let Err(e) = d.background(dc) {
                        d.failed(e);
                    }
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

//! A modal editing session on the surface thread. Native controls retain
//! keyboard, IME, checked-state and accessibility behavior. Only Save returns
//! a draft; the owner is responsible for persistence and reflow.
#[cfg(test)]
use super::MenuEntry;
use super::{
    Design, LabelStyle, MenuMaterial, MenuScope, Preferences, catalog::Directory, frame, theme,
};
use crate::{AppResult, menu::Mode, model::IconSize, shell::error};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_CENTERIMAGE},
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, w},
};

mod drag;
mod edit;
mod fonts;
mod layout;
mod paint;
#[cfg(test)]
pub(crate) mod tests;
mod tree;

use desktop_settings::layout::{Layout, controls::*};
use layout::{Placement, native};
use paint::Look;

pub(super) const CLASS: PCWSTR = w!("RustIconLayer.Settings");

// Keep native Enter/Escape dispatch bound to the shared command IDs.
const _: () = assert!(SAVE == IDOK.0 && CANCEL == IDCANCEL.0);

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    if hwnd.is_invalid() {
        return 0;
    }
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

fn child(hwnd: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(hwnd), id) }.unwrap_or_default()
}

fn checked(hwnd: HWND, id: i32) -> bool {
    send(child(hwnd, id), BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize
}

fn invalidate(hwnd: HWND) {
    if !hwnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

struct Dialog {
    hwnd: HWND,
    caption: frame::CaptionDrag,
    directory: Directory,
    draft: RefCell<Preferences>,
    fonts: fonts::Families,
    dropdown: Cell<Option<(i32, usize)>>,
    look: RefCell<Look>,
    motion: theme::Controls,
    menus: Cell<bool>,
    rebuilding: Cell<bool>,
    view: RefCell<tree::View>,
    drag: Cell<Option<usize>>,
    drag_at: Cell<Option<LPARAM>>,
    feedback: RefCell<Option<String>>,
    answer: Cell<Option<bool>>,
    failure: RefCell<Option<String>>,
}

pub(super) fn show(
    owner: HWND,
    current: &Preferences,
    directory: Directory,
) -> AppResult<Option<Preferences>> {
    open(owner, current, directory, Placement::monitor(None)?)?.run(owner)
}

fn open(
    owner: HWND,
    current: &Preferences,
    directory: Directory,
    place: Placement,
) -> AppResult<Box<Dialog>> {
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES | ICC_STANDARD_CLASSES,
        })
        .ok()
        .map_err(error)?;
    }
    let look = Look::new(place.layout, current)?;
    let fonts = fonts::Families::load(current.label_font.family.as_deref())?;
    let hwnd = place.create(owner)?;
    let dialog = Box::new(Dialog {
        hwnd,
        caption: frame::CaptionDrag::default(),
        draft: RefCell::new(current.clone()),
        fonts,
        dropdown: Cell::default(),
        directory,
        motion: theme::Controls::new(hwnd, look.contrast),
        look: RefCell::new(look),
        menus: Cell::new(false),
        rebuilding: Cell::new(false),
        view: RefCell::default(),
        drag: Cell::default(),
        drag_at: Cell::default(),
        feedback: RefCell::default(),
        answer: Cell::new(None),
        failure: RefCell::new(None),
    });
    // The Box outlives all callbacks including those in DestroyWindow.
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*dialog as *const Dialog) as isize);
    }
    dialog.controls(current)?;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        if !crate::check::isolated() {
            let _ = SetForegroundWindow(hwnd);
        }
        let initial = if dialog.menus.get() { MENUS } else { APPEAR };
        let _ = SetFocus(Some(child(hwnd, initial)));
        let _ = UpdateWindow(hwnd);
    }
    Ok(dialog)
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.caption.stop(self.hwnd);
        self.motion.stop();
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (self as *const Self) as isize {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                self.release_tree();
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

impl Dialog {
    fn add(&self, class: PCWSTR, id: i32, style: WINDOW_STYLE) -> AppResult<HWND> {
        let h = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(label(id)),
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
            .map_err(error)?
        };
        if matches!(id, FAMILY | POINTS | SCOPE) {
            theme::style_combo(h);
        }
        Ok(h)
    }

    fn controls(&self, p: &Preferences) -> AppResult<()> {
        let menus = self.directory.initial.is_some();
        self.motion.set_design(p.design);
        for id in appearance() {
            let on = match id {
                FAMILY_TITLE..=PLATE_TITLE => {
                    self.add(WC_STATIC, id, WINDOW_STYLE(SS_CENTERIMAGE.0))?;
                    continue;
                }
                FAMILY | POINTS => {
                    self.font_combo(id, &p.label_font)?;
                    continue;
                }
                APPEAR => !menus,
                MENUS => menus,
                FIRST_DESIGN..=LAST_DESIGN => p.design == Design::ALL[(id - FIRST_DESIGN) as usize],
                DAY..=NATIVE => p.mode == Mode::ALL[(id - DAY) as usize],
                DEFAULT_BG..=GLASS => p.material == MATERIALS[(id - DEFAULT_BG) as usize].0,
                SYSTEM..=LARGE => p.size == SIZES[(id - SYSTEM) as usize].0,
                PLAIN..=DARK => p.label_style == LABELS[(id - PLAIN) as usize].0,
                BADGES => p.badges,
                CHECKS => p.checkboxes,
                SHOW_LABELS => p.show_labels,
                WALLPAPER_BLUR => p.wallpaper_blur,
                _ => false,
            };
            let kind = if id >= BADGES {
                BS_AUTOCHECKBOX
            } else {
                BS_AUTORADIOBUTTON
            };
            let mut style = WINDOW_STYLE((kind | BS_PUSHLIKE) as u32);
            if matches!(
                id,
                FIRST_DESIGN
                    | APPEAR
                    | DAY
                    | DEFAULT_BG
                    | SYSTEM
                    | PLAIN
                    | BADGES
                    | CHECKS
                    | SHOW_LABELS
                    | WALLPAPER_BLUR
            ) {
                style |= WS_GROUP;
            }
            if id >= BADGES || on {
                style |= WS_TABSTOP;
            }
            let button = self.add(WC_BUTTON, id, style)?;
            if on {
                send(button, BM_SETCHECK, BST_CHECKED.0 as usize, 0);
            }
        }
        self.update_materials(p.mode);
        self.enable_labels(p.show_labels);
        let combo = self.add(
            WC_COMBOBOX,
            SCOPE,
            WS_GROUP | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        )?;
        for scope in MenuScope::ALL {
            let name = HSTRING::from(scope.label());
            if send(combo, CB_ADDSTRING, 0, name.as_ptr() as isize) < 0 {
                return Err("无法创建菜单场景列表".into());
            }
        }
        let initial = MenuScope::ALL
            .iter()
            .position(|s| Some(*s) == self.directory.initial)
            .unwrap_or(0);
        send(combo, CB_SETCURSEL, initial, 0);
        let edit = self.add(
            WC_EDIT,
            SEARCH,
            WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        )?;
        send(edit, EM_SETCUEBANNER, 1, w!("搜索菜单项").0 as isize);
        send(edit, EM_SETLIMITTEXT, tree::SEARCH_LIMIT, 0);
        for id in [NEW_FOLDER, GROUP, MOVE, MORE] {
            self.add(WC_BUTTON, id, WS_TABSTOP | WS_GROUP)?;
        }
        self.create_tree()?;
        self.add(WC_STATIC, NOTICE, WINDOW_STYLE(0))?;
        self.add(WC_BUTTON, RESTORE, WS_TABSTOP | WS_GROUP)?;
        self.add(WC_BUTTON, RESET, WS_TABSTOP | WS_GROUP)?;
        self.add(
            WC_BUTTON,
            SAVE,
            WS_TABSTOP | WS_GROUP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
        )?;
        self.add(WC_BUTTON, CANCEL, WS_TABSTOP)?;
        self.arrange()?;
        self.recolor();
        self.page(menus)
    }

    fn arrange(&self) -> AppResult<()> {
        // Use the actual client on fractional scales. Keep old fonts
        // alive until all children have received WM_SETFONT.
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let dpi = self.look.borrow().layout.dpi;
        let layout = Layout::fit(dpi, client.right, client.bottom, frame::HEADER);
        let _old = if dpi != layout.dpi {
            Some(self.look.replace(Look::new(layout, &self.draft.borrow())?))
        } else {
            self.look.borrow_mut().layout = layout;
            None
        };
        let font = self.look.borrow().body.0;
        for id in controls() {
            let ctrl = child(self.hwnd, id);
            let r = native(layout.bounds(id));
            let height = r.bottom - r.top;
            send(ctrl, WM_SETFONT, font.0 as usize, 0);
            match id {
                TREE => {
                    send(ctrl, TVM_SETINDENT, layout.px(18) as usize, 0);
                }
                SCOPE | FAMILY | POINTS => {
                    if id != SCOPE {
                        send(ctrl, CB_SETMINVISIBLE, 12, 0);
                    }
                    if id == FAMILY {
                        send(ctrl, CB_SETDROPPEDWIDTH, layout.px(300) as usize, 0);
                    }
                }
                _ => {}
            }
            unsafe {
                SetWindowPos(
                    ctrl,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    layout.dropdown_height(id).unwrap_or(height),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
                .map_err(error)?;
                if matches!(id, SCOPE | FAMILY | POINTS) {
                    send(
                        ctrl,
                        CB_SETITEMHEIGHT,
                        usize::MAX,
                        (height - 6).max(1) as isize,
                    );
                    // Windows may enforce a smaller closed height than the
                    // requested selection field, especially on classic themes.
                    let mut actual = RECT::default();
                    GetWindowRect(ctrl, &mut actual).map_err(error)?;
                    let y = r.top + (height - (actual.bottom - actual.top)) / 2;
                    SetWindowPos(
                        ctrl,
                        None,
                        r.left,
                        y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                    .map_err(error)?;
                }
            }
        }
        frame::arrange(self.hwnd, layout.dpi)?;
        if self.menus.get() {
            self.layout_tree()?;
        }
        self.select();
        invalidate(self.hwnd);
        Ok(())
    }

    fn recolor(&self) {
        let a = self.look.borrow().palette();
        invalidate(child(self.hwnd, frame::CLOSE));
        let tree = child(self.hwnd, TREE);
        send(tree, TVM_SETBKCOLOR, 0, theme::rgb(a.paper).0 as isize);
        send(tree, TVM_SETTEXTCOLOR, 0, theme::rgb(a.ink).0 as isize);
        // Theme changes repaint in place; no HWND is moved by the switch.
        invalidate(self.hwnd);
        for id in controls() {
            invalidate(child(self.hwnd, id));
        }
    }

    fn change_design(&self, id: i32) {
        let next = Design::ALL[(id - FIRST_DESIGN) as usize];
        if self.look.borrow().design == next {
            return;
        }
        // Continue from its displayed lens, even on a mid-flight reversal.
        let layout = self.look.borrow().layout;
        let mut r = native(layout.bounds(id));
        let lens = self.motion.indicator(id, r);
        r.left += (lens.center - lens.width / 2.).round() as i32;
        r.right = r.left + lens.width.round() as i32;
        self.motion.set_design(next);
        self.motion.select(FIRST_DESIGN..=LAST_DESIGN, r, false);
        self.draft.borrow_mut().design = next;
        self.look.borrow_mut().design = next;
        // Keep the native edit caret, tree scroll position and row heights.
        self.select();
        self.show_control(WALLPAPER_BLUR);
        self.recolor();
    }

    fn show_control(&self, id: i32) {
        let visible = visible(id, self.menus.get(), self.look.borrow().design);
        unsafe {
            let _ = ShowWindow(
                child(self.hwnd, id),
                if visible { SW_SHOWNA } else { SW_HIDE },
            );
        }
    }

    fn page(&self, menus: bool) -> AppResult<()> {
        self.menus.set(menus);
        for id in controls() {
            self.show_control(id);
        }
        if menus {
            self.refresh_tree()?;
        }
        invalidate(self.hwnd);
        Ok(())
    }

    fn update_materials(&self, mode: Mode) {
        for id in DEFAULT_BG..=GLASS {
            let ctrl = child(self.hwnd, id);
            unsafe {
                let _ = EnableWindow(ctrl, mode != Mode::Native);
            }
            invalidate(ctrl);
        }
    }

    fn select(&self) {
        let layout = self.look.borrow().layout;
        for ids in [
            FIRST_DESIGN..=LAST_DESIGN,
            APPEAR..=MENUS,
            DAY..=NATIVE,
            DEFAULT_BG..=GLASS,
            SYSTEM..=LARGE,
            PLAIN..=DARK,
        ] {
            if let Some(id) = ids.clone().find(|&id| checked(self.hwnd, id)) {
                let enabled = unsafe { IsWindowEnabled(child(self.hwnd, id)) }.as_bool();
                let r = native(layout.bounds(id));
                if layout.sidebar() && matches!(id, APPEAR | MENUS) {
                    self.motion.select_side(ids, r, enabled);
                } else {
                    self.motion.select(ids, r, enabled);
                }
            }
        }
        for id in [BADGES, CHECKS, SHOW_LABELS, WALLPAPER_BLUR] {
            self.motion.toggle(id, checked(self.hwnd, id), true);
        }
    }

    fn command(&self, id: i32, code: u32) -> AppResult<()> {
        match (id, code) {
            (SAVE | CANCEL, BN_CLICKED) => self.finish(id == SAVE),
            (FIRST_DESIGN..=LAST_DESIGN, BN_CLICKED) => self.change_design(id),
            (APPEAR | MENUS, BN_CLICKED) if self.menus.get() != (id == MENUS) => {
                self.page(id == MENUS)?
            }
            (DAY..=NATIVE, BN_CLICKED) => {
                let mode = Mode::ALL[(id - DAY) as usize];
                self.draft.borrow_mut().mode = mode;
                self.update_materials(mode);
                invalidate(self.hwnd);
            }
            (DEFAULT_BG..=GLASS, BN_CLICKED) if self.draft.borrow().mode != Mode::Native => {
                self.draft.borrow_mut().material = MATERIALS[(id - DEFAULT_BG) as usize].0;
                invalidate(self.hwnd);
                for id in DAY..NATIVE {
                    invalidate(child(self.hwnd, id));
                }
            }
            (SYSTEM..=LARGE, BN_CLICKED) => {
                self.draft.borrow_mut().size = SIZES[(id - SYSTEM) as usize].0;
                invalidate(self.hwnd);
            }
            (PLAIN..=DARK, BN_CLICKED) => {
                self.draft.borrow_mut().label_style = LABELS[(id - PLAIN) as usize].0;
                invalidate(self.hwnd);
            }
            (BADGES, BN_CLICKED) => self.draft.borrow_mut().badges = checked(self.hwnd, BADGES),
            (CHECKS, BN_CLICKED) => self.draft.borrow_mut().checkboxes = checked(self.hwnd, CHECKS),
            (WALLPAPER_BLUR, BN_CLICKED) => {
                self.draft.borrow_mut().wallpaper_blur = checked(self.hwnd, id);
            }
            (SHOW_LABELS, BN_CLICKED) => {
                let visible = checked(self.hwnd, SHOW_LABELS);
                self.draft.borrow_mut().show_labels = visible;
                self.enable_labels(visible);
            }
            (FAMILY | POINTS, CBN_DROPDOWN) => {
                let list = child(self.hwnd, id);
                let index = send(list, CB_GETCURSEL, 0, 0).max(0) as usize;
                self.dropdown.set(Some((id, index)));
                send(list, CB_SETTOPINDEX, index.saturating_sub(5), 0);
            }
            (FAMILY | POINTS, CBN_CLOSEUP) => self.dropdown.set(None),
            (FAMILY | POINTS, CBN_SELCHANGE) => self.font_changed(id)?,
            (SCOPE, CBN_SELCHANGE) | (SEARCH, EN_CHANGE) => self.refresh_tree()?,
            (SEARCH, EN_SETFOCUS | EN_KILLFOCUS) => invalidate(self.hwnd),
            (NEW_FOLDER..=MORE, BN_CLICKED) => self.toolbar(id)?,
            (RESTORE, BN_CLICKED) => {
                let notice = self.view.borrow().model.notice;
                if let Some(note) = notice {
                    self.draft
                        .borrow_mut()
                        .hidden
                        .retain(|key| key.0 != note.scope || !self.directory.unknown.contains(key));
                    self.refresh_tree()?;
                    unsafe {
                        let _ = SetFocus(Some(child(self.hwnd, SEARCH)));
                    }
                }
            }
            (RESET, BN_CLICKED) => {
                self.draft.borrow_mut().hidden.clear();
                self.refresh_tree()?;
            }
            _ => {}
        }
        if code == BN_CLICKED
            && matches!(id, APPEAR..=MENUS | DAY..=GLASS | SYSTEM..=SHOW_LABELS | WALLPAPER_BLUR)
        {
            self.select();
        }
        Ok(())
    }

    fn finish(&self, save: bool) {
        if self.answer.get().is_none() {
            self.answer.set(Some(save));
            self.caption.stop(self.hwnd);
            // A synchronous close can arrive inside GetMessageW.
            unsafe {
                let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn shortcut(&self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN {
            return false;
        }
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        if self.menus.get() && self.tree_key(msg.hwnd, key) {
            return true;
        }
        if key == VK_ESCAPE && send(child(self.hwnd, SCOPE), CB_GETDROPPEDSTATE, 0, 0) == 0 {
            // The list reports arrow-key previews as selection changes.
            // Escape cancels just this dropdown, including its live preview.
            if let Some((id, initial)) = self.dropdown.take() {
                let list = child(self.hwnd, id);
                send(list, CB_SHOWDROPDOWN, 0, 0);
                send(list, CB_SETCURSEL, initial, 0);
                if let Err(e) = self.font_changed(id) {
                    self.failed(e);
                }
                return true;
            }
            self.finish(false);
            return true;
        }
        unsafe {
            if GetKeyState(VK_CONTROL.0 as i32) < 0 && matches!(key, VK_TAB | VK_F) {
                let tab = if self.menus.get() && key == VK_TAB {
                    APPEAR
                } else {
                    MENUS
                };
                send(child(self.hwnd, tab), BM_CLICK, 0, 0);
                let target = child(self.hwnd, if key == VK_F { SEARCH } else { tab });
                let _ = SetFocus(Some(target));
                if key == VK_F {
                    send(target, EM_SETSEL, 0, -1);
                }
                return true;
            }
        }
        false
    }

    fn run(&self, owner: HWND) -> AppResult<Option<Preferences>> {
        unsafe {
            let mut msg = MSG::default();
            while self.answer.get().is_none() && IsWindow(Some(owner)).as_bool() {
                // No HWND filter: COM, the tray and the surface's recovery
                // timer must keep working throughout this nested pump.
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
                        || self.shortcut(&msg)
                        || IsDialogMessageW(self.hwnd, &msg).as_bool())
                {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(reason) = self.failure.take() {
            return Err(reason);
        }
        Ok(
            (self.answer.get() == Some(true) && unsafe { IsWindow(Some(owner)) }.as_bool())
                .then(|| self.draft.borrow().clone()),
        )
    }

    fn failed(&self, reason: String) {
        self.failure.replace(Some(reason));
        self.finish(false);
    }

    fn dpi_changed(&self, dpi: u32, suggested: RECT) -> AppResult<()> {
        self.cancel_drag();
        let place = Placement::monitor(Some((dpi, suggested)))?;
        let Some(r) = self.caption.resized(place.area, place.layout.dpi) else {
            return Ok(());
        };
        let old = self
            .look
            .replace(Look::new(place.layout, &self.draft.borrow())?);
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
        self.arrange()?;
        drop(old);
        Ok(())
    }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog;
        if let Some(d) = ptr.as_ref() {
            if d.motion.message(msg, w) {
                d.caption.frame(hwnd, &d.motion);
                return LRESULT(0);
            }
            if d.caption
                .message(hwnd, msg, w, l, &d.motion, || d.look.borrow().layout.dpi)
            {
                return LRESULT(0);
            }
            match msg {
                WM_SYSCOLORCHANGE if d.look.borrow().contrast => d.recolor(),
                WM_SETTINGCHANGE => {
                    let contrast = theme::high_contrast();
                    d.motion.preferences(contrast);
                    d.caption.request_frame(hwnd, &d.motion);
                    if d.look.borrow().contrast != contrast {
                        d.look.borrow_mut().contrast = contrast;
                        d.recolor();
                    }
                }
                WM_NCHITTEST => return frame::hit(hwnd, l, d.look.borrow().layout.dpi),
                WM_COMMAND if w.0 == frame::CLOSE as usize => {
                    d.finish(false);
                    return LRESULT(0);
                }
                WM_CLOSE => {
                    d.finish(false);
                    return LRESULT(0);
                }
                WM_DESTROY => d.release_tree(),
                WM_MOUSEMOVE | WM_LBUTTONUP if d.drag.get().is_some() => {
                    if let Err(e) = d.drag_to(l, msg == WM_LBUTTONUP) {
                        d.failed(e);
                    }
                    return LRESULT(0);
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => d.cancel_drag(),
                WM_TIMER if w.0 == drag::SCROLL => {
                    if let Err(e) = d.scroll_drag() {
                        d.failed(e);
                    }
                    return LRESULT(0);
                }
                WM_CONTEXTMENU if HWND(w.0 as _) == child(hwnd, TREE) => {
                    if let Err(e) = d.context_menu(l) {
                        d.failed(e);
                    }
                    return LRESULT(0);
                }
                WM_NOTIFYFORMAT => return LRESULT(NFR_UNICODE as isize),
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
                WM_NOTIFY if l.0 != 0 => {
                    let hdr = *(l.0 as *const NMHDR);
                    if hdr.idFrom == TREE as usize {
                        return d.tree_notify(hdr, l).unwrap_or_else(|e| {
                            d.failed(e);
                            LRESULT(0)
                        });
                    } else if hdr.code == NM_CUSTOMDRAW {
                        let draw = &*(l.0 as *const NMCUSTOMDRAW);
                        if draw.dwDrawStage == CDDS_PREPAINT && d.look.borrow().button(draw, d) {
                            return LRESULT(CDRF_SKIPDEFAULT as isize);
                        }
                    }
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
                WM_ERASEBKGND => return LRESULT(1),
                theme::COMBO | theme::COMBO_HOT => {
                    let h = HWND(w.0 as _);
                    if [SCOPE, FAMILY, POINTS]
                        .into_iter()
                        .any(|id| child(hwnd, id) == h)
                    {
                        return LRESULT(d.look.borrow().combo(
                            h,
                            HDC(l.0 as _),
                            msg == theme::COMBO_HOT,
                        ) as isize);
                    }
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT
                    if matches!(
                        GetDlgCtrlID(HWND(l.0 as _)),
                        NOTICE | SEARCH | FAMILY_TITLE..=PLATE_TITLE
                    ) =>
                {
                    let dc = HDC(w.0 as _);
                    let a = d.look.borrow().palette();
                    let paper = theme::rgb(a.paper);
                    SetBkColor(dc, paper);
                    SetDCBrushColor(dc, paper);
                    let ctrl = HWND(l.0 as _);
                    let ink = if !IsWindowEnabled(ctrl).as_bool() {
                        a.disabled
                    } else if ctrl == child(hwnd, NOTICE) {
                        a.muted
                    } else {
                        a.ink
                    };
                    SetTextColor(dc, theme::rgb(ink));
                    return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
                }
                WM_PAINT | WM_PRINTCLIENT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = if msg == WM_PAINT {
                        BeginPaint(hwnd, &mut ps)
                    } else {
                        HDC(w.0 as _)
                    };
                    if let Err(e) = d.look.borrow().background(dc, d) {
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

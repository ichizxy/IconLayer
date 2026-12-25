//! A modal editing session on the surface thread. Native controls retain
//! keyboard, IME, checked-state and accessibility behavior. Only Save returns
//! a draft; the owner is responsible for persistence and reflow.
#[cfg(test)]
use super::MenuEntry;
use super::{Design, LabelStyle, MenuScope, Preferences, catalog::Directory, frame, theme};
use crate::{AppResult, model::IconSize, shell::error};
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

mod archive;
pub(crate) mod collection;
mod drag;
mod edit;
mod fonts;
mod grid;
mod icons;
mod item;
pub(crate) use icons::IconTargets;
pub(crate) use item::browse;
mod layout;
mod paint;
#[cfg(test)]
pub(crate) mod tests;
mod tree;

use desktop_settings::{
    ColorScheme, MenuRenderer, Mode, Theme,
    layout::{Layout, controls::*},
};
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
    archives: Option<archive::Page>,
    hwnd: HWND,
    caption: frame::CaptionDrag,
    directory: Directory,
    draft: RefCell<Preferences>,
    grid_pending: Cell<bool>,
    custom_grid: Cell<Option<(u16, u16)>>,
    fonts: fonts::Families,
    dropdown: Cell<Option<(i32, usize)>>,
    look: RefCell<Look>,
    motion: theme::Controls,
    page: Cell<i32>,
    targets: std::cell::OnceCell<IconTargets>,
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
    targets: IconTargets,
    archives: Option<&dyn super::Archives>,
    preview: &mut dyn FnMut(&Preferences) -> AppResult<()>,
) -> AppResult<Option<Preferences>> {
    let dialog = open_editor(
        owner,
        current,
        directory,
        Placement::monitor(None)?,
        archives.is_some(),
    )?;
    let _ = dialog.targets.set(targets);
    dialog.pump(owner, archives, preview)
}

#[cfg(test)]
fn open(
    owner: HWND,
    current: &Preferences,
    directory: Directory,
    place: Placement,
) -> AppResult<Box<Dialog>> {
    open_editor(owner, current, directory, place, false)
}
fn open_editor(
    owner: HWND,
    current: &Preferences,
    directory: Directory,
    place: Placement,
    available: bool,
) -> AppResult<Box<Dialog>> {
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TREEVIEW_CLASSES | ICC_STANDARD_CLASSES | ICC_BAR_CLASSES,
        })
        .ok()
        .map_err(error)?;
    }
    let look = Look::new(place.layout, current)?;
    let fonts = fonts::Families::load(current.label_font.family.as_deref())?;
    let hwnd = place.create(owner)?;
    let dialog = Box::new(Dialog {
        archives: available.then(|| archive::Page::new(current)),
        hwnd,
        caption: frame::CaptionDrag::default(),
        draft: RefCell::new(current.clone()),
        grid_pending: Cell::new(false),
        custom_grid: Cell::new(
            current
                .grid_spacing
                .filter(|_| grid_choice(current.grid_spacing) == GRID_CUSTOM),
        ),
        fonts,
        dropdown: Cell::default(),
        directory,
        motion: theme::Controls::new(hwnd, look.contrast),
        look: RefCell::new(look),
        page: Cell::new(APPEAR),
        targets: Default::default(),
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
        if !crate::session::isolated() {
            let _ = SetForegroundWindow(hwnd);
        }
        let initial = dialog.page.get();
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
        if matches!(id, FAMILY | POINTS | SCOPE | ICON_SCOPE) {
            theme::style_combo(h);
        }
        Ok(h)
    }

    fn track(&self, id: i32, min: u16, max: u16, page: u16) -> AppResult<HWND> {
        let h = self.add(
            TRACKBAR_CLASSW,
            id,
            WS_GROUP | WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS | TBS_FIXEDLENGTH),
        )?;
        theme::style_track(h)?;
        send(h, TBM_SETRANGEMAX, 0, max as _);
        send(h, TBM_SETRANGEMIN, 0, min as _);
        send(h, TBM_SETPAGESIZE, 0, page as _);
        Ok(h)
    }

    fn radio(&self, ids: std::ops::RangeInclusive<i32>, selected: i32) {
        for id in ids {
            let h = child(self.hwnd, id);
            let on = id == selected;
            send(h, BM_SETCHECK, on as usize, 0);
            unsafe {
                let bits = GetWindowLongW(h, GWL_STYLE);
                let tab = WS_TABSTOP.0 as i32;
                SetWindowLongW(h, GWL_STYLE, if on { bits | tab } else { bits & !tab });
            }
            invalidate(h);
        }
    }

    fn controls(&self, p: &Preferences) -> AppResult<()> {
        let menus = self.directory.initial.is_some();
        self.motion.set_design(p.mode.design());
        for id in appearance().flat_map(|id| {
            std::iter::once(id).chain((id == MENUS && self.archives.is_some()).then_some(ARCHIVES))
        }) {
            let on = match id {
                FAMILY_TITLE..=PLATE_TITLE | RENDERER_TITLE => {
                    self.add(WC_STATIC, id, WINDOW_STYLE(SS_CENTERIMAGE.0) | WS_GROUP)?;
                    continue;
                }
                FAMILY | POINTS => {
                    self.font_combo(id, &p.label_font)?;
                    continue;
                }
                APPEAR => !menus,
                MENUS => menus,
                FIRST_THEME..=LAST_THEME => {
                    p.mode.design().theme() == Theme::ALL[(id - FIRST_THEME) as usize]
                }
                DAY => p.mode.fixed_scheme() != Some(ColorScheme::Dark),
                NIGHT => p.mode.fixed_scheme() == Some(ColorScheme::Dark),
                SYSTEM..=LARGE => p.size == SIZES[(id - SYSTEM) as usize].0,
                GRID_SYSTEM..=GRID_CUSTOM => grid_choice(p.grid_spacing) == id,
                GRID_WIDTH | GRID_HEIGHT => {
                    self.grid_track(id)?;
                    continue;
                }
                PLAIN..=DARK => p.label_style == LABELS[(id - PLAIN) as usize].0,
                BADGES => p.badges,
                CHECKS => p.checkboxes,
                SHOW_LABELS => p.show_labels,
                WALLPAPER_BLUR => p.wallpaper_blur,
                WINDOWS_MENU => p.menu_renderer == MenuRenderer::Native,
                CUSTOM_MENU => p.menu_renderer == MenuRenderer::Custom,
                ORGANIZE => p.menu_organization,
                DESKTOP_SUBMENU => p.desktop_submenu,
                _ => false,
            };
            let kind = if matches!(
                id,
                BADGES | CHECKS | SHOW_LABELS | WALLPAPER_BLUR | ORGANIZE | DESKTOP_SUBMENU
            ) {
                BS_AUTOCHECKBOX
            } else {
                BS_AUTORADIOBUTTON
            };
            let mut style = WINDOW_STYLE((kind | BS_PUSHLIKE) as u32);
            if matches!(
                id,
                APPEAR
                    | FIRST_THEME
                    | DAY
                    | SYSTEM
                    | GRID_SYSTEM
                    | PLAIN
                    | BADGES
                    | CHECKS
                    | SHOW_LABELS
                    | WALLPAPER_BLUR
                    | WINDOWS_MENU
                    | ORGANIZE
                    | DESKTOP_SUBMENU
            ) {
                style |= WS_GROUP;
            }
            if kind == BS_AUTOCHECKBOX || on {
                style |= WS_TABSTOP;
            }
            let button = self.add(WC_BUTTON, id, style)?;
            if on {
                send(button, BM_SETCHECK, BST_CHECKED.0 as usize, 0);
            }
        }
        self.sync_grid(p.grid_spacing);
        self.create_icons()?;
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
        send(edit, EM_SETCUEBANNER, 0, paint::SEARCH_HINT.0 as isize);
        send(edit, EM_SETLIMITTEXT, tree::SEARCH_LIMIT, 0);
        for id in [ADD_ITEM, GROUP, MOVE, MORE] {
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
        if self.archives.is_some() {
            self.create_archives()?;
        }
        self.add(WC_BUTTON, CANCEL, WS_TABSTOP)?;
        self.arrange()?;
        self.recolor();
        self.page(if menus { MENUS } else { APPEAR })
    }

    fn arrange(&self) -> AppResult<()> {
        // Use the actual client on fractional scales. Keep old fonts
        // alive until all children have received WM_SETFONT.
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let dpi = self.look.borrow().layout.dpi;
        let mut layout = Layout::fit(dpi, client.right, client.bottom, frame::HEADER);
        if self.archives.is_some() {
            layout = layout.with_archives();
        }
        let _old = if dpi != layout.dpi {
            Some(self.look.replace(Look::new(layout, &self.draft.borrow())?))
        } else {
            self.look.borrow_mut().layout = layout;
            None
        };
        let font = self.look.borrow().body.0;
        for id in self.control_ids() {
            let ctrl = child(self.hwnd, id);
            let r = native(layout.bounds(id));
            let height = r.bottom - r.top;
            send(ctrl, WM_SETFONT, font.0 as usize, 0);
            match id {
                STATUS => {
                    self.place_archive_status()?;
                    continue;
                }
                HISTORY => {
                    send(
                        ctrl,
                        LB_SETITEMHEIGHT,
                        0,
                        layout.px(archive::ROW_HEIGHT) as isize,
                    );
                }
                OPACITY | RADIUS | GRID_WIDTH | GRID_HEIGHT => {
                    send(ctrl, TBM_SETTHUMBLENGTH, layout.px(18) as _, 0);
                }
                TREE => {
                    send(ctrl, TVM_SETINDENT, layout.px(18) as usize, 0);
                }
                SCOPE | ICON_SCOPE | FAMILY | POINTS => {
                    if id != SCOPE {
                        send(ctrl, CB_SETMINVISIBLE, 12, 0);
                    }
                    if matches!(id, FAMILY | ICON_SCOPE) {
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
                if matches!(id, SCOPE | ICON_SCOPE | FAMILY | POINTS) {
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
        if self.editing_tree() {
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
        let style = if !a.contrast && a.design.dark(theme::system_dark()) {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        unsafe {
            let _ = SetWindowTheme(tree, style, None);
        }
        paint::edit_hint(child(self.hwnd, SEARCH), a);
        send(tree, TVM_SETBKCOLOR, 0, theme::rgb(a.paper).0 as isize);
        send(tree, TVM_SETTEXTCOLOR, 0, theme::rgb(a.ink).0 as isize);
        // Theme changes repaint in place; no HWND is moved by the switch.
        invalidate(self.hwnd);
        for id in self.control_ids() {
            invalidate(child(self.hwnd, id));
        }
    }

    // The checked radio survives being hidden by a system-following theme.
    // It is a dialog preference, never a stored snapshot of Windows colors.
    fn scheme(&self) -> ColorScheme {
        if checked(self.hwnd, NIGHT) {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }

    fn change_mode(&self, id: i32) -> AppResult<()> {
        let old = self.draft.borrow().mode;
        let theme = match id {
            DAY | NIGHT => old.design().theme(),
            _ => Theme::ALL[(id - FIRST_THEME) as usize],
        };
        let mode = Mode::from_design(theme.resolve(self.scheme()));
        if old == mode {
            return Ok(());
        }
        let design = mode.design();
        if old.design().definition().typography != design.definition().typography {
            // Retain the original fonts until the last child has switched.
            let layout = self.look.borrow().layout;
            let prefs = Preferences {
                mode,
                ..self.draft.borrow().clone()
            };
            let next = Look::new(layout, &prefs)?;
            let _old = self.look.replace(next);
            // WM_SETFONT resets the native selection field size. Reapply
            // the same combo heights and centering used on initial layout.
            self.arrange()?;
        } else {
            self.look.borrow_mut().design = design;
        }
        self.draft.borrow_mut().mode = mode;
        self.motion.set_design(mode.design());
        for id in [DAY, NIGHT, WALLPAPER_BLUR] {
            self.show_control(id);
        }
        self.recolor();
        Ok(())
    }

    fn editing_tree(&self) -> bool {
        self.page.get() == MENUS && self.draft.borrow().menu_organization
    }

    fn show_control(&self, id: i32) {
        let visible =
            if self.page.get() == ARCHIVES && matches!(id, SAVE | HISTORY..=OPEN_ARCHIVE_FOLDER) {
                self.archive_visible(id)
            } else {
                visible(
                    id,
                    self.page.get(),
                    self.look.borrow().design,
                    self.draft.borrow().menu_organization,
                )
            };
        unsafe {
            let _ = ShowWindow(
                child(self.hwnd, id),
                if visible { SW_SHOWNA } else { SW_HIDE },
            );
        }
    }

    fn page(&self, page: i32) -> AppResult<()> {
        self.page.set(page);
        self.archive_page(page)?;
        for id in self.control_ids() {
            self.show_control(id);
        }
        if self.editing_tree() {
            // The menu tree survives page changes, including its scroll
            // position, collapsed branches, search and keyboard selection.
            if send(child(self.hwnd, TREE), TVM_GETCOUNT, 0, 0) == 0 {
                self.refresh_tree()?;
            } else {
                self.layout_tree()?;
            }
        }
        invalidate(self.hwnd);
        Ok(())
    }

    fn select(&self) {
        let layout = self.look.borrow().layout;
        for ids in [
            APPEAR..=self.last_tab(),
            DAY..=NIGHT,
            SYSTEM..=LARGE,
            GRID_SYSTEM..=GRID_CUSTOM,
            PLAIN..=DARK,
            WINDOWS_MENU..=CUSTOM_MENU,
        ]
        .into_iter()
        .chain(STYLE_GROUPS.map(|(first, last, _)| first..=last))
        {
            if let Some(id) = ids.clone().find(|&id| checked(self.hwnd, id)) {
                let enabled = unsafe { IsWindowEnabled(child(self.hwnd, id)) }.as_bool();
                let r = native(layout.bounds(id));
                if layout.sidebar() && matches!(id, APPEAR..=ARCHIVES) {
                    self.motion.select_side(ids, r, enabled);
                } else {
                    self.motion.select(ids, r, enabled);
                }
            }
        }
        for id in [
            BADGES,
            CHECKS,
            SHOW_LABELS,
            WALLPAPER_BLUR,
            ORGANIZE,
            DESKTOP_SUBMENU,
        ] {
            self.motion.toggle(id, checked(self.hwnd, id), true);
        }
    }

    fn command(&self, id: i32, code: u32) -> AppResult<()> {
        if self.archive_command(id, code)? {
            return Ok(());
        }
        match (id, code) {
            (ICONS, BN_CLICKED) => {
                self.load_targets()?;
                self.page(ICONS)?;
                unsafe {
                    let _ = SetFocus(Some(child(self.hwnd, ICON_SCOPE)));
                }
            }
            (ICON_SCOPE, CBN_SELCHANGE) => self.sync_icons(),
            (ADJUST, BN_CLICKED) => self.adjust()?,
            (ICON_RESET..=PICK, BN_CLICKED) => self.style_command(id),
            (SAVE | CANCEL, BN_CLICKED) => self.finish(id == SAVE),
            (APPEAR..=ARCHIVES, BN_CLICKED) if self.page.get() != id => self.page(id)?,
            (FIRST_THEME..=LAST_THEME | DAY | NIGHT, BN_CLICKED) => self.change_mode(id)?,
            (SYSTEM..=LARGE, BN_CLICKED) => {
                let size = SIZES[(id - SYSTEM) as usize].0;
                if self.draft.borrow().size != size {
                    self.draft.borrow_mut().size = size;
                    self.grid_changed();
                }
            }
            (GRID_SYSTEM..=GRID_CUSTOM, BN_CLICKED) => self.grid_command(id),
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
            (WINDOWS_MENU | CUSTOM_MENU, BN_CLICKED) => {
                self.draft.borrow_mut().menu_renderer = if id == WINDOWS_MENU {
                    MenuRenderer::Native
                } else {
                    MenuRenderer::Custom
                };
            }
            (DESKTOP_SUBMENU, BN_CLICKED) => {
                self.draft.borrow_mut().desktop_submenu = checked(self.hwnd, id);
            }
            (ORGANIZE, BN_CLICKED) => {
                self.cancel_drag();
                self.draft.borrow_mut().menu_organization = checked(self.hwnd, id);
                self.page(MENUS)?;
            }
            (SCOPE, CBN_SELCHANGE) | (SEARCH, EN_CHANGE) => self.refresh_tree()?,
            (SEARCH, EN_SETFOCUS | EN_KILLFOCUS) => invalidate(self.hwnd),
            (ADD_ITEM..=MORE, BN_CLICKED) => self.toolbar(id)?,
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
                let scope = self.scope();
                self.draft.borrow_mut().hidden.retain(|(s, _)| *s != scope);
                self.refresh_tree()?;
            }
            _ => {}
        }
        if code == BN_CLICKED
            && matches!(id, APPEAR..=ARCHIVES | FIRST_THEME..=LAST_THEME | DAY | NIGHT | SYSTEM..=SHOW_LABELS | GRID_SYSTEM..=GRID_CUSTOM | WALLPAPER_BLUR | WINDOWS_MENU..=DESKTOP_SUBMENU)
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
        if matches!(key, VK_RETURN | VK_DELETE)
            && self.page.get() == ARCHIVES
            && msg.hwnd == child(self.hwnd, HISTORY)
        {
            let id = if key == VK_DELETE {
                DELETE_ARCHIVE
            } else {
                LOAD_ARCHIVE
            };
            send(child(self.hwnd, id), BM_CLICK, 0, 0);
            return true;
        }
        if self.editing_tree() && self.tree_key(msg.hwnd, key) {
            return true;
        }
        if key == VK_ESCAPE
            && send(child(self.hwnd, ICON_SCOPE), CB_GETDROPPEDSTATE, 0, 0) == 0
            && send(child(self.hwnd, SCOPE), CB_GETDROPPEDSTATE, 0, 0) == 0
        {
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
            if let Err(e) = self.command(CANCEL, BN_CLICKED) {
                self.failed(e);
            }
            return true;
        }
        unsafe {
            if GetKeyState(VK_CONTROL.0 as i32) < 0 && matches!(key, VK_TAB | VK_F) {
                let tab = if key == VK_F {
                    MENUS
                } else {
                    let step = if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                        -1
                    } else {
                        1
                    };
                    APPEAR
                        + (if self.page.get() == ICONS {
                            APPEAR
                        } else {
                            self.page.get()
                        } - APPEAR
                            + step)
                            .rem_euclid(self.last_tab() - APPEAR + 1)
                };
                send(child(self.hwnd, tab), BM_CLICK, 0, 0);
                let target = child(
                    self.hwnd,
                    if key != VK_F {
                        tab
                    } else if self.editing_tree() {
                        SEARCH
                    } else {
                        ORGANIZE
                    },
                );
                let _ = SetFocus(Some(target));
                if key == VK_F && self.editing_tree() {
                    send(target, EM_SETSEL, 0, -1);
                }
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    fn run(&self, owner: HWND) -> AppResult<Option<Preferences>> {
        self.pump(owner, None, &mut |_| Ok(()))
    }
    fn pump(
        &self,
        owner: HWND,
        archives: Option<&dyn super::Archives>,
        preview: &mut dyn FnMut(&Preferences) -> AppResult<()>,
    ) -> AppResult<Option<Preferences>> {
        unsafe {
            let mut msg = MSG::default();
            while self.answer.get().is_none() && IsWindow(Some(owner)).as_bool() {
                // Never call the owner from a control notification or across
                // a draft borrow. Synchronous events share the newest draft.
                if self.grid_pending.take() {
                    let draft = self.draft.borrow().clone();
                    preview(&draft)?;
                    continue;
                }
                if let Some(host) = archives {
                    self.service_archives(host)?;
                    if self.answer.get().is_some() {
                        break;
                    }
                }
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
                WM_SYSCOLORCHANGE | WM_THEMECHANGED | WM_SETTINGCHANGE => {
                    theme::refresh_system_theme();
                    let contrast = theme::high_contrast();
                    d.motion.preferences(contrast);
                    d.caption.request_frame(hwnd, &d.motion);
                    d.look.borrow_mut().contrast = contrast;
                    d.recolor();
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
                WM_HSCROLL if l.0 != 0 => {
                    let control = HWND(l.0 as _);
                    if matches!(GetDlgCtrlID(control), GRID_WIDTH | GRID_HEIGHT) {
                        d.grid_scroll();
                    } else {
                        d.style_scroll(control);
                    }
                    return LRESULT(0);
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
                    if [SCOPE, ICON_SCOPE, FAMILY, POINTS]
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
                WM_DRAWITEM if w.0 == HISTORY as usize && l.0 != 0 => {
                    if let Err(e) = d.paint_archive(&*(l.0 as *const DRAWITEMSTRUCT)) {
                        d.failed(e);
                    }
                    return LRESULT(1);
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
                    if matches!(
                        GetDlgCtrlID(HWND(l.0 as _)),
                        HISTORY | STATUS | NOTICE | SEARCH | FAMILY_TITLE
                            ..=PLATE_TITLE | RENDERER_TITLE
                    ) =>
                {
                    let dc = HDC(w.0 as _);
                    let a = d.look.borrow().palette();
                    let paper = theme::rgb(
                        if GetDlgCtrlID(HWND(l.0 as _)) == RENDERER_TITLE
                            && !d.look.borrow().layout.sidebar()
                        {
                            a.soft
                        } else {
                            a.paper
                        },
                    );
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

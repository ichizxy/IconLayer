//! Modeless application settings. Native buttons carry focus, names and
//! checked/mixed states; the live loop owns applying and saving a choice.
use super::*;
use crate::badge_settings::{Appearances, Control, Mark};
use std::mem::size_of;
use windows::{
    Win32::{
        Foundation::{COLORREF, RECT},
        Graphics::Dwm::{
            DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_TEXT_COLOR,
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
        },
        System::SystemServices::SS_LEFT,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::{
                BST_CHECKED, BST_INDETERMINATE, BST_UNCHECKED, CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT,
                CDIS_SELECTED, CDRF_SKIPDEFAULT, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR,
            },
            HiDpi::AdjustWindowRectExForDpi,
        },
    },
    core::PCWSTR,
};

pub(super) const OPEN: u32 = WM_APP + 0x53;
pub(super) const CHANGE: u32 = WM_APP + 0x54;
pub(super) const SYSTEM_ICONS: u32 = WM_APP + 0x55;
const CLASS: PCWSTR = w!("DesktopOrganizer.DesktopDrawing.Settings.v1");
const TITLE: PCWSTR = w!("桌面绘制设置");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);
const EX_STYLE: WINDOW_EX_STYLE = WS_EX_APPWINDOW;
const WIDTH: i32 = 720;
const HEIGHT: i32 = 322;
const MIN_WIDTH: i32 = 432;
const MIN_HEIGHT: i32 = 306;
const BACKGROUND: COLORREF = rgb(245, 245, 245);
const FOREGROUND: COLORREF = rgb(31, 31, 31);
const ACCENT: COLORREF = rgb(0, 103, 192);
const BUTTONS: [(Control, PCWSTR); 3] = [
    (Control::All, w!("图标角标")),
    (Control::Arrow, w!("快捷方式箭头")),
    (Control::Shield, w!("管理员盾牌")),
];
const FIRST_ID: usize = 200;
const NAV_ID: usize = 100;
const SYSTEM_ID: usize = 300;

// Windows owns these five namespace switches and both Recycle Bin images.
// Use the installed applet, not a second set of visibility preferences.
pub(super) fn system_icons_command() -> Result<std::process::Command> {
    let system = crate::desktop::known_folder_path(&windows::Win32::UI::Shell::FOLDERID_System)?;
    let mut command = std::process::Command::new(system.join("rundll32.exe"));
    command
        .current_dir(system)
        .args(["shell32.dll,Control_RunDLL", "desk.cpl,,0"]);
    Ok(command)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    DesktopIcons,
}

// Each destination owns its accessible name and the page it selects. No
// placeholder destinations: register another entry when its page is ready.
const NAVIGATION: [(Page, PCWSTR); 1] = [(Page::DesktopIcons, w!("桌面图标"))];

#[derive(Clone, Copy)]
enum Row {
    Navigation(usize),
    Badge(usize),
}

pub(super) fn control(w: WPARAM) -> Option<Control> {
    BUTTONS.get(w.0.checked_sub(FIRST_ID)?).map(|row| row.0)
}

#[derive(Default)]
pub(super) struct Presenter {
    view: Option<View>,
    system: Option<std::process::Child>,
}

impl Presenter {
    pub(super) fn open_system_icons(&mut self) -> Result<()> {
        if self.system.is_none() {
            self.system = Some(system_icons_command()?.spawn()?);
            self.system_icons_open(true);
        }
        Ok(())
    }

    pub(super) fn system_icons_closed(&mut self) -> Option<Result<()>> {
        let status = self.system.as_mut()?.try_wait().transpose()?;
        self.system = None;
        self.system_icons_open(false);
        Some(status.map_err(Into::into).and_then(|status| {
            if status.success() {
                Ok(())
            } else {
                Err(format!("Windows 桌面图标设置未正常退出：{status}").into())
            }
        }))
    }

    pub(super) fn system_icons_open(&self, open: bool) {
        if let Some(view) = &self.view {
            unsafe {
                keys::EnableWindow(view.state.system_icons.0, !open as i32);
            }
        }
    }

    pub(super) fn show(
        &mut self,
        owner: HWND,
        controller: HWND,
        icons: &tray::AppIcons,
        appearance: Appearances,
    ) -> Result<()> {
        if self.view.is_none() {
            self.view = Some(View::create(owner, controller, icons)?);
        }
        self.sync(appearance);
        let view = self.view.as_ref().expect("created above");
        unsafe {
            let not_visible = !IsWindowVisible(view.hwnd).as_bool();
            if IsIconic(view.hwnd).as_bool() {
                let _ = ShowWindow(view.hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(view.hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(view.hwnd);
            if not_visible {
                keys::SetFocus(view.state.nav[view.state.selected.get()].0);
            }
        }
        Ok(())
    }

    pub(super) fn sync(&self, appearance: Appearances) {
        if let Some(view) = &self.view {
            for (hwnd, (control, _)) in view.state.buttons.into_iter().zip(BUTTONS) {
                let state = match appearance.mark(control) {
                    Mark::On => BST_CHECKED,
                    Mark::Off => BST_UNCHECKED,
                    Mark::Mixed => BST_INDETERMINATE,
                };
                unsafe {
                    if SendMessageW(hwnd, BM_GETCHECK, None, None).0 != state.0 as isize {
                        SendMessageW(hwnd, BM_SETCHECK, Some(WPARAM(state.0 as usize)), None);
                    }
                }
            }
        }
    }

    pub(super) fn route_keys(&self, message: &MSG) -> bool {
        self.view.as_ref().is_some_and(|view| unsafe {
            IsWindowVisible(view.hwnd).as_bool()
                && (message.hwnd == view.hwnd || IsChild(view.hwnd, message.hwnd).as_bool())
                && IsDialogMessageW(view.hwnd, message).as_bool()
        })
    }

    pub(super) fn error(&self, fallback: HWND, error: &dyn std::fmt::Display) {
        let message: Vec<_> = error.to_string().encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                Some(self.view.as_ref().map_or(fallback, |view| view.hwnd)),
                PCWSTR(message.as_ptr()),
                TITLE,
                MB_ICONERROR | MB_OK,
            );
        }
    }
}

struct View {
    hwnd: HWND,
    instance: HINSTANCE,
    state: Box<State>,
}

struct State {
    controller: HWND,
    heading: HWND,
    selected: Cell<usize>,
    nav: [HWND; NAVIGATION.len()],
    buttons: [HWND; 3],
    system_icons: HWND,
    fonts: Cell<[HFONT; 4]>,
    dpi: Cell<u32>,
    high_contrast: Cell<bool>,
    canvas: HBRUSH,
    card: HBRUSH,
}

impl View {
    fn create(owner: HWND, controller: HWND, icons: &tray::AppIcons) -> Result<Self> {
        unsafe {
            let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info).ok()?;
            let work = info.rcWork;
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                lpszClassName: CLASS,
                hIcon: icons.large(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            let window = CreateWindowExW(
                EX_STYLE,
                CLASS,
                TITLE,
                STYLE,
                work.left,
                work.top,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            );
            let hwnd = match window {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    let _ = UnregisterClassW(CLASS, Some(instance));
                    return Err(error.into());
                }
            };
            let view = (|| -> Result<Self> {
                let child = |class: PCWSTR, label, style, id| {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        label,
                        WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                        0,
                        0,
                        0,
                        0,
                        Some(hwnd),
                        (id != 0).then_some(HMENU(id as *mut _)),
                        Some(instance),
                        None,
                    )
                };
                let mut nav = [HWND::default(); NAVIGATION.len()];
                for (index, (_, label)) in NAVIGATION.into_iter().enumerate() {
                    let group = if index == 0 {
                        WS_TABSTOP | WS_GROUP
                    } else {
                        WINDOW_STYLE(0)
                    };
                    nav[index] = child(
                        w!("BUTTON"),
                        label,
                        group.0 | BS_RADIOBUTTON as u32 | BS_LEFT as u32 | BS_VCENTER as u32,
                        NAV_ID + index,
                    )?;
                }
                let heading = child(w!("STATIC"), NAVIGATION[0].1, SS_LEFT.0, 0)?;
                let mut buttons = [HWND::default(); 3];
                for (index, (_, label)) in BUTTONS.into_iter().enumerate() {
                    let kind = if index == 0 { BS_3STATE } else { BS_CHECKBOX };
                    let group = if index == 0 {
                        WS_TABSTOP | WS_GROUP
                    } else {
                        WS_TABSTOP
                    };
                    buttons[index] = child(
                        w!("BUTTON"),
                        label,
                        group.0 | kind as u32 | BS_LEFT as u32 | BS_VCENTER as u32,
                        FIRST_ID + index,
                    )?;
                }
                let system_icons = child(
                    w!("BUTTON"),
                    w!("Windows 桌面图标设置…"),
                    WS_TABSTOP.0 | BS_PUSHBUTTON as u32,
                    SYSTEM_ID,
                )?;
                let card = CreateSolidBrush(rgb(251, 251, 251));
                if card.is_invalid() {
                    return Err(windows::core::Error::from_thread().into());
                }
                let canvas = CreateSolidBrush(BACKGROUND);
                if canvas.is_invalid() {
                    let _ = DeleteObject(card.into());
                    return Err(windows::core::Error::from_thread().into());
                }
                let state = Box::new(State {
                    controller,
                    heading,
                    selected: Cell::new(0),
                    nav,
                    buttons,
                    system_icons,
                    fonts: Cell::new([HFONT::default(); 4]),
                    dpi: Cell::new(96),
                    high_contrast: Cell::new(high_contrast()),
                    canvas,
                    card,
                });
                application::set_window_icon(hwnd, icons);
                // Windows 11's DWM can round the actual nonclient frame.
                // Windows 10 simply retains its normal caption and frame.
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_WINDOW_CORNER_PREFERENCE,
                    std::ptr::from_ref(&DWMWCP_ROUND).cast(),
                    size_of_val(&DWMWCP_ROUND) as u32,
                );
                let dpi = GetDpiForWindow(hwnd.0).max(96);
                let dip = |space: i32| (space - px(28, dpi)) * 96 / dpi as i32;
                let bounds = outer(
                    dpi,
                    dip(work.right - work.left).clamp(MIN_WIDTH, WIDTH),
                    dip(work.bottom - work.top).clamp(MIN_HEIGHT, HEIGHT),
                )?;
                let width = bounds.right - bounds.left;
                let height = bounds.bottom - bounds.top;
                SetWindowPos(
                    hwnd,
                    None,
                    work.left + ((work.right - work.left - width) / 2).max(0),
                    work.top + ((work.bottom - work.top - height) / 2).max(0),
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )?;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const State as isize);
                let view = Self {
                    hwnd,
                    instance,
                    state,
                };
                view.state.update_frame(hwnd);
                view.state.set_fonts(dpi);
                view.state.select_page(0);
                view.state.layout(hwnd);
                Ok(view)
            })();
            if view.is_err() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                let _ = UnregisterClassW(CLASS, Some(instance));
            }
            view
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe {
            for font in self
                .fonts
                .get()
                .into_iter()
                .filter(|font| !font.is_invalid())
            {
                let _ = DeleteObject(font.into());
            }
            let _ = DeleteObject(self.card.into());
            let _ = DeleteObject(self.canvas.into());
        }
    }
}

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

fn outer(dpi: u32, width: i32, height: i32) -> Result<RECT> {
    let mut rect = RECT {
        right: px(width, dpi),
        bottom: px(height, dpi),
        ..RECT::default()
    };
    unsafe { AdjustWindowRectExForDpi(&mut rect, STYLE, false, EX_STYLE, dpi)? };
    Ok(rect)
}

struct Columns {
    nav: i32,
    content: i32,
    content_edge: i32,
}

impl Columns {
    fn new(width: i32, dpi: u32) -> Self {
        let nav = (width / 4).clamp(px(132, dpi), px(188, dpi));
        let content = nav + px(24, dpi);
        Self {
            nav,
            content,
            content_edge: (width - px(24, dpi)).clamp(content, content + px(600, dpi)),
        }
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn high_contrast() -> bool {
    unsafe {
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(std::ptr::from_mut(&mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

impl State {
    fn update_frame(&self, hwnd: HWND) {
        let hc = high_contrast();
        self.high_contrast.set(hc);
        let (background, text) = if hc {
            (COLORREF(DWMWA_COLOR_DEFAULT), COLORREF(DWMWA_COLOR_DEFAULT))
        } else {
            (BACKGROUND, FOREGROUND)
        };
        for (attribute, value) in [(DWMWA_CAPTION_COLOR, background), (DWMWA_TEXT_COLOR, text)] {
            unsafe {
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    attribute,
                    std::ptr::from_ref(&value).cast(),
                    size_of_val(&value) as u32,
                );
            }
        }
    }

    fn select_page(&self, index: usize) {
        let (page, title) = NAVIGATION[index];
        self.selected.set(index);
        unsafe {
            for (position, item) in self.nav.into_iter().enumerate() {
                let selected = position == index;
                SendMessageW(item, BM_SETCHECK, Some(WPARAM(usize::from(selected))), None);
                let style = GetWindowLongPtrW(item, GWL_STYLE) & !(WS_TABSTOP.0 as isize);
                SetWindowLongPtrW(
                    item,
                    GWL_STYLE,
                    style | if selected { WS_TABSTOP.0 as isize } else { 0 },
                );
            }
            let _ = SetWindowTextW(self.heading, title);
            match page {
                Page::DesktopIcons => {
                    for item in self.buttons {
                        let _ = ShowWindow(item, SW_SHOWNA);
                    }
                }
            }
        }
    }

    fn set_fonts(&self, dpi: u32) {
        self.dpi.set(dpi);
        unsafe {
            let font = |height, weight| {
                CreateFontW(
                    -px(height, dpi),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    DEFAULT_PITCH.0 as u32,
                    w!("Segoe UI"),
                )
            };
            let heading = font(28, 600);
            let parent = font(16, 600);
            let child = font(16, 400);
            let nav = font(14, 400);
            let previous = self.fonts.replace([heading, parent, child, nav]);
            for (window, font) in [
                (self.heading, heading),
                (self.buttons[0], parent),
                (self.buttons[1], child),
                (self.buttons[2], child),
                (self.system_icons, nav),
            ]
            .into_iter()
            .chain(self.nav.into_iter().map(|item| (item, nav)))
            {
                SendMessageW(
                    window,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            for old in previous {
                if !old.is_invalid() {
                    let _ = DeleteObject(old.into());
                }
            }
        }
    }

    fn layout(&self, hwnd: HWND) {
        let dpi = self.dpi.get();
        let p = |value| px(value, dpi);
        unsafe {
            let mut client = RECT::default();
            if GetClientRect(hwnd, &mut client).is_err() || client.right == 0 {
                return;
            }
            let Columns {
                nav,
                content,
                content_edge,
            } = Columns::new(client.right, dpi);
            let place = |window, x, y, right: i32, height| {
                let _ = SetWindowPos(
                    window,
                    None,
                    x,
                    p(y),
                    (right - x).max(0),
                    p(height),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            };
            for (index, item) in self.nav.into_iter().enumerate() {
                place(item, p(10), 24 + 44 * index as i32, nav - p(10), 40);
            }
            place(self.heading, content, 24, content_edge, 38);
            let edge = content_edge - p(18);
            place(self.buttons[0], content + p(18), 80, edge, 54);
            place(self.buttons[1], content + p(42), 135, edge, 52);
            place(self.buttons[2], content + p(42), 188, edge, 52);
            place(
                self.system_icons,
                content,
                254,
                (content + p(192)).min(content_edge),
                36,
            );
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }

    fn paint(&self, hwnd: HWND, dc: HDC) {
        let dpi = self.dpi.get();
        let p = |value| px(value, dpi);
        let hc = self.high_contrast.get();
        unsafe {
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let canvas = if hc {
                GetSysColorBrush(COLOR_WINDOW)
            } else {
                self.canvas
            };
            FillRect(dc, &client, canvas);
            let Columns {
                content,
                content_edge,
                ..
            } = Columns::new(client.right, dpi);
            let border = if hc {
                COLORREF(GetSysColor(COLOR_WINDOWTEXT))
            } else {
                rgb(223, 223, 223)
            };
            let pen = CreatePen(PS_SOLID, 1, border);
            let old_pen = SelectObject(dc, pen.into());
            let old_brush = SelectObject(
                dc,
                if hc {
                    GetSysColorBrush(COLOR_WINDOW)
                } else {
                    self.card
                }
                .into(),
            );
            let _ = RoundRect(dc, content, p(78), content_edge, p(242), p(16), p(16));
            for (x, y) in [(18, 134), (42, 187)] {
                let _ = MoveToEx(dc, content + p(x), p(y), None);
                let _ = LineTo(dc, content_edge - p(18), p(y));
            }
            SelectObject(dc, old_brush);
            SelectObject(dc, old_pen);
            let _ = DeleteObject(pen.into());
        }
    }

    fn paint_row(&self, draw: &NMCUSTOMDRAW, kind: Row) {
        let p = |value| px(value, self.dpi.get());
        let dc = draw.hdc;
        let row = draw.rc;
        let hwnd = draw.hdr.hwndFrom;
        let pressed = draw.uItemState.contains(CDIS_SELECTED);
        let hot = draw.uItemState.contains(CDIS_HOT);
        let (background, label, font, selected) = match kind {
            Row::Navigation(index) => (
                self.canvas,
                NAVIGATION[index].1,
                3,
                index == self.selected.get(),
            ),
            Row::Badge(index) => (
                self.card,
                BUTTONS[index].1,
                if index == 0 { 1 } else { 2 },
                false,
            ),
        };
        unsafe {
            let saved = SaveDC(dc);
            FillRect(dc, &row, background);
            let highlight = if pressed || selected || hot {
                Some(CreateSolidBrush(if pressed {
                    rgb(226, 226, 226)
                } else if selected {
                    rgb(233, 233, 233)
                } else {
                    rgb(240, 240, 240)
                }))
            } else {
                None
            };
            let tile = RECT {
                top: row.top + p(if matches!(kind, Row::Badge(_)) { 5 } else { 1 }),
                bottom: row.bottom - p(if matches!(kind, Row::Badge(_)) { 5 } else { 1 }),
                ..row
            };
            if let Some(brush) = highlight {
                SelectObject(dc, GetStockObject(NULL_PEN));
                SelectObject(dc, brush.into());
                let _ = RoundRect(dc, tile.left, tile.top, tile.right, tile.bottom, p(8), p(8));
            }
            let text_x = match kind {
                Row::Navigation(_) => {
                    self.paint_navigation_mark(dc, row, selected);
                    row.left + p(43)
                }
                Row::Badge(_) => {
                    let check = SendMessageW(hwnd, BM_GETCHECK, None, None).0 as u32;
                    self.paint_badge_mark(
                        dc,
                        row,
                        check,
                        pressed,
                        hot,
                        highlight.unwrap_or(background),
                    );
                    row.left + p(35)
                }
            };
            let mut label_rect = RECT {
                left: text_x,
                ..row
            };
            SelectObject(dc, self.fonts.get()[font].into());
            SetTextColor(dc, FOREGROUND);
            SetBkMode(dc, TRANSPARENT);
            // DrawTextW takes a mutable slice even without DT_MODIFYSTRING.
            let mut label = label.as_wide().to_vec();
            DrawTextW(
                dc,
                &mut label,
                &mut label_rect,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            let focus_pen = if draw.uItemState.contains(CDIS_FOCUS)
                && SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 as u32 & UISF_HIDEFOCUS == 0
            {
                let pen = CreatePen(PS_SOLID, p(2), FOREGROUND);
                SelectObject(dc, pen.into());
                SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = RoundRect(
                    dc,
                    tile.left + 1,
                    tile.top,
                    tile.right - 1,
                    tile.bottom,
                    p(8),
                    p(8),
                );
                Some(pen)
            } else {
                None
            };
            let _ = RestoreDC(dc, saved);
            for object in highlight
                .map(Into::into)
                .into_iter()
                .chain(focus_pen.map(Into::into))
            {
                let _ = DeleteObject(object);
            }
        }
    }

    fn paint_navigation_mark(&self, dc: HDC, row: RECT, selected: bool) {
        let p = |value| px(value, self.dpi.get());
        let x = row.left + p(15);
        let y = (row.top + row.bottom - p(17)) / 2;
        unsafe {
            if selected {
                let brush = CreateSolidBrush(ACCENT);
                let previous_pen = SelectObject(dc, GetStockObject(NULL_PEN));
                let previous_brush = SelectObject(dc, brush.into());
                let _ = RoundRect(
                    dc,
                    row.left + p(3),
                    y,
                    row.left + p(6),
                    y + p(17),
                    p(3),
                    p(3),
                );
                SelectObject(dc, previous_brush);
                SelectObject(dc, previous_pen);
                let _ = DeleteObject(brush.into());
            }
            let line = CreatePen(PS_SOLID, p(1), FOREGROUND);
            let previous_pen = SelectObject(dc, line.into());
            let previous_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = RoundRect(dc, x, y, x + p(18), y + p(13), p(4), p(4));
            let point = |dx, dy| POINT {
                x: x + p(dx),
                y: y + p(dy),
            };
            let _ = Polyline(dc, &[point(9, 12), point(9, 16)]);
            let _ = Polyline(dc, &[point(4, 16), point(14, 16)]);
            SelectObject(dc, previous_brush);
            SelectObject(dc, previous_pen);
            let _ = DeleteObject(line.into());
        }
    }

    fn paint_badge_mark(
        &self,
        dc: HDC,
        row: RECT,
        check: u32,
        pressed: bool,
        hot: bool,
        background: HBRUSH,
    ) {
        let p = |value| px(value, self.dpi.get());
        let edge = p(20);
        let x = row.left + p(3);
        let y = (row.top + row.bottom - edge) / 2;
        let filled = check != BST_UNCHECKED.0;
        let ink = match (filled, pressed, hot) {
            (true, true, _) => rgb(0, 76, 140),
            (true, false, _) => ACCENT,
            (false, _, true) => FOREGROUND,
            _ => rgb(99, 99, 99),
        };
        unsafe {
            let outline = CreatePen(PS_SOLID, 1, ink);
            let fill = CreateSolidBrush(ink);
            let tick = CreatePen(PS_SOLID, p(2), rgb(255, 255, 255));
            let previous_pen = SelectObject(dc, outline.into());
            let previous_brush = SelectObject(dc, if filled { fill } else { background }.into());
            let _ = RoundRect(dc, x, y, x + edge, y + edge, p(5), p(5));
            SelectObject(dc, tick.into());
            let mark = |dx, dy| POINT {
                x: x + p(dx),
                y: y + p(dy),
            };
            if check == BST_CHECKED.0 {
                let _ = Polyline(dc, &[mark(5, 10), mark(8, 13), mark(14, 6)]);
            } else if check == BST_INDETERMINATE.0 {
                let _ = Polyline(dc, &[mark(5, 10), mark(15, 10)]);
            }
            SelectObject(dc, previous_brush);
            SelectObject(dc, previous_pen);
            for object in [outline.into(), fill.into(), tick.into()] {
                let _ = DeleteObject(object);
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
        let Some(state) = pointer.as_ref() else {
            return DefWindowProcW(hwnd, message, w, l);
        };
        match message {
            WM_NOTIFY if !state.high_contrast.get() => {
                let header = (l.0 as *const NMHDR).as_ref();
                if let Some(header) = header
                    && header.code == NM_CUSTOMDRAW
                    && let Some(row) = state
                        .nav
                        .iter()
                        .position(|&button| button == header.hwndFrom)
                        .map(Row::Navigation)
                        .or_else(|| {
                            state
                                .buttons
                                .iter()
                                .position(|&button| button == header.hwndFrom)
                                .map(Row::Badge)
                        })
                {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT {
                        state.paint_row(draw, row);
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                }
                DefWindowProcW(hwnd, message, w, l)
            }
            WM_COMMAND => {
                let id = w.0 & 0xffff;
                if id == IDCANCEL.0 as usize && l.0 == 0 {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                } else if w.0 >> 16 == BN_CLICKED as usize {
                    let clicked = |buttons: &[HWND], first_id| {
                        id.checked_sub(first_id).filter(|&i| {
                            buttons
                                .get(i)
                                .is_some_and(|button| button.0 as isize == l.0)
                        })
                    };
                    if let Some(index) = clicked(&state.nav, NAV_ID) {
                        state.select_page(index);
                    } else if id == SYSTEM_ID && state.system_icons.0 as isize == l.0 {
                        let _ = PostMessageW(
                            Some(state.controller),
                            SYSTEM_ICONS,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    } else if clicked(&state.buttons, FIRST_ID).is_some() {
                        let _ = PostMessageW(Some(state.controller), CHANGE, WPARAM(id), LPARAM(0));
                    }
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
                LRESULT(0)
            }
            WM_DPICHANGED => {
                let dpi = (w.0 >> 16) as u32;
                state.set_fonts(dpi);
                if let Some(rect) = (l.0 as *const RECT).as_ref() {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                state.layout(hwnd);
                LRESULT(0)
            }
            WM_SIZE => {
                if w.0 != SIZE_MINIMIZED as usize {
                    state.layout(hwnd);
                }
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let dpi = state.dpi.get();
                if let Some(info) = (l.0 as *mut MINMAXINFO).as_mut()
                    && let Ok(bounds) = outer(dpi, MIN_WIDTH, MIN_HEIGHT)
                {
                    info.ptMinTrackSize = POINT {
                        x: bounds.right - bounds.left,
                        y: bounds.bottom - bounds.top,
                    };
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                state.paint(hwnd, dc);
                let _ = EndPaint(hwnd, &paint);
                LRESULT(0)
            }
            WM_PRINTCLIENT => {
                state.paint(hwnd, HDC(w.0 as *mut _));
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let dc = HDC(w.0 as *mut _);
                let hc = state.high_contrast.get();
                SetTextColor(
                    dc,
                    if hc {
                        COLORREF(GetSysColor(COLOR_WINDOWTEXT))
                    } else {
                        FOREGROUND
                    },
                );
                SetBkMode(dc, TRANSPARENT);
                if hc {
                    LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
                } else if l.0 == state.heading.0 as isize {
                    LRESULT(GetStockObject(NULL_BRUSH).0 as isize)
                } else if state.nav.iter().any(|item| item.0 as isize == l.0) {
                    LRESULT(state.canvas.0 as isize)
                } else {
                    LRESULT(state.card.0 as isize)
                }
            }
            WM_THEMECHANGED | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                state.update_frame(hwnd);
                let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
                DefWindowProcW(hwnd, message, w, l)
            }
            _ => DefWindowProcW(hwnd, message, w, l),
        }
    }
}

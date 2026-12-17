//! Shared chrome for native settings controls. Colors are 0xRRGGBB; `rgb`
//! converts once at the GDI boundary. Geometry here is in device pixels.
pub(crate) use super::motion::Controls;
use super::{Design, motion::Indicator};
use crate::{AppResult, animation::Spring, pixels::Dib, shell::error, text::Font};
use std::cell::RefCell;
use ui_core::{Colors, Interaction, Role};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Dwm::{
                DWMWA_CAPTION_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_TEXT_COLOR, DWMWINDOWATTRIBUTE,
                DwmSetWindowAttribute,
            },
            Gdi::*,
        },
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Controls::*,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::PCWSTR,
};

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub design: Design,
    pub contrast: bool,
    dark: bool,
    pub colors: Colors,
}

impl std::ops::Deref for Palette {
    type Target = Colors;
    fn deref(&self) -> &Colors {
        &self.colors
    }
}

impl std::ops::DerefMut for Palette {
    fn deref_mut(&mut self) -> &mut Colors {
        &mut self.colors
    }
}

/// Frosted controls do not require wallpaper access.
pub(super) fn frosted(design: Design) -> bool {
    design
        .resolve(Role::Settings, Interaction::default())
        .material
        .is_glass()
}

impl Palette {
    pub(super) fn frosted(self) -> bool {
        !self.contrast && frosted(self.design)
    }

    /// Apply only on creation or palette changes, never while painting.
    /// DWM continues to own the frame, system menu and all hit testing.
    pub(crate) fn caption(self, hwnd: HWND) {
        self.caption_with(|attr, value| unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attr,
                (&raw const value).cast(),
                size_of::<COLORREF>() as u32,
            )
            .is_ok()
        });
    }

    fn caption_with(self, mut set: impl FnMut(DWMWINDOWATTRIBUTE, COLORREF) -> bool) {
        // These two attributes are optional on pre-Windows 11 hosts. Never
        // leave custom ink over a system background or vice versa.
        if self.contrast
            || !set(DWMWA_CAPTION_COLOR, rgb(self.paper))
            || !set(DWMWA_TEXT_COLOR, rgb(self.ink))
        {
            set(DWMWA_CAPTION_COLOR, COLORREF(DWMWA_COLOR_DEFAULT));
            set(DWMWA_TEXT_COLOR, COLORREF(DWMWA_COLOR_DEFAULT));
        }
    }

    fn corner(self) -> i32 {
        self.design
            .resolve(Role::Button, Interaction::default())
            .radius
    }

    pub const LIGHT: Self = Self {
        design: Design::Native,
        contrast: false,
        dark: false,
        colors: Colors::LIGHT,
    };
    #[cfg(test)]
    pub const DARK: Self = Self {
        design: Design::Night,
        contrast: false,
        dark: true,
        colors: Colors::DARK,
    };

    pub fn new(dark: bool, contrast: bool) -> Self {
        Self::styled(Design::Native, dark, contrast)
    }

    pub fn styled(design: Design, dark: bool, contrast: bool) -> Self {
        let dark = design.dark(dark);
        if !contrast {
            let state = Interaction {
                dark,
                ..Default::default()
            };
            return Self {
                design,
                contrast,
                dark,
                colors: design.resolve(Role::Settings, state).colors,
            };
        }
        let ink = system(COLOR_WINDOWTEXT);
        let paper = system(COLOR_WINDOW);
        let blue = system(COLOR_HIGHLIGHT);
        Self {
            design,
            contrast,
            dark,
            colors: Colors {
                paper,
                soft: paper,
                ink,
                muted: ink,
                disabled: system(COLOR_GRAYTEXT),
                line: ink,
                border: ink,
                hover: paper,
                active: blue,
                accent: ink,
                blue,
                on_blue: system(COLOR_HIGHLIGHTTEXT),
                error: ink,
            },
        }
    }
}

pub(crate) fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() >> 8)
}

pub(super) fn system(index: SYS_COLOR_INDEX) -> u32 {
    unsafe { GetSysColor(index).swap_bytes() >> 8 }
}

// Windows broadcasts changes to every top-level window. Cache the setting
// on the UI thread; painting must never query the registry per frame.
thread_local! {
    static SYSTEM_DARK: std::cell::Cell<bool> = std::cell::Cell::new(read_system_dark());
}

fn read_system_dark() -> bool {
    use windows::{Win32::System::Registry::*, core::w};
    let mut light = 1u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut 4),
        )
        .is_ok()
            && light == 0
    }
}

pub(crate) fn refresh_system_theme() {
    SYSTEM_DARK.set(read_system_dark());
}

pub(crate) fn system_dark() -> bool {
    SYSTEM_DARK.get()
}

pub(crate) fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some((&raw mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && hc.dwFlags.contains(HCF_HIGHCONTRASTON)
}

pub(crate) fn font(height: i32, weight: i32, face: PCWSTR) -> AppResult<Font> {
    let h = unsafe {
        CreateFontW(
            -height,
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
            CLEARTYPE_QUALITY,
            0,
            face,
        )
    };
    if h.is_invalid() {
        return Err("无法创建设置字体".into());
    }
    Ok(Font(h))
}

pub(crate) fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

pub(crate) fn inset(r: RECT, n: i32) -> RECT {
    rect(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

pub(crate) use ui_core::mix_rgb as mix;

// Horizontal inset and fractional coverage of a rounded rectangle's first
// and last visible pixel on this scanline. Also used for the landscape tiles.
pub(super) fn corner(radius: i32, dy: i32) -> (usize, u32) {
    let rad = radius as f32;
    let y = dy as f32 - 0.5;
    let edge = rad - (rad * rad - y * y).sqrt();
    (edge.floor() as usize, ((1.0 - edge.fract()) * 255.0) as u32)
}

// One scratch bitmap per window/DPI, also used for the much smaller controls.
// Present only the requested area after its background and contents are ready.
#[derive(Default)]
pub(crate) struct Buffer(RefCell<Option<Dib>>);
impl Buffer {
    pub fn paint(&self, dc: HDC, r: RECT, draw: impl FnOnce(&mut Dib)) -> AppResult<()> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        // A native control may synchronously request another paint. Keep no
        // RefCell borrow across callbacks and never hand out the active DIB.
        let mut buffer = self.0.take();
        let image = match buffer.as_mut() {
            Some(d) if d.w >= w && d.h >= h => d,
            _ => buffer.insert(Dib::new(w, h)?),
        };
        let saved = unsafe { SaveDC(image.dc) };
        unsafe {
            SetBkMode(image.dc, TRANSPARENT);
        }
        draw(image);
        unsafe {
            let _ = RestoreDC(image.dc, saved);
        }
        let result = unsafe { BitBlt(dc, r.left, r.top, w, h, Some(image.dc), 0, 0, SRCCOPY) }
            .map_err(error);
        self.0.replace(buffer);
        result
    }
}

pub(crate) struct Canvas<'a> {
    pub image: &'a mut Dib,
    pub dpi: i32,
    pub colors: Palette,
}

#[derive(Clone, Copy)]
pub(crate) struct State {
    pub enabled: bool,
    pub checked: bool,
    pub hot: bool,
    pub pressed: bool,
    pub focused: bool,
    pub heat: f64,
    pub press: f64,
    pub rate: f64,
}

impl State {
    pub fn new(draw: &NMCUSTOMDRAW, checked: bool) -> Self {
        let h = draw.hdr.hwndFrom;
        let enabled = unsafe { IsWindowEnabled(h) }.as_bool();
        let pressed = enabled && draw.uItemState.contains(CDIS_SELECTED);
        let focused = unsafe {
            GetFocus() == h
                && SendMessageW(h, WM_QUERYUISTATE, None, None).0 & UISF_HIDEFOCUS as isize == 0
        };
        Self {
            enabled,
            checked,
            hot: pressed || enabled && draw.uItemState.contains(CDIS_HOT),
            pressed,
            focused,
            heat: 0.,
            press: 0.,
            rate: 0.,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Button {
    Tab(&'static str, Indicator),
    SideTab(&'static str, Indicator),
    Option(Indicator),
    Switch(Spring),
    Primary,
    Secondary,
    Link,
}

impl Canvas<'_> {
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }

    pub fn fill(&mut self, r: RECT, color: u32, radius: i32) {
        let (w, h) = (self.image.w, self.image.h);
        let radius = radius
            .min((r.right - r.left) / 2)
            .min((r.bottom - r.top) / 2);
        let (start, end) = (r.left.clamp(0, w), r.right.clamp(0, w));
        if end <= start {
            return;
        }
        let pixels = self.image.pixels();
        for y in r.top.max(0)..r.bottom.min(h) {
            let row = &mut pixels[(y * w + start) as usize..(y * w + end) as usize];
            let dy = radius - (y - r.top).min(r.bottom - y - 1);
            if dy <= 0 {
                row.fill(color);
            } else {
                // Only the corners need coverage. GDI RoundRect leaves visible
                // steps on the small circular swatches, switches and sliders.
                let (x, alpha) = corner(radius, dy);
                let n = row.len();
                if n <= 2 * x + 1 {
                    continue;
                }
                row[x] = mix(row[x], color, alpha);
                row[n - x - 1] = mix(row[n - x - 1], color, alpha);
                row[x + 1..n - x - 1].fill(color);
            }
        }
    }

    pub fn panel(&mut self, r: RECT, fill: u32, edge: u32, radius: i32) {
        self.fill(r, edge, radius);
        self.fill(inset(r, 1), fill, radius - 1);
    }

    pub fn field(&mut self, r: RECT, enabled: bool, focused: bool, invalid: bool) {
        let a = self.colors;
        let edge = if invalid {
            a.error
        } else if focused {
            a.accent
        } else if enabled {
            a.border
        } else {
            a.line
        };
        let stroke = if focused || invalid { self.px(2) } else { 1 };
        let radius = self.px(a.corner());
        self.fill(r, edge, radius);
        self.fill(inset(r, stroke), a.paper, radius - stroke);
    }

    pub fn text(&self, mut r: RECT, text: &str, font: &Font, color: u32, align: DRAW_TEXT_FORMAT) {
        // A lens-only pass has no caption. DrawTextW can still dereference
        // the empty Vec's dangling pointer even with a zero character count.
        if text.is_empty() {
            return;
        }
        let dc = self.image.dc;
        unsafe {
            SelectObject(dc, font.0.into());
            SetTextColor(dc, rgb(color));
            DrawTextW(
                dc,
                &mut text.encode_utf16().collect::<Vec<_>>(),
                &mut r,
                DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER | DT_NOPREFIX | align,
            );
        }
    }

    pub fn focus(&self, r: RECT, inverse: bool) {
        let r = inset(r, self.px(3));
        let dc = self.image.dc;
        unsafe {
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            SelectObject(dc, GetStockObject(DC_PEN));
            let a = self.colors;
            SetDCPenColor(dc, rgb(if inverse { a.on_blue } else { a.ink }));
            let arc = self.px(a.corner());
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, arc, arc);
        }
    }
}

mod controls;

// A native TRACKBAR invalidates only its own narrow thumb rectangle. Our
// grip and filled channel are wider, so expand damage before BeginPaint.
pub(crate) fn style_track(h: HWND) -> AppResult<()> {
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    unsafe extern "system" fn track(
        h: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        unsafe {
            if msg == WM_PAINT {
                let _ = InvalidateRect(Some(h), None, false);
            }
            if msg == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(h, Some(track), id);
            }
            DefSubclassProc(h, msg, w, l)
        }
    }
    unsafe { SetWindowSubclass(h, Some(track), 1, 0) }
        .ok()
        .map_err(error)
}
mod mist;

#[cfg(test)]
mod caption_tests;

// Only the closed face of a CBS_DROPDOWNLIST is custom. The original combo
// still owns the popup, selection, keyboard, accessibility and IME.
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
pub(super) const COMBO: u32 = WM_APP + 1;
pub(super) const COMBO_HOT: u32 = WM_APP + 2;

pub(super) fn style_combo(hwnd: HWND) {
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(combo_proc), 1, 0);
    }
}

unsafe extern "system" fn combo_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    hot: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT | WM_PRINTCLIENT => {
                if let Ok(parent) = GetParent(h) {
                    let message = if hot != 0 { COMBO_HOT } else { COMBO };
                    let dc = if msg == WM_PAINT { 0 } else { w.0 as isize };
                    if SendMessageW(parent, message, Some(WPARAM(h.0 as _)), Some(LPARAM(dc))).0
                        != 0
                    {
                        return LRESULT(0);
                    }
                }
            }
            WM_MOUSEMOVE if hot == 0 => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    ..Default::default()
                };
                if TrackMouseEvent(&mut track).is_ok() {
                    let _ = SetWindowSubclass(h, Some(combo_proc), id, 1);
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_MOUSELEAVE => style_combo(h),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(h, Some(combo_proc), id);
            }
            _ => {}
        }
        let result = DefSubclassProc(h, msg, w, l);
        if matches!(
            msg,
            WM_MOUSELEAVE | WM_SETFOCUS | WM_KILLFOCUS | CB_SETCURSEL | WM_ENABLE
        ) {
            let _ = InvalidateRect(Some(h), None, false);
        }
        result
    }
}

pub(super) struct Combo<'a> {
    pub buffer: &'a Buffer,
    pub dpi: i32,
    pub palette: Palette,
    pub body: &'a Font,
    pub icon: &'a Font,
    pub backdrop: u32,
}

impl Combo<'_> {
    pub fn paint(&self, h: HWND, print: HDC, hot: bool) -> bool {
        unsafe {
            let mut r = RECT::default();
            if GetClientRect(h, &mut r).is_err() || r.right == 0 || r.bottom == 0 {
                return false;
            }
            let mut text = [0; 260];
            let n = GetWindowTextW(h, &mut text);
            let title = String::from_utf16_lossy(&text[..n as usize]);
            let enabled = IsWindowEnabled(h).as_bool();
            let focused = GetFocus() == h;
            let mut ps = PAINTSTRUCT::default();
            let dc = if print.is_invalid() {
                BeginPaint(h, &mut ps)
            } else {
                print
            };
            let drawn = self
                .buffer
                .paint(dc, r, |image| {
                    let a = self.palette;
                    let mut c = Canvas {
                        image,
                        dpi: self.dpi,
                        colors: a,
                    };
                    let ink = if !enabled {
                        a.disabled
                    } else if hot {
                        a.accent
                    } else {
                        a.ink
                    };
                    c.fill(r, self.backdrop, 0);
                    c.field(r, enabled, focused, false);
                    if enabled && hot {
                        c.fill(inset(r, c.px(2)), a.hover, c.px(a.corner() - 2));
                    }
                    c.text(
                        rect(c.px(10), 0, r.right - c.px(28), r.bottom),
                        &title,
                        self.body,
                        ink,
                        DT_LEFT,
                    );
                    c.text(
                        rect(r.right - c.px(26), 0, r.right - c.px(6), r.bottom),
                        "\u{e70d}",
                        self.icon,
                        ink,
                        DT_CENTER,
                    );
                })
                .is_ok();
            if print.is_invalid() {
                let _ = EndPaint(h, &ps);
            }
            drawn
        }
    }
}

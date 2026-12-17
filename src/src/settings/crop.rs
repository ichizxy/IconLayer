//! One modal draft shared by the global and container editors. Only the
//! caller's outer Save commits the returned parameters.
use super::{
    frame,
    theme::{self, Button, Canvas, Controls, Palette},
};
use crate::text::Font;
use crate::{AppResult, pixels::Image, render::icon_style};
use desktop_settings::icons::{Crop, Shape};
use std::cell::Cell;
use std::cell::OnceCell;
use windows::Win32::System::SystemServices::SS_OWNERDRAW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::core::PCWSTR;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::*, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
    },
    core::HSTRING,
};

const TITLE: i32 = 7;
const PREVIEW: i32 = 8;
const RESET: i32 = 9;
const FIRST: i32 = 10;
const NAMES: [&str; 5] = ["圆角大小", "裁剪范围", "图案缩放", "水平位置", "垂直位置"];

pub(super) fn artwork() -> Image {
    const SIDE: usize = 192;
    let mut art = Image {
        w: SIDE as _,
        h: SIDE as _,
        data: vec![0; SIDE * SIDE],
    };
    for (i, p) in art.data.iter_mut().enumerate() {
        let x = (i % SIDE) as i32;
        let y = (i / SIDE) as i32;
        *p = if (x - 132).pow(2) + (y - 56).pow(2) <= 400 {
            0xffffdf81
        } else if y > 160 - (x - 96).abs() / 2 {
            0xff2045a6
        } else if y > 96 + (x - 64).abs() * 2 / 3 {
            0xffe5faff
        } else if y > 120 + (x - 152).abs() / 2 {
            0xff6bc7de
        } else {
            0xff2875e0 + ((y as u32 / 6) << 8)
        };
    }
    art
}

// Standard DLGTEMPLATE with a native tab order, DPI-scaled dialog units,
// arrow keys, capture, accessible control names, Enter and Escape.
fn template(shape: Shape) -> Vec<u32> {
    let style = frame::STYLE.0 | (DS_SETFONT | DS_CENTER) as u32;
    let mut v = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        20,
        0,
        0,
        270,
        220,
        0,
        0,
    ];
    let name = match shape {
        Shape::Circle => "圆形",
        Shape::Rounded => "圆角",
        Shape::Square => "方形",
        Shape::Original => "原始",
    };
    let title = format!("调整图标 · {name}");
    v.extend(title.encode_utf16().chain([0, 10]));
    v.extend("Microsoft YaHei UI".encode_utf16().chain([0]));
    let mut item = |class: u16, id: i32, x, y, w, h, extra: u32, label: &str| {
        if v.len() % 2 != 0 {
            v.push(0)
        }
        let style = (WS_CHILD | WS_VISIBLE).0 | extra;
        v.extend([
            style as u16,
            (style >> 16) as u16,
            0,
            0,
            x,
            y,
            w,
            h,
            id as u16,
        ]);
        if class == 0 {
            v.extend("msctls_trackbar32".encode_utf16().chain([0]))
        } else {
            v.extend([0xffff, class])
        }
        v.extend(label.encode_utf16().chain([0, 0]));
    };
    item(0x82, TITLE, 10, 0, 210, 22, SS_OWNERDRAW.0, &title);
    item(0x82, PREVIEW, 10, 24, 250, 58, SS_OWNERDRAW.0, "裁剪预览");
    for (i, title) in NAMES.iter().enumerate() {
        let y = 87 + i as u16 * 19;
        let id = FIRST + i as i32;
        item(0x82, 30 + id, 12, y, 53, 18, SS_OWNERDRAW.0, title);
        item(0, id, 65, y, 150, 18, WS_TABSTOP.0 | TBS_NOTICKS, title);
        item(0x82, 10 + id, 216, y, 42, 18, SS_OWNERDRAW.0, "");
    }
    item(0x80, RESET, 10, 189, 56, 21, WS_TABSTOP.0, "还原");
    item(
        0x80,
        IDOK.0,
        144,
        189,
        55,
        21,
        WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
        "确定",
    );
    item(0x80, IDCANCEL.0, 205, 189, 55, 21, WS_TABSTOP.0, "取消");
    v.chunks(2)
        .map(|s| u32::from(s[0]) | (u32::from(*s.get(1).unwrap_or(&0)) << 16))
        .collect()
}

struct Chrome {
    dpi: i32,
    body: Font,
    heading: Font,
    motion: Controls,
}

fn label(h: HWND) -> String {
    let mut text = [0; 64];
    let n = unsafe { GetWindowTextW(h, &mut text) };
    String::from_utf16_lossy(&text[..n as usize])
}

struct Editor {
    colors: Palette,
    chrome: OnceCell<Chrome>,
    shape: Shape,
    inherited: Crop,
    local: Cell<Option<Crop>>,
    art: Image,
    buffer: theme::Buffer,
}
impl Editor {
    fn init(&self, h: HWND) -> AppResult<()> {
        let dpi = unsafe { GetDpiForWindow(h) } as i32;
        let ty = self.colors.design.definition().typography;
        let name = HSTRING::from(ty.family);
        let font =
            |size, weight| theme::font((size * dpi + 48) / 96, weight, PCWSTR(name.as_ptr()));
        let motion = Controls::new(h, self.colors.contrast);
        motion.set_design(self.colors.design);
        let _ = self.chrome.set(Chrome {
            dpi,
            motion,
            body: font(ty.body, 400)?,
            heading: font(ty.heading, 600)?,
        });
        frame::arrange(h, dpi)?;
        self.update(h, true)
    }
    fn control(&self, c: &Chrome, d: &NMCUSTOMDRAW) -> bool {
        let id = d.hdr.idFrom as i32;
        let a = self.colors;
        if id == frame::CLOSE {
            return frame::paint(d, &self.buffer, &c.motion, c.dpi, a);
        }
        let mut r = RECT::default();
        if unsafe { GetClientRect(d.hdr.hwndFrom, &mut r) }.is_err() {
            return false;
        }
        self.buffer
            .paint(d.hdc, r, |image| {
                let mut b = Canvas {
                    image,
                    dpi: c.dpi,
                    colors: a,
                };
                b.fill(r, a.paper, 0);
                if (FIRST..FIRST + 5).contains(&id) {
                    if b.slider(r, d, &c.motion).focused {
                        b.focus(r, false);
                    }
                } else {
                    let kind = match id {
                        RESET => Button::Link,
                        n if n == IDOK.0 => Button::Primary,
                        _ => Button::Secondary,
                    };
                    b.button(
                        r,
                        c.motion.button(d, false),
                        kind,
                        &label(d.hdr.hwndFrom),
                        &c.body,
                        &c.body,
                    );
                }
            })
            .is_ok()
    }
    fn value(&self) -> Crop {
        self.local.get().unwrap_or(self.inherited)
    }
    fn update(&self, h: HWND, initialize: bool) -> AppResult<()> {
        self.refresh(h, initialize, None)
    }
    fn refresh(&self, h: HWND, initialize: bool, changed: Option<usize>) -> AppResult<()> {
        for (i, n) in self.value().values().into_iter().enumerate() {
            if changed.is_some_and(|index| index != i) {
                continue;
            }
            let id = FIRST + i as i32;
            let (lo, hi) = Crop::LIMITS[i];
            let active = i != 0 || self.shape == Shape::Rounded;
            unsafe {
                let track = GetDlgItem(Some(h), id).map_err(crate::shell::error)?;
                if initialize {
                    theme::style_track(track)?;
                    SendMessageW(track, TBM_SETRANGEMIN, None, Some(LPARAM(lo as _)));
                    SendMessageW(track, TBM_SETRANGEMAX, None, Some(LPARAM(hi as _)));
                    let _ = EnableWindow(track, active);
                }
                if SendMessageW(track, WM_USER, None, None).0 != n as isize {
                    SendMessageW(track, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(n as _)));
                }
                let label = if !active {
                    "—".into()
                } else if i == 0 {
                    format!("{n} DIP")
                } else {
                    format!("{n}%")
                };
                SetDlgItemTextW(h, id + 10, &HSTRING::from(label)).map_err(crate::shell::error)?;
            }
        }
        unsafe {
            let preview = GetDlgItem(Some(h), PREVIEW).map_err(crate::shell::error)?;
            let _ = InvalidateRect(Some(preview), None, false);
        }
        Ok(())
    }
    fn paint(&self, c: &Chrome, d: &DRAWITEMSTRUCT) -> AppResult<()> {
        let r = d.rcItem;
        self.buffer.paint(d.hDC, r, |dib| {
            let a = self.colors;
            let mut b = Canvas {
                image: dib,
                dpi: c.dpi,
                colors: a,
            };
            b.fill(r, a.paper, 0);
            let id = d.CtlID as i32;
            if id != PREVIEW {
                let value = (20..25).contains(&id);
                let inactive = matches!(id, 20 | 40) && self.shape != Shape::Rounded;
                let ink = if inactive {
                    a.disabled
                } else if value {
                    a.accent
                } else {
                    a.ink
                };
                b.text(
                    r,
                    &label(d.hwndItem),
                    if id == TITLE { &c.heading } else { &c.body },
                    ink,
                    if value { DT_RIGHT } else { DT_LEFT },
                );
                return;
            }
            b.fill(r, a.soft, 14 * c.dpi / 96);
            let w = r.right - r.left;
            let h = r.bottom - r.top;
            let area = ui_core::Rect {
                left: 0,
                top: 0,
                right: dib.w,
                bottom: dib.h,
            };
            let mut out = ui_core::raster::Paint::new(area, area, dib.pixels());

            let side = h * 4 / 5;
            let x = (w - side) / 2;
            let y = (h - side) / 2;
            let target = ui_core::Rect {
                left: x,
                top: y,
                right: x + side,
                bottom: y + side,
            };
            let art = icon_style::crop(&self.art, self.shape, self.value(), 96, 48);
            out.smooth_icon(art.view(), target, 255);
        })
    }
}
#[cfg(test)]
thread_local! {pub(crate) static PROBE:Cell<Option<i32>>=const{Cell::new(None)};}
#[cfg(test)]
fn probe(h: HWND, action: i32) -> AppResult<()> {
    unsafe {
        for (i, v) in [13, 76, 143, -17, 12].into_iter().enumerate() {
            let track = GetDlgItem(Some(h), FIRST + i as i32).map_err(crate::shell::error)?;
            if i == 0
                && !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(track).as_bool()
            {
                continue;
            }
            SendMessageW(track, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(v)));
            SendMessageW(h, WM_HSCROLL, None, Some(LPARAM(track.0 as _)));
        }
        if action == RESET {
            SendMessageW(h, WM_COMMAND, Some(WPARAM(RESET as usize)), None);
        }
        if (action == IDOK.0 || action == frame::CLOSE)
            && let Some(dir) = std::env::var_os("ICON_LAYER_SETTINGS_CAPTURE")
        {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).map_err(crate::shell::error)?;
            let mut dib = crate::pixels::Dib::new(r.right - r.left, r.bottom - r.top)?;
            SendMessageW(
                h,
                WM_PRINT,
                Some(WPARAM(dib.dc.0 as usize)),
                Some(LPARAM(
                    (PRF_CLIENT | PRF_CHILDREN | PRF_ERASEBKGND | PRF_NONCLIENT) as _,
                )),
            );
            let f = std::fs::File::create_new(std::path::Path::new(&dir).join(
                if action == frame::CLOSE {
                    "adjust-dark.png"
                } else {
                    "adjust.png"
                },
            ))
            .map_err(|e| e.to_string())?;
            dib.image().write(f)?;
        }
        let id = if action == RESET { IDOK.0 } else { action };
        SendMessageW(h, WM_COMMAND, Some(WPARAM(id as usize)), None);
    }
    Ok(())
}
unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(h, GWLP_USERDATA, l.0);
        }
        let Some(e) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Editor).as_ref() else {
            return 0;
        };
        if let Some(c) = e.chrome.get() {
            if c.motion.message(msg, w) {
                return 1;
            }
            match msg {
                WM_CTLCOLORDLG | WM_CTLCOLORSTATIC => {
                    SetDCBrushColor(HDC(w.0 as _), theme::rgb(e.colors.paper));
                    return GetStockObject(DC_BRUSH).0 as isize;
                }
                WM_NCHITTEST => {
                    SetWindowLongPtrW(
                        h,
                        WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as _),
                        frame::hit(h, l, c.dpi).0,
                    );
                    return 1;
                }
                WM_NOTIFY if l.0 != 0 && (*(l.0 as *const NMHDR)).code == NM_CUSTOMDRAW => {
                    let draw = &*(l.0 as *const NMCUSTOMDRAW);
                    if draw.dwDrawStage == CDDS_PREPAINT && e.control(c, draw) {
                        SetWindowLongPtrW(
                            h,
                            WINDOW_LONG_PTR_INDEX(DWLP_MSGRESULT as _),
                            CDRF_SKIPDEFAULT as _,
                        );
                        return 1;
                    }
                }
                _ => {}
            }
        }
        let result = match msg {
            WM_INITDIALOG => {
                #[cfg(test)]
                if let Some(action) = PROBE.take() {
                    let _ = PostMessageW(Some(h), WM_APP + 29, WPARAM(action as usize), LPARAM(0));
                }
                e.init(h)
            }
            #[cfg(test)]
            m if m == WM_APP + 29 => probe(h, w.0 as i32),
            WM_DRAWITEM if let Some(c) = e.chrome.get() => {
                e.paint(c, &*(l.0 as *const DRAWITEMSTRUCT))
            }
            WM_HSCROLL if l.0 != 0 => {
                let track = HWND(l.0 as _);
                let index = (GetDlgCtrlID(track) - FIRST) as usize;
                let mut values = e.value().values();
                if index >= values.len() {
                    return 0;
                }
                let value = SendMessageW(track, WM_USER, None, None).0 as i32;
                if values[index] == value {
                    return 1;
                }
                values[index] = value;
                e.local.set(Crop::from_values(values));
                e.refresh(h, false, Some(index))
            }
            WM_CLOSE | WM_COMMAND if msg == WM_CLOSE || w.0 as i32 == frame::CLOSE => {
                let _ = EndDialog(h, IDCANCEL.0 as _);
                return 1;
            }
            WM_COMMAND if w.0 as i32 == RESET => {
                e.local.set(None);
                e.update(h, false)
            }
            WM_COMMAND if [IDOK.0, IDCANCEL.0].contains(&(w.0 as i32)) => {
                let _ = EndDialog(h, w.0 as isize);
                return 1;
            }
            _ => return 0,
        };
        if result.is_err() {
            let _ = EndDialog(h, -1);
        }
        1
    }
}
pub(super) fn edit(
    owner: HWND,
    colors: Palette,
    shape: Shape,
    inherited: Crop,
    local: Option<Crop>,
) -> AppResult<Option<Crop>> {
    let editor = Editor {
        colors,
        chrome: OnceCell::new(),
        shape,
        inherited,
        local: Cell::new(local),
        art: artwork(),
        buffer: Default::default(),
    };
    let ui = template(shape);
    let result = unsafe {
        DialogBoxIndirectParamW(
            None,
            ui.as_ptr().cast(),
            Some(owner),
            Some(procedure),
            LPARAM((&raw const editor) as isize),
        )
    };
    match MESSAGEBOX_RESULT(result as i32) {
        IDOK => Ok(editor.local.get()),
        IDCANCEL => Ok(local),
        _ => Err("无法打开图标调整窗口".into()),
    }
}

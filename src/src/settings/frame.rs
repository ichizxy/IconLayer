//! Fixed-size windows. A borderless popup has no system caption or
//! frame insets: the measured work area and the actual client share units.
//! Keep the window text and a real push button for native accessibility.
use super::theme::{Buffer, Canvas, Controls, Palette, inset, mix};
use crate::{AppResult, shell::error};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{InvalidateRect, ScreenToClient},
        UI::{
            Controls::{NMCUSTOMDRAW, WC_BUTTON},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

mod drag;
pub(super) use drag::CaptionDrag;
#[cfg(test)]
pub(super) mod tests;

pub(crate) const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_POPUP.0 | WS_SYSMENU.0 | WS_CLIPCHILDREN.0);
pub(crate) const EXTRA: WINDOW_EX_STYLE = WS_EX_APPWINDOW;

pub(crate) const HEADER: i32 = 48;
pub(crate) const CLOSE: i32 = 0x4F00;
pub(crate) const MINIMIZE: i32 = CLOSE + 1;

fn px(dip: i32, dpi: i32) -> i32 {
    (dip * dpi + 48) / 96
}

pub(crate) fn caption_button(width: i32, dpi: i32, id: i32) -> RECT {
    let size = px(36, dpi).max(1);
    let right = width - px(10, dpi) - if id == MINIMIZE { size } else { 0 };
    let top = (px(HEADER, dpi) - size) / 2;
    super::theme::rect(right - size, top, right, top + size)
}

/// Call after laying out the page, including after each DPI change.
/// Use its fitted DPI, which may be smaller than the monitor's.
pub(crate) fn arrange(hwnd: HWND, dpi: i32) -> AppResult<()> {
    let mut client = RECT::default();
    unsafe {
        GetClientRect(hwnd, &mut client).map_err(error)?;
        let button = match GetDlgItem(Some(hwnd), CLOSE) {
            Ok(button) => button,
            Err(_) => CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                WC_BUTTON,
                w!("关闭"),
                WS_CHILD | WS_TABSTOP | WS_GROUP,
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(CLOSE as _)),
                None,
                None,
            )
            .map_err(error)?,
        };
        let r = caption_button(client.right, dpi, CLOSE);
        SetWindowPos(
            button,
            None,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        )
        .map_err(error)?;
        let _ = InvalidateRect(Some(button), None, false);
    }
    Ok(())
}

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

/// Keep native non-client hit testing, activation and system-menu behavior.
/// Child windows own their complete hit areas, including the close button.
pub(crate) fn hit(hwnd: HWND, l: LPARAM, dpi: i32) -> LRESULT {
    let mut p = point(l);
    unsafe {
        if ScreenToClient(hwnd, &mut p).as_bool()
            && (0..px(HEADER, dpi)).contains(&p.y)
            && ChildWindowFromPointEx(hwnd, p, CWP_SKIPINVISIBLE) == hwnd
        {
            return LRESULT(HTCAPTION as _);
        }
    }
    LRESULT(HTCLIENT as _)
}

/// NM_CUSTOMDRAW, CDDS_PREPAINT. Share the dialog's buffer and frame clock.
pub(crate) fn paint(
    d: &NMCUSTOMDRAW,
    buffer: &Buffer,
    motion: &Controls,
    dpi: i32,
    colors: Palette,
) -> bool {
    let mut r = RECT::default();
    if unsafe { GetClientRect(d.hdr.hwndFrom, &mut r) }.is_err() {
        return false;
    }
    let state = motion.button(d, false);
    let heat = (state.heat * 255.).clamp(0., 255.) as u32;
    let press = state.press.clamp(0., 1.);
    let inverse = colors.contrast && state.hot;
    let (face, ink) = if inverse {
        (colors.blue, colors.on_blue)
    } else {
        let tint = mix(colors.hover, colors.active, (255. * press) as u32);
        (
            mix(colors.paper, tint, heat),
            mix(colors.ink, colors.accent, heat),
        )
    };
    buffer
        .paint(d.hdc, r, |image| {
            let mut b = Canvas { image, dpi, colors };
            b.fill(r, colors.paper, 0);
            b.fill(inset(r, px(1, dpi)), face, px(11, dpi));

            // Distance to the nearest arm of × or –; round ends and a
            // fractional edge keep the × symmetric even at fractional scales.
            let scale = dpi as f64 / 96.;
            let arm = (5.25 - 0.6 * press) * scale;
            let pad = 0.5 + 0.85 * scale;
            let stride = b.image.w;
            let pixels = b.image.pixels();
            for y in 0..r.bottom {
                let dy = (y as f64 + 0.5 - r.bottom as f64 / 2.).abs();
                if dy > arm + pad {
                    continue;
                }
                for x in 0..r.right {
                    let dx = (x as f64 + 0.5 - r.right as f64 / 2.).abs();
                    let (x0, y0) = if d.hdr.idFrom == MINIMIZE as usize {
                        (dx.min(arm), 0.)
                    } else {
                        let t = ((dx + dy) * 0.5).min(arm);
                        (t, t)
                    };
                    let alpha = pad - ((dx - x0).powi(2) + (dy - y0).powi(2)).sqrt();
                    if alpha > 0. {
                        pixels[(y * stride + x) as usize] =
                            mix(face, ink, (alpha.min(1.) * 255.).round() as u32);
                    }
                }
            }
            if state.focused {
                b.focus(r, inverse);
            }
        })
        .is_ok()
}

//! Paint only the on-screen samples while dragging. The checkerboard and
//! desktop swatch are composited here; neither enters the saved icon.
use super::*;
use crate::pixels::{Dib, over};

fn mix(a: u32, b: u32, t: u32) -> u32 {
    let pair = |a: u32, b: u32| -> u32 {
        (((a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t) >> 8) & 0xff00ff
    };
    pair(a, b) | pair(a >> 8, b >> 8) << 8
}

fn sample(src: &Image, crop: Crop, dst: &mut Dib, frame: RECT, tile: i32, mask: bool) {
    let side = (frame.right - frame.left) as i64;
    // Map pixel centers. Interpolate premultiplied channels so transparent
    // edges never pick up an opaque black fringe.
    let axis = |offset: i32, start: i32, limit: i32| {
        // On magnification the first/last tap must stay within the chosen
        // square, even when zooming all the way to one source pixel.
        let (low, high) = if (0..side).contains(&(offset as i64)) {
            (start, start + crop.side - 1)
        } else {
            (0, limit - 1)
        };
        let p = (start as i64 * 256 + (2 * offset as i64 + 1) * 128 * crop.side as i64 / side - 128)
            .clamp(low as i64 * 256, high as i64 * 256) as usize;
        (p >> 8, ((p >> 8) + 1).min(high as usize), (p & 255) as u32)
    };
    let xs: Vec<_> = (0..dst.w)
        .map(|x| axis(x - frame.left, crop.left, src.w))
        .collect();
    let stride = dst.w as usize;
    let edge = |d: i32, margin: i32| (d as i64 * crop.side as i64) < -(margin as i64 * side);
    for (y, row) in dst.pixels().chunks_exact_mut(stride).enumerate() {
        let y = y as i32;
        let (y0, y1, ty) = axis(y - frame.top, crop.top, src.h);
        let beyond_y = edge(y - frame.top, crop.top)
            || edge(frame.bottom - 1 - y, src.h - crop.top - crop.side);
        for (i, p) in row.iter_mut().enumerate() {
            let x = i as i32;
            let outside =
                !((frame.left..frame.right).contains(&x) && (frame.top..frame.bottom).contains(&y));
            if tile == 0 && outside {
                continue;
            }
            if tile != 0 {
                *p = if (y / tile + x / tile) % 2 == 0 {
                    0xfff6f7fa
                } else {
                    0xffe4e8ef
                };
            }
            if !beyond_y
                && !edge(x - frame.left, crop.left)
                && !edge(frame.right - 1 - x, src.w - crop.left - crop.side)
            {
                let (x0, x1, tx) = xs[i];
                let pixel = |line| {
                    let j = line * src.w as usize;
                    mix(src.data[j + x0], src.data[j + x1], tx)
                };
                *p = over(*p, mix(pixel(y0), pixel(y1), ty));
            }
            if mask && outside {
                *p = mix(*p, 0xff101825, 150);
            }
        }
    }
}

fn fill(dc: HDC, r: RECT, color: u32) {
    unsafe {
        SetDCBrushColor(dc, COLORREF(color.swap_bytes() >> 8));
        FillRect(dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
    }
}

fn frame(dib: &mut Dib, r: RECT, layout: Layout, dragging: bool, focused: bool) {
    let width = dib.w as usize;
    let data = dib.pixels();
    let edge = layout.px(3).max(2);
    let corner = layout.px(16);
    let side = r.right - r.left;
    for y in 0..side {
        for x in 0..side {
            let a = x.min(side - 1 - x);
            let b = y.min(side - 1 - y);
            let p = &mut data[(y + r.top) as usize * width + (x + r.left) as usize];
            if a.min(b) == 0 || a.min(b) < edge && a.max(b) < corner {
                *p = 0xffffffff;
            } else if a.min(b) == 1 {
                *p = mix(*p, 0xff000000, 75);
            } else if dragging && (a == side / 3 || b == side / 3) {
                *p = mix(*p, 0xffffffff, 130);
            }
        }
    }
    if focused && !dragging {
        let focus = rect(3, 3, dib.w - 3, dib.h - 3);
        unsafe {
            let _ = DrawFocusRect(dib.dc, &focus);
        }
    }
}

fn text(dc: HDC, mut r: RECT, value: &str, font: HFONT, color: COLORREF, align: DRAW_TEXT_FORMAT) {
    unsafe {
        let saved = SaveDC(dc);
        SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut value.encode_utf16().collect::<Vec<_>>(),
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | align,
        );
        let _ = RestoreDC(dc, saved);
    }
}

impl Dialog<'_> {
    // Keep actual Button HWNDs, including their hit testing and names. Use
    // the same primary action and outline style as the settings editor.
    pub fn button(&self, draw: &NMCUSTOMDRAW) -> bool {
        use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
        let id = draw.hdr.idFrom as i32;
        if draw.dwDrawStage != CDDS_PREPAINT
            || !matches!(
                id,
                SELECT | RESET | RESTORE | CLEAN | CONFIRM | SAVE | CANCEL
            )
        {
            return false;
        }
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        unsafe {
            if SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cbSize,
                Some((&raw mut hc).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_err()
                || hc.dwFlags.contains(HCF_HIGHCONTRASTON)
                || GetSysColor(COLOR_WINDOW) != 0xffffff
            {
                return false;
            }
            let button = draw.hdr.hwndFrom;
            let dc = draw.hdc;
            let hot = draw.uItemState.contains(CDIS_HOT);
            let down = draw.uItemState.contains(CDIS_SELECTED);
            let primary = matches!(id, SAVE | CONFIRM) || id == SELECT && !self.editable();
            let (bg, border, ink) = if !IsWindowEnabled(button).as_bool() {
                (0xf4f6f8, 0xe3e7ed, 0x8a95a2)
            } else if primary {
                let blue = if down {
                    0x124b8a
                } else if hot {
                    0x216fc9
                } else {
                    0x1763ba
                };
                (blue, blue, 0xffffff)
            } else if hot || down {
                (if down { 0xdbeafa } else { 0xeff5fe }, 0x70a2da, 0x154e92)
            } else {
                (0xffffff, 0xc8d1db, 0x1b2532)
            };
            let rgb = |c: u32| COLORREF(c.swap_bytes() >> 8);
            let saved = SaveDC(dc);
            let r = draw.rc;
            fill(dc, r, 0xffffff);
            SelectObject(dc, GetStockObject(DC_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCPenColor(dc, rgb(border));
            SetDCBrushColor(dc, rgb(bg));
            let radius = self.layout.get().px(10);
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
            let mut label = [0u16; 32];
            let len = GetWindowTextW(button, &mut label) as usize;
            text(
                dc,
                r,
                &String::from_utf16_lossy(&label[..len]),
                self.font.borrow().0,
                rgb(ink),
                DT_CENTER,
            );
            if GetFocus() == button
                && send(button, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0
            {
                let _ = DrawFocusRect(dc, &rect(r.left + 4, r.top + 4, r.right - 4, r.bottom - 4));
            }
            let _ = RestoreDC(dc, saved);
            true
        }
    }

    fn draw(&self, hwnd: HWND, dc: HDC) -> AppResult<()> {
        let layout = self.layout.get();
        let image = self.image.borrow();
        let crop = self.crop.get();
        if hwnd != self.hwnd {
            let r = layout.at(STAGE);
            let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
            let area = layout.frame();
            let editing = self.editable();
            sample(&image, crop, &mut dib, area, layout.px(10).max(1), editing);
            if editing {
                frame(
                    &mut dib,
                    area,
                    layout,
                    self.drag.get().is_some(),
                    unsafe { GetFocus() } == hwnd,
                );
            }
            return unsafe { BitBlt(dc, 0, 0, dib.w, dib.h, Some(dib.dc), 0, 0, SRCCOPY) }
                .map_err(error);
        }

        let font = self.font.borrow().0;
        let paper = unsafe { GetSysColor(COLOR_WINDOW) }.swap_bytes() >> 8;
        let ink = COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) });
        fill(dc, layout.at(0), paper);
        if self.prompt.get().is_some() {
            return Ok(());
        }
        let footer = layout.at(FOOTER);
        fill(
            dc,
            rect(0, footer.top, footer.right, footer.top + 1),
            unsafe { GetSysColor(COLOR_3DFACE) }.swap_bytes() >> 8,
        );
        if self.restore.get() {
            text(dc, layout.at(RESTORE), "恢复原图标？", font, ink, DT_LEFT);
        }
        let r = layout.at(PREVIEW);
        let mut dib = Dib::new(r.right - r.left, r.bottom - r.top)?;
        let (w, h) = (dib.w, dib.h);
        let radius = layout.px(8);
        for (i, p) in dib.pixels().iter_mut().enumerate() {
            let (x, y) = (i as i32 % w, i as i32 / w);
            let a = (radius - x.min(w - 1 - x)).max(0);
            let b = (radius - y.min(h - 1 - y)).max(0);
            *p = if a * a + b * b > radius * radius {
                paper
            } else {
                mix(
                    0xff213058,
                    0xff6395af,
                    (256 * (x + 2 * y) / (w + 2 * h)) as u32,
                )
            };
        }
        let side = layout.px(56).min(w.min(h) * 3 / 4);
        let (x, y) = ((w - side) / 2, (h - side) / 2);
        sample(
            &image,
            crop,
            &mut dib,
            rect(x, y, x + side, y + side),
            0,
            false,
        );
        unsafe { BitBlt(dc, r.left, r.top, w, h, Some(dib.dc), 0, 0, SRCCOPY) }.map_err(error)?;
        let r = layout.at(PERCENT);
        let color = if self.editable() {
            ink
        } else {
            COLORREF(unsafe { GetSysColor(COLOR_GRAYTEXT) })
        };
        text(dc, r, "缩放", font, color, DT_LEFT);
        let percent = ((image.w.min(image.h) as f64 / crop.side as f64) * 100.).round() as i32;
        text(dc, r, &format!("{percent}%"), font, color, DT_RIGHT);
        Ok(())
    }

    pub fn paint(&self, hwnd: HWND, msg: u32, w: WPARAM) -> LRESULT {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = if msg == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                HDC(w.0 as _)
            };
            let result = self.draw(hwnd, dc);
            if msg == WM_PAINT {
                let _ = EndPaint(hwnd, &ps);
            }
            if let Err(e) = result {
                self.finish(Err(e));
            }
            LRESULT(0)
        }
    }
}

#[test]
fn preview_does_not_sample_outside_a_one_pixel_crop() -> AppResult<()> {
    let mut src = Image {
        w: 3,
        h: 3,
        data: vec![0xff000000; 9],
    };
    src.data[4] = 0xff7699ff;
    let mut dib = Dib::new(16, 16)?;
    sample(
        &src,
        Crop {
            left: 1,
            top: 1,
            side: 1,
        },
        &mut dib,
        rect(0, 0, 16, 16),
        0,
        false,
    );
    assert!(dib.pixels().iter().all(|&p| p == src.data[4]));
    Ok(())
}

use super::{
    Row, Style,
    layout::{Panel, Scale},
    material::{self, Plates},
};
use crate::{
    AppResult,
    pixels::{Dib, Image},
    settings::{self, MenuMaterial},
    shell::error,
    text::Font,
};
use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmIsCompositionEnabled, Gdi::*},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

#[derive(Clone, Copy)]
struct Palette {
    surface: COLORREF,
    border: COLORREF,
    line: COLORREF,
    text: COLORREF,
    icon: COLORREF,
    shortcut: COLORREF,
    disabled: COLORREF,
    hover: COLORREF,
    active: COLORREF,
    accent: COLORREF,
}

fn rgb(value: u32) -> COLORREF {
    COLORREF(value.swap_bytes() >> 8)
}

impl Palette {
    fn system() -> Self {
        let color = |id| COLORREF(unsafe { GetSysColor(id) });
        Self {
            surface: color(COLOR_MENU),
            border: color(COLOR_MENUTEXT),
            line: color(COLOR_MENUTEXT),
            text: color(COLOR_MENUTEXT),
            icon: color(COLOR_MENUTEXT),
            shortcut: color(COLOR_MENUTEXT),
            disabled: color(COLOR_GRAYTEXT),
            hover: color(COLOR_HIGHLIGHT),
            active: color(COLOR_HIGHLIGHTTEXT),
            accent: color(COLOR_HIGHLIGHTTEXT),
        }
    }

    fn normal(style: Style, material: MenuMaterial) -> Self {
        let color = |light, dark| rgb(if style == Style::Builtin { light } else { dark });
        let mut p = Self {
            surface: rgb(material::plain(style)),
            border: color(0xc8d1de, 0x4c5361),
            line: color(0xdde2e9, 0x404651),
            text: color(0x182335, 0xf4f6fa),
            icon: color(0x305982, 0xb1d3f8),
            shortcut: color(0x526176, 0xb5c0d0),
            disabled: color(0x7c8695, 0x929aa8),
            hover: color(0xe6effb, 0x343f50),
            active: color(0x123766, 0xffffff),
            accent: color(0x2266b0, 0x8cc4ff),
        };
        if material != MenuMaterial::Default {
            p.shortcut = color(0x394e64, 0xdbe6f5);
            p.disabled = color(0x647487, 0xa5b5c8);
            p.line = color(0xb1c4d3, 0x506478);
            p.hover = color(0xffffff, 0x445975);
            if material == MenuMaterial::Acrylic {
                p.hover = color(0xe1dcea, 0x56485b);
                p.line = color(0xd3cdd4, 0x5d5360);
                p.accent = color(0x6c4d8a, 0xdfc6ff);
            }
        }
        p
    }
}

pub(super) struct Skin {
    pub scale: Scale,
    pub alpha: Option<u8>,
    pub radius: i32,
    pub material: MenuMaterial,
    plates: Plates,
    palette: Palette,
    caption: Font,
    glyph: Font,
    arrow: Font,
    icons: RefCell<HashMap<usize, Option<Dib>>>,
}

/// Image::from_shell takes ownership, so pass it only our copy. Never select
/// a borrowed bitmap into a DC: it may already be in use by the provider.
fn copy_icon(bitmap: HBITMAP) -> Option<Dib> {
    let mut info = BITMAP::default();
    let size = size_of::<BITMAP>() as i32;
    if unsafe { GetObjectW(bitmap.into(), size, Some((&raw mut info).cast())) } != size
        || !(1..=512).contains(&info.bmWidth)
        || !(1..=512).contains(&info.bmHeight)
    {
        return None;
    }
    let copy =
        unsafe { CopyImage(HANDLE(bitmap.0), IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION) }.ok()?;
    if copy.0 == bitmap.0 {
        return None;
    }
    let image = Image::from_shell(HBITMAP(copy.0))?;
    let mut dib = Dib::new(image.w, image.h).ok()?;
    dib.pixels().copy_from_slice(&image.data);
    Some(dib)
}

fn font(px: i32, face: PCWSTR) -> AppResult<Font> {
    let h = unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            face,
        )
    };
    if h.is_invalid() {
        return Err("无法创建菜单字体".into());
    }
    Ok(Font(h))
}

impl Skin {
    pub fn detect(scale: Scale) -> AppResult<Self> {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let high = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                contrast.cbSize,
                Some((&raw mut contrast).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_err()
            || contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
        let composed = unsafe { DwmIsCompositionEnabled() }.is_ok_and(|v| v.as_bool());
        Self::new(scale, high, composed)
    }

    pub fn new(scale: Scale, high: bool, composed: bool) -> AppResult<Self> {
        let material = if high {
            MenuMaterial::Default
        } else {
            settings::menu_material()
        };
        let palette = if high {
            Palette::system()
        } else {
            Palette::normal(scale.style, material)
        };
        Ok(Self {
            scale,
            palette,
            material,
            plates: Plates::default(),
            alpha: (!high && composed).then_some(250),
            radius: if high { 0 } else { scale.px(8) },
            caption: font(scale.px(14), w!("Microsoft YaHei UI"))?,
            glyph: font(scale.px(15), w!("Segoe MDL2 Assets"))?,
            arrow: font(scale.px(12), w!("Segoe MDL2 Assets"))?,
            icons: RefCell::default(),
        })
    }

    fn bitmap(&self, dc: HDC, rect: RECT, row: &Row) -> bool {
        let key = row.bitmap.0 as usize;
        if row.bitmap.is_invalid() || key <= HBMMENU_POPUP_MINIMIZE.0 as usize {
            return false;
        }
        let mut icons = self.icons.borrow_mut();
        // Bound GDI usage when scrolling large, extension-provided lists.
        if icons.len() >= 128 && !icons.contains_key(&key) {
            icons.clear();
        }
        let Some(icon) = icons.entry(key).or_insert_with(|| copy_icon(row.bitmap)) else {
            return false;
        };
        let edge = icon.w.max(icon.h);
        let fit = |n: i32| ((n * self.scale.px(16) + edge / 2) / edge).max(1);
        let (w, h) = (fit(icon.w), fit(icon.h));
        let x = (rect.left + rect.right - w) / 2;
        let y = (rect.top + rect.bottom - h) / 2;
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: if row.enabled() { 255 } else { 110 },
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe { AlphaBlend(dc, x, y, w, h, icon.dc, 0, 0, icon.w, icon.h, blend) }.as_bool()
    }

    pub fn width(&self, rows: &[Row]) -> AppResult<i32> {
        let dib = Dib::new(1, 1)?;
        unsafe { SelectObject(dib.dc, self.caption.0.into()) };
        let mut largest = 0;
        for row in rows {
            let caption = width(dib.dc, &row.caption().0)?;
            let shortcut = width(dib.dc, row.parts().1)?;
            let gap = if shortcut == 0 { 0 } else { self.scale.px(26) };
            let check = if row.checked && !row.bitmap.is_invalid() {
                self.scale.px(23)
            } else {
                0
            };
            largest = largest.max(caption + gap + shortcut + check);
        }
        Ok(largest + self.scale.title() + self.scale.end())
    }

    pub fn render(&self, panel: &Panel, dib: &Dib) -> AppResult<()> {
        let dc = dib.dc;
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return Err("菜单绘制缓冲区不可用".into());
        }
        let result = self.draw(panel, dib);
        unsafe {
            let _ = RestoreDC(dc, saved);
        }
        result
    }

    fn draw(&self, panel: &Panel, dib: &Dib) -> AppResult<()> {
        let dc = dib.dc;
        let c = self.palette;
        let scale = self.scale;
        let w = dib.w;
        let h = dib.h;
        unsafe {
            SetBkMode(dc, TRANSPARENT);
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
        }
        if self.material == MenuMaterial::Default {
            fill(dc, c.border, 0, 0, w, h, 0);
            fill(dc, c.surface, 1, 1, w - 1, h - 1, (self.radius - 1).max(0));
        } else {
            self.plates
                .draw(dib, scale.style, self.material, self.radius)?;
        }
        let view = panel.viewport();
        let offset = panel.area.top;
        if panel.arrow > 0 {
            for (dir, top, symbol) in [
                (-1, scale.pad(), "\u{e70e}"),
                (1, view.bottom - offset, "\u{e70d}"),
            ] {
                let color = if panel.can_scroll(dir) {
                    c.icon
                } else {
                    c.disabled
                };
                let r = RECT {
                    left: 0,
                    right: w,
                    top,
                    bottom: top + panel.arrow,
                };
                text(dc, r, &self.arrow, color, symbol, DT_CENTER);
            }
        }
        unsafe {
            IntersectClipRect(dc, 1, view.top - offset, w - 1, view.bottom - offset);
        }
        for i in panel.visible() {
            let row = &panel.rows[i];
            let r = panel.item(i);
            let top = r.top - offset;
            let bottom = r.bottom - offset;
            if row.separator() {
                let y = (top + bottom) / 2;
                fill(dc, c.line, scale.px(11), y, w - scale.px(11), y + 1, 0);
                continue;
            }
            let hot = panel.selected == Some(i);
            if hot {
                let pad = scale.pad();
                fill(dc, c.hover, pad, top, w - pad, bottom, scale.px(5));
                let inset = scale.px(7);
                fill(
                    dc,
                    c.accent,
                    pad,
                    top + inset,
                    pad + scale.px(3),
                    bottom - inset,
                    scale.px(2),
                );
            }
            let ink = |base| {
                if !row.enabled() {
                    c.disabled
                } else if hot {
                    c.active
                } else {
                    base
                }
            };
            let rect = |left, right| RECT {
                left,
                top,
                right,
                bottom,
            };
            let slot = rect(scale.px(9), scale.px(34));
            let bitmap = self.bitmap(dc, slot, row);
            if !bitmap {
                let icon = if row.checked { "\u{e73e}" } else { &row.icon };
                text(dc, slot, &self.glyph, ink(c.icon), icon, DT_CENTER);
            }
            let (label, shortcut) = row.parts();
            let mut right = w - scale.end();
            if row.submenu() {
                text(
                    dc,
                    rect(right, w - scale.px(7)),
                    &self.arrow,
                    ink(c.text),
                    "\u{e76c}",
                    DT_CENTER,
                );
            }
            if !shortcut.is_empty() {
                let end = if row.submenu() {
                    right
                } else {
                    w - scale.px(14)
                };
                unsafe {
                    SelectObject(dc, self.caption.0.into());
                }
                let start =
                    (end - width(dc, shortcut)?).max((scale.title() + scale.px(64)).min(w / 2));
                text(
                    dc,
                    rect(start, end),
                    &self.caption,
                    ink(c.shortcut),
                    shortcut,
                    DT_RIGHT | DT_NOPREFIX,
                );
                right = start - scale.px(8);
            }
            if bitmap && row.checked {
                text(
                    dc,
                    rect(right - scale.px(20), right),
                    &self.glyph,
                    ink(c.icon),
                    "\u{e73e}",
                    DT_CENTER,
                );
                right -= scale.px(23);
            }
            text(
                dc,
                rect(scale.title(), right),
                &self.caption,
                ink(c.text),
                label,
                DT_LEFT,
            );
        }
        Ok(())
    }
}

#[test]
fn tinted_surfaces_keep_captions_and_shortcuts_legible() -> AppResult<()> {
    fn luminance(rgb: u32) -> f32 {
        let linear = |shift| {
            let v = ((rgb >> shift) & 255u32) as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(16) + 0.7152 * linear(8) + 0.0722 * linear(0)
    }
    crate::check::menus::private(|| {
        for style in [Style::Builtin, Style::Custom] {
            for material in [
                MenuMaterial::Cloud,
                MenuMaterial::Acrylic,
                MenuMaterial::Glass,
            ] {
                let palette = Palette::normal(style, material);
                let mut dib = Dib::new(312, 255)?;
                Plates::default().draw(&dib, style, material, 12)?;
                let mut min = [f32::MAX; 3];
                let inks = [palette.text, palette.shortcut, palette.disabled]
                    .map(|color| luminance(color.0.swap_bytes() >> 8));
                for row in dib.pixels().chunks_exact(312).skip(12).take(231) {
                    for &bg in &row[12..300] {
                        let paper = luminance(bg);
                        for (limit, ink) in min.iter_mut().zip(inks) {
                            *limit = limit.min((paper.max(ink) + 0.05) / (paper.min(ink) + 0.05));
                        }
                    }
                }
                println!(
                    "{style:?} {material:?} minimum caption/shortcut/disabled contrast {min:.2?}"
                );
                assert!(min[0] >= 4.5 && min[1] >= 4.5 && min[2] >= 3.);
            }
        }
        Ok(())
    })
}

#[test]
fn copying_a_shell_bitmap_preserves_alpha_and_never_consumes_the_handle() -> AppResult<()> {
    let mut source = Dib::new(2, 2)?;
    let pixels = [0x00000000, 0xff1c5894, 0x80302010, 0xffffffff];
    source.pixels().copy_from_slice(&pixels);
    let handle = source.unselect();
    for _ in 0..2 {
        let mut icon = copy_icon(handle).ok_or("无法复制菜单位图")?;
        assert_eq!(icon.pixels(), &pixels);
    }
    assert_eq!(source.pixels(), &pixels);
    Ok(())
}

fn width(dc: HDC, value: &str) -> AppResult<i32> {
    if value.is_empty() {
        return Ok(0);
    }
    let mut size = SIZE::default();
    unsafe { GetTextExtentPoint32W(dc, &value.encode_utf16().collect::<Vec<_>>(), &mut size) }
        .ok()
        .map_err(error)?;
    Ok(size.cx)
}

fn text(dc: HDC, mut r: RECT, font: &Font, color: COLORREF, s: &str, align: DRAW_TEXT_FORMAT) {
    if s.is_empty() || r.left >= r.right {
        return;
    }
    unsafe {
        SelectObject(dc, font.0.into());
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut s.encode_utf16().collect::<Vec<_>>(),
            &mut r,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | align,
        );
    }
}

fn fill(dc: HDC, color: COLORREF, x: i32, y: i32, right: i32, bottom: i32, radius: i32) {
    unsafe {
        SetDCBrushColor(dc, color);
        if radius == 0 {
            FillRect(
                dc,
                &RECT {
                    left: x,
                    top: y,
                    right,
                    bottom,
                },
                HBRUSH(GetStockObject(DC_BRUSH).0),
            );
        } else {
            let _ = RoundRect(dc, x, y, right + 1, bottom + 1, 2 * radius, 2 * radius);
        }
    }
}

//! Draw only the chrome and miniature previews. All interactive rectangles
//! are real HWNDs; the system still owns focus, toggles and keyboard input.
use super::*;
use crate::{
    menu::presenter::{self, Style},
    pixels::Dib,
    text::{Font, LabelFont},
};
use layout::rect;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};

const PAPER: u32 = 0xffffff;
const BG: u32 = 0xf5f6f8;
const INK: u32 = 0x1b2532;
const MUTED: u32 = 0x546274;
const BORDER: u32 = 0xdce1e7;
const HOVER: u32 = 0xeff4fc;
const BLUE: u32 = 0x1763ba;

pub(super) struct Look {
    pub layout: Layout,
    pub body: Font,
    heading: Font,
    icon: Font,
    sample: Font,
    sample_icon: Font,
    label: Font,
    pub contrast: bool,
}

fn rgb(color: u32) -> COLORREF {
    COLORREF(color.swap_bytes() >> 8)
}

fn inset(r: RECT, x: i32, y: i32) -> RECT {
    rect(r.left + x, r.top + y, r.right - x, r.bottom - y)
}

fn system(index: SYS_COLOR_INDEX) -> u32 {
    unsafe { GetSysColor(index).swap_bytes() >> 8 }
}

impl Look {
    pub fn folder(&self, item: &NMCUSTOMDRAW, r: RECT, muted: bool) {
        let dc = item.hdc;
        let tree = item.hdr.hwndFrom;
        let target =
            send(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE as usize, 0) == item.dwItemSpec as isize;
        let x = r.left;
        let y = (r.top + r.bottom) / 2;
        let px = |n| self.layout.px(n);
        unsafe {
            let saved = SaveDC(dc);
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            if target {
                let mut area = item.rc;
                SetDCBrushColor(
                    dc,
                    if self.contrast {
                        GetTextColor(dc)
                    } else {
                        rgb(BLUE)
                    },
                );
                FrameRect(dc, &area, brush);
                area = inset(area, 1, 1);
                FrameRect(dc, &area, brush);
            }
            let (back, face) = if self.contrast {
                (GetTextColor(dc), GetTextColor(dc))
            } else if muted {
                (rgb(0x939eac), rgb(0xb3bdc8))
            } else {
                (rgb(0xcd840c), rgb(0xf8bb3d))
            };
            SelectObject(dc, GetStockObject(NULL_PEN));
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SetDCBrushColor(dc, back);
            let block = |top, right, bottom| {
                let _ = RoundRect(
                    dc,
                    x + px(5),
                    y + top,
                    x + px(right),
                    y + bottom,
                    px(3),
                    px(3),
                );
            };
            block(-px(6), 12, px(1));
            block(-px(4), 21, px(6));
            SetDCBrushColor(dc, face);
            block(-px(2), 21, px(6));
            let _ = RestoreDC(dc, saved);
        }
    }

    pub fn note_color(&self) -> COLORREF {
        if self.contrast {
            COLORREF(unsafe { GetSysColor(COLOR_WINDOWTEXT) })
        } else {
            rgb(MUTED)
        }
    }

    pub fn ink(&self) -> COLORREF {
        rgb(if self.contrast {
            system(COLOR_WINDOWTEXT)
        } else {
            INK
        })
    }

    pub fn set_label_font(&mut self, spec: &LabelFont) -> AppResult<()> {
        self.label = Font::for_label(spec, self.layout.dpi as u32, true)?;
        Ok(())
    }

    pub fn new(layout: Layout, spec: &LabelFont) -> AppResult<Self> {
        let font = |px, weight, face: PCWSTR| -> AppResult<Font> {
            let h = unsafe {
                CreateFontW(
                    -layout.px(px),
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
                    0,
                    face,
                )
            };
            if h.is_invalid() {
                return Err("无法创建设置字体".into());
            }
            Ok(Font(h))
        };
        let mut hc = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        let contrast = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                hc.cbSize,
                Some((&raw mut hc).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok()
            && hc.dwFlags.contains(HCF_HIGHCONTRASTON);
        let face = w!("Microsoft YaHei UI");
        let icons = w!("Segoe MDL2 Assets");
        Ok(Self {
            layout,
            body: font(14, 400, face)?,
            heading: font(15, 600, face)?,
            icon: font(16, 400, icons)?,
            sample: font(11, 400, face)?,
            sample_icon: font(11, 400, icons)?,
            label: Font::for_label(spec, layout.dpi as u32, true)?,
            contrast,
        })
    }

    fn surface(&self, dc: HDC, r: RECT, draw: impl FnOnce(&mut Canvas)) -> AppResult<()> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let image = Dib::new(w, h)?;
        unsafe {
            SelectObject(image.dc, GetStockObject(NULL_PEN));
            SelectObject(image.dc, GetStockObject(DC_BRUSH));
            SetBkMode(image.dc, TRANSPARENT);
        }
        let mut canvas = Canvas { look: self, image };
        draw(&mut canvas);
        unsafe {
            BitBlt(
                dc,
                r.left,
                r.top,
                w,
                h,
                Some(canvas.image.dc),
                0,
                0,
                SRCCOPY,
            )
        }
        .map_err(error)
    }

    pub fn background(&self, dc: HDC, dialog: &Dialog) -> AppResult<()> {
        let layout = self.layout;
        let bounds = rect(0, 0, layout.w, layout.h);
        let m = layout.margin();
        let card = layout.options();
        let field = layout.search();
        let list = layout.list();
        let (bg, paper, ink, border) = if self.contrast {
            (
                system(COLOR_WINDOW),
                system(COLOR_WINDOW),
                system(COLOR_WINDOWTEXT),
                system(COLOR_WINDOWTEXT),
            )
        } else {
            (BG, PAPER, INK, BORDER)
        };
        self.surface(dc, layout.scale(bounds), |c| {
            c.fill(bounds, bg, 0);
            c.fill(rect(0, 0, layout.w, layout.tabs()), paper, 0);
            c.line(0, layout.w, layout.tabs(), border);
            c.fill(rect(0, layout.footer(), layout.w, layout.h), paper, 0);
            c.line(0, layout.w, layout.footer(), border);
            if !dialog.menus.get() {
                let titles = [
                    (layout.tabs(), "菜单风格"),
                    (card.top - layout.heading(), "桌面图标"),
                ];
                for (y, title) in titles {
                    if layout.heading() < 20 {
                        break;
                    }
                    c.text(
                        rect(m, y, layout.w - m, y + layout.heading()),
                        title,
                        &self.heading,
                        ink,
                        DT_LEFT,
                    );
                }
                let bg = layout.at(DEFAULT_BG);
                c.text(
                    rect(m, bg.top, bg.left, bg.bottom),
                    "背景",
                    &self.body,
                    ink,
                    DT_LEFT,
                );
                c.panel(card, paper, border, 8);
                let y = card.top + layout.row();
                c.title(card.top, y, "\u{e80a}", "图标大小", ink);
                c.line(m + 14, layout.w - m - 14, y, border);
                c.fill(
                    rect(layout.w / 2, y + 6, layout.w / 2 + 1, card.bottom - 6),
                    border,
                    0,
                );
                c.panel(layout.lettering(), paper, border, 8);
                let draft = dialog.draft.borrow();
                c.label_preview(layout.preview(), &draft);
            } else {
                c.panel(field, paper, border, 5);
                c.text(
                    rect(field.left, field.top, field.left + 32, field.bottom),
                    "\u{e721}",
                    &self.icon,
                    ink,
                    DT_CENTER,
                );
                if unsafe { GetFocus() } == child(dialog.hwnd, SEARCH) {
                    c.fill(
                        rect(
                            field.left + 2,
                            field.bottom - 2,
                            field.right - 2,
                            field.bottom,
                        ),
                        BLUE,
                        1,
                    );
                }
                c.panel(list, paper, border, 8);
                c.line(
                    list.left + 1,
                    list.right - 1,
                    layout.toolbar_bottom(),
                    border,
                );
            }
        })
    }

    pub fn button(&self, draw: &NMCUSTOMDRAW, dialog: &Dialog) -> bool {
        let id = draw.hdr.idFrom as i32;
        if self.contrast || label(id).is_empty() {
            return false;
        }
        let ctrl = draw.hdr.hwndFrom;
        let active = send(ctrl, BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize;
        let pressed = draw.uItemState.contains(CDIS_SELECTED);
        let hot = pressed || draw.uItemState.contains(CDIS_HOT);
        let enabled = unsafe { IsWindowEnabled(ctrl) }.as_bool();
        let focused = unsafe { GetFocus() } == ctrl
            && send(ctrl, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0;
        let base = self.layout.at(id);
        let w = base.right - base.left;
        let h = base.bottom - base.top;
        let r = rect(0, 0, w, h);
        let text = label(id);
        self.surface(draw.hdc, draw.rc, |c| {
            let mut area = draw.rc;
            unsafe {
                SetDCBrushColor(
                    c.image.dc,
                    rgb(if matches!(id, DAY..=NATIVE | DEFAULT_BG..=GLASS) {
                        BG
                    } else {
                        PAPER
                    }),
                );
                area.right += 1;
                area.bottom += 1;
                FillRect(c.image.dc, &area, HBRUSH(GetStockObject(DC_BRUSH).0));
            }
            match id {
                NEW_FOLDER..=MORE => {
                    if hot && enabled {
                        c.fill(r, HOVER, 5);
                    }
                    let color = if enabled { INK } else { 0x929ba6 };
                    if matches!(id, MOVE | MORE) {
                        c.text(rect(0, 0, w - 14, h), text, &self.body, color, DT_CENTER);
                        c.text(
                            rect(w - 24, 0, w - 4, h),
                            "\u{e70d}",
                            &self.sample_icon,
                            color,
                            DT_CENTER,
                        );
                    } else if self.layout.w >= 460 {
                        let glyph = if id == NEW_FOLDER {
                            "\u{e710}"
                        } else {
                            "\u{e7b8}"
                        };
                        c.text(rect(6, 0, 34, h), glyph, &self.icon, BLUE, DT_CENTER);
                        c.text(rect(36, 0, w, h), text, &self.body, color, DT_LEFT);
                    } else {
                        c.text(r, text, &self.body, color, DT_CENTER);
                    }
                }
                APPEAR | MENUS => {
                    if hot {
                        c.fill(inset(r, 0, 6), HOVER, 6);
                    }
                    let color = if active { BLUE } else { MUTED };
                    let glyph = if id == APPEAR { "\u{e790}" } else { "\u{e8fd}" };
                    c.text(rect(10, 0, 32, h), glyph, &self.icon, color, DT_CENTER);
                    c.text(rect(38, 0, w - 4, h), text, &self.heading, color, DT_LEFT);
                    if active {
                        c.fill(rect(9, h - 3, w - 9, h), BLUE, 2);
                    }
                }
                DAY..=NATIVE => {
                    let edge = if active {
                        BLUE
                    } else if hot {
                        0x8aaccf
                    } else {
                        BORDER
                    };
                    c.panel(r, PAPER, edge, 9);
                    if active {
                        c.panel(inset(r, 1, 1), PAPER, edge, 8);
                    }
                    let y = if h >= 58 {
                        c.preview(
                            rect(6, 6, w - 6, h - 32),
                            id,
                            dialog.draft.borrow().material,
                        );
                        h - 16
                    } else {
                        h / 2
                    };
                    let x = w / 2 - 32;
                    c.panel(
                        rect(x - 8, y - 8, x + 8, y + 8),
                        if active { BLUE } else { PAPER },
                        if active { BLUE } else { MUTED },
                        8,
                    );
                    if active {
                        c.fill(rect(x - 3, y - 3, x + 3, y + 3), PAPER, 3);
                    }
                    c.text(
                        rect(x + 14, y - 14, w - 6, y + 14),
                        text,
                        &self.body,
                        INK,
                        DT_LEFT,
                    );
                }
                DEFAULT_BG..=GLASS => {
                    let edge = match (enabled, active, hot) {
                        (true, true, _) => BLUE,
                        (true, false, true) => 0x8aaccf,
                        (false, true, _) => 0xb0bac6,
                        _ => BORDER,
                    };
                    let thickness = if active { 2 } else { 1 };
                    let inside = inset(r, thickness, thickness);
                    c.fill(r, edge, 7);
                    let ink = match dialog.draft.borrow().mode {
                        Mode::Native => {
                            c.fill(inside, BG, 7 - thickness);
                            MUTED
                        }
                        mode => {
                            let dark = mode == Mode::Custom;
                            let style = if dark { Style::Custom } else { Style::Builtin };
                            let material = MATERIALS[(id - DEFAULT_BG) as usize].0;
                            if !c.material(inside, 7 - thickness, style, material) {
                                c.fill(inside, if dark { 0x24272e } else { PAPER }, 7 - thickness);
                            }
                            if dark { PAPER } else { INK }
                        }
                    };
                    let offset = if active { 18 } else { 0 };
                    if active {
                        let x = (w - text.chars().count() as i32 * 14 - offset) / 2;
                        c.text(
                            rect(x, 0, x + 16, h),
                            "\u{e73e}",
                            &self.icon,
                            ink,
                            DT_CENTER,
                        );
                    }
                    c.text(rect(offset, 0, w, h), text, &self.body, ink, DT_CENTER);
                }
                SYSTEM..=LARGE | PLAIN..=DARK => {
                    let (bg, edge, ink) = if !enabled {
                        (BG, if active { 0xb0bac6 } else { BORDER }, 0x929ba6)
                    } else if active {
                        (0xe7f1ff, BLUE, 0x1256a1)
                    } else if hot {
                        (HOVER, BORDER, INK)
                    } else {
                        (BG, BORDER, INK)
                    };
                    c.panel(r, bg, edge, 5);
                    c.text(r, text, &self.body, ink, DT_CENTER);
                }
                BADGES | CHECKS | SHOW_LABELS => {
                    if hot {
                        c.fill(inset(r, 1, 0), HOVER, 5);
                    }
                    let glyph = if id == BADGES { "\u{e8a7}" } else { "\u{e73a}" };
                    let y = h / 2;
                    let x = w - 29;
                    let start = if id == SHOW_LABELS || self.layout.w < 460 {
                        6
                    } else {
                        c.text(rect(7, 0, 30, h), glyph, &self.icon, MUTED, DT_CENTER);
                        40
                    };
                    c.text(rect(start, 0, w - 54, h), text, &self.body, INK, DT_LEFT);
                    let track = rect(x - 20, y - 10, x + 20, y + 10);
                    let knob = if active { x + 10 } else { x - 10 };
                    if active {
                        c.fill(track, if hot { 0x0d529f } else { BLUE }, 10);
                    } else {
                        c.panel(track, BG, MUTED, 10);
                    }
                    let radius = if hot { 7 } else { 6 };
                    c.fill(
                        rect(knob - radius, y - radius, knob + radius, y + radius),
                        if active { PAPER } else { MUTED },
                        radius,
                    );
                }
                _ => {
                    let ink = if id == SAVE {
                        PAPER
                    } else if !enabled {
                        0x929ba6
                    } else {
                        INK
                    };
                    if id == SAVE {
                        c.fill(
                            r,
                            if pressed {
                                0x084c93
                            } else if hot {
                                0x1258a9
                            } else {
                                BLUE
                            },
                            5,
                        );
                    } else {
                        c.panel(
                            r,
                            if hot { HOVER } else { PAPER },
                            if hot { 0xa9b9ca } else { BORDER },
                            5,
                        );
                    }
                    c.text(r, text, &self.body, ink, DT_CENTER);
                }
            }
            if focused {
                let focus = self.layout.scale(inset(r, 4, 4));
                unsafe {
                    let _ = DrawFocusRect(c.image.dc, &focus);
                }
            }
        })
        .is_ok()
    }
}

struct Canvas<'a> {
    look: &'a Look,
    image: Dib,
}

impl Canvas<'_> {
    fn fill(&mut self, r: RECT, color: u32, radius: i32) {
        let r = self.look.layout.scale(r);
        let (w, h) = (self.image.w, self.image.h);
        let radius = self
            .look
            .layout
            .px(radius)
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
                // Only the corners need pixel coverage. GDI RoundRect leaves
                // hard steps on small radio buttons and toggle tracks.
                let rad = radius as f32;
                let y = dy as f32 - 0.5;
                let edge = rad - (rad * rad - y * y).sqrt();
                let x = edge.floor() as usize;
                let n = row.len();
                if n <= 2 * x + 1 {
                    continue;
                }
                let alpha = ((1.0 - edge.fract()) * 255.0) as u32;
                row[x] = mix(row[x], color, alpha);
                row[n - x - 1] = mix(row[n - x - 1], color, alpha);
                row[x + 1..n - x - 1].fill(color);
            }
        }
    }

    fn line(&self, left: i32, right: i32, y: i32, color: u32) {
        let mut r = self.look.layout.scale(rect(left, y, right, y + 1));
        r.bottom = r.top + 1;
        unsafe {
            SetDCBrushColor(self.image.dc, rgb(color));
            FillRect(self.image.dc, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }

    fn panel(&mut self, r: RECT, fill: u32, edge: u32, radius: i32) {
        self.fill(r, edge, radius);
        self.fill(inset(r, 1, 1), fill, radius - 1);
    }

    fn text(&self, r: RECT, text: &str, font: &Font, color: u32, align: DRAW_TEXT_FORMAT) {
        let mut r = self.look.layout.scale(r);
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

    fn title(&self, top: i32, bottom: i32, glyph: &str, text: &str, color: u32) {
        let m = self.look.layout.margin() + 2;
        self.text(
            rect(m + 11, top, m + 34, bottom),
            glyph,
            &self.look.icon,
            if self.look.contrast { color } else { MUTED },
            DT_CENTER,
        );
        self.text(
            rect(m + 44, top, m + 142, bottom),
            text,
            &self.look.body,
            color,
            DT_LEFT,
        );
    }

    fn material(&self, area: RECT, radius: i32, style: Style, material: MenuMaterial) -> bool {
        let r = self.look.layout.scale(area);
        let d = self.look.layout.px(radius * 2);
        let dc = self.image.dc;
        // Each button has its own unclipped DIB. Only clip the menu surface,
        // never the caption or focus rectangle.
        unsafe {
            let region = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
            if region.is_invalid() {
                return false;
            }
            let clipped = SelectClipRgn(dc, Some(region)) != RGN_ERROR;
            let _ = DeleteObject(region.into());
            let ok = clipped && presenter::material_preview(dc, r, style, material);
            SelectClipRgn(dc, None);
            ok
        }
    }

    fn label_preview(&mut self, r: RECT, draft: &Preferences) {
        let font = &self.look.label;
        let layout = self.look.layout;
        let dip = |px| (px * 96 + layout.dpi - 1) / layout.dpi;
        let mut size = SIZE::default();
        let text = "项目 A";
        unsafe {
            SelectObject(self.image.dc, font.0.into());
            let _ = GetTextExtentPoint32W(
                self.image.dc,
                &text.encode_utf16().collect::<Vec<_>>(),
                &mut size,
            );
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let x = (r.left + r.right) / 2;
        let name = if draft.show_labels {
            (dip(size.cy) + 8).min(h / 2 + 4)
        } else {
            0
        };
        let unit = (w / 19).min((h - 45) / 6).clamp(4, 7);
        let y = (r.top + r.bottom - name) / 2;
        if self.look.contrast {
            self.fill(r, system(COLOR_WINDOW), 5);
        } else {
            self.landscape(r, DAY);
        }
        // Same self-contained sample at every DPI, never a user's icon.
        let folder =
            |l, t, right, b| rect(x + l * unit, y + t * unit, x + right * unit, y + b * unit);
        self.fill(folder(-4, -3, 0, -1), 0xffca58, 3);
        self.fill(folder(-4, -2, 4, 3), 0xe69614, 3);
        self.fill(inset(folder(-4, -2, 4, 2), 3, 2), PAPER, 2);
        self.fill(folder(-4, -1, 4, 3), 0xffce51, 3);
        if !draft.show_labels {
            return;
        }
        let half = ((dip(size.cx) + 13) / 2).min(w / 2 - 2);
        let top = y + 3 * unit + 4;
        let band = rect(x - half, top, x + half, top + name - 4);
        let ink = if self.look.contrast {
            system(COLOR_WINDOWTEXT)
        } else {
            match draft.label_style {
                LabelStyle::Native => {
                    self.text(
                        rect(band.left + 1, band.top + 1, band.right + 1, band.bottom + 1),
                        text,
                        font,
                        0x132944,
                        DT_CENTER,
                    );
                    PAPER
                }
                LabelStyle::Light => {
                    self.fill(band, 0xeff6ff, 4);
                    INK
                }
                LabelStyle::Dark => {
                    self.fill(band, 0x1d3149, 4);
                    PAPER
                }
            }
        };
        self.text(band, text, font, ink, DT_CENTER);
    }

    fn preview(&mut self, r: RECT, id: i32, material: MenuMaterial) {
        let native = id == NATIVE;
        let (paper, hot, ink, accent) = match id {
            DAY => (0xf9fafc, 0xe6effb, 0x182335, 0x2266b0),
            NATIVE => (
                system(COLOR_MENU),
                system(COLOR_HIGHLIGHT),
                system(COLOR_MENUTEXT),
                system(COLOR_MENUTEXT),
            ),
            _ => (0x24272e, 0x343f50, 0xf4f6fa, 0x8cc4ff),
        };
        self.landscape(r, id);
        let width = (r.right - r.left - 14).min(96);
        let space = r.bottom - r.top;
        let height = (space - if space >= 40 { 10 } else { 4 }).min(60);
        let y = (r.top + r.bottom) / 2;
        let x = r.right - width - ((r.right - r.left - width) / 4);
        let menu = rect(x, y - height / 2, x + width, y + height / 2);
        let style = if id == DAY {
            Style::Builtin
        } else {
            Style::Custom
        };
        if native || !self.material(menu, 5, style, material) {
            self.fill(menu, paper, if native { 0 } else { 5 });
        }
        // A compact work area can fit just the submenu row.
        let split = if height >= 30 { y } else { menu.top };
        let selected = rect(x + 3, menu.top + 3, x + width - 3, split);
        if split == y {
            self.fill(selected, hot, if native { 0 } else { 3 });
        }
        let normal = rect(x + 3, split, x + width - 3, menu.bottom - 3);
        for (band, text, icon) in [(selected, "刷新", "\u{e72c}"), (normal, "新建", "\u{e710}")]
        {
            if band.bottom <= band.top {
                continue;
            }
            if !native {
                self.text(
                    rect(x + 5, band.top, x + 25, band.bottom),
                    icon,
                    &self.look.sample_icon,
                    accent,
                    DT_CENTER,
                );
            }
            let color = if native && band == selected {
                system(COLOR_HIGHLIGHTTEXT)
            } else {
                ink
            };
            self.text(
                rect(x + 27, band.top, menu.right, band.bottom),
                text,
                &self.look.sample,
                color,
                DT_LEFT,
            );
        }
        self.text(
            rect(menu.right - 20, split, menu.right - 4, normal.bottom),
            "\u{e76c}",
            &self.look.sample_icon,
            ink,
            DT_CENTER,
        );
    }

    fn landscape(&mut self, r: RECT, id: i32) {
        let r = self.look.layout.scale(r);
        let radius = self.look.layout.px(5);
        let stride = self.image.w;
        let pixels = self.image.pixels();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let [sky, haze, far, near, sun] = match id {
            DAY => [0x86c9f5, 0xffe4c4, 0x6cadda, 0x307aba, 0xfffae5],
            NATIVE => [0xbadfff, 0x66b3ff, 0x1a84ec, 0x0653b6, 0xe1f2ff],
            _ => [0x15284d, 0x8e8bdd, 0x4b5fa3, 0x263e76, 0xeef6ff],
        };
        for y in 0..h {
            let band = mix(sky, haze, (y * 312 / h).min(255) as u32);
            for x in 0..w {
                let dx = x - x.clamp(radius, w - radius);
                let dy = y - y.clamp(radius, h - radius);
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                let u = x * 1000 / w;
                let v = y * 1000 / h;
                let disc = |a: i32, b: i32| {
                    let (dx, dy) = (x - w * a / 1000, y - h * b / 1000);
                    dx * dx + dy * dy < (h / 10).min(w / 16).pow(2)
                };
                let pixel = if v > 820 - (((u + 100) as f32 * 0.006).sin() * 94.0) as i32 {
                    near
                } else if v > 580 - (((u + 260) as f32 * 0.008).sin() * 110.0) as i32 {
                    far
                } else if id != NATIVE && disc(180, 315) && (id == DAY || !disc(204, 273)) {
                    sun
                } else {
                    band
                };
                pixels[((r.top + y) * stride + r.left + x) as usize] = pixel;
            }
        }
    }
}

fn mix(a: u32, b: u32, t: u32) -> u32 {
    let channel = |n: u32| ((((a >> n) & 255) * (255 - t) + ((b >> n) & 255) * t) / 255) << n;
    channel(0) | channel(8) | channel(16)
}

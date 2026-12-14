//! Paint the surfaces of real Win32 buttons and trackbars. Hit testing,
//! capture, selected states and keyboard navigation stay with comctl32.
use super::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};

pub(super) struct Look {
    pub scale: Metrics,
    pub widgets: Vec<Widget>,
    pub font: Font,
    contrast: bool,
}

impl Look {
    pub fn new(scale: Metrics) -> AppResult<Self> {
        let mut high = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as _,
            ..Default::default()
        };
        let contrast = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                high.cbSize,
                Some((&raw mut high).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok()
            && high.dwFlags.contains(HCF_HIGHCONTRASTON);
        Ok(Self {
            scale,
            widgets: scale.widgets(),
            font: Font::new(scale.dpi as u32)?,
            contrast,
        })
    }
}

#[derive(Clone, Copy)]
struct Colors {
    paper: u32,
    ink: u32,
    line: u32,
    muted: u32,
    soft: u32,
    active: u32,
    link: u32,
    blue: u32,
    error: u32,
}
impl Colors {
    fn new(dark: bool, contrast: bool) -> Self {
        if contrast {
            let sys = |idx| unsafe { GetSysColor(idx).swap_bytes() >> 8 };
            let ink = sys(COLOR_WINDOWTEXT);
            let paper = sys(COLOR_WINDOW);
            let blue = sys(COLOR_HIGHLIGHT);
            return Self {
                paper,
                ink,
                line: ink,
                muted: sys(COLOR_GRAYTEXT),
                soft: paper,
                active: blue,
                link: ink,
                blue,
                error: ink,
            };
        }
        if dark {
            Self {
                paper: 0x20242c,
                ink: 0xf1f4fa,
                line: 0x454d5c,
                muted: 0x959fb0,
                soft: 0x2f3540,
                active: 0x243f65,
                link: 0x92bcff,
                blue: 0x2868d9,
                error: 0xff9c99,
            }
        } else {
            Self {
                paper: 0xffffff,
                ink: 0x1f2937,
                line: 0xdce2ea,
                muted: 0x828e9f,
                soft: 0xf2f5f9,
                active: 0xe4efff,
                link: 0x1257ba,
                blue: 0x1961cf,
                error: 0xba2727,
            }
        }
    }
}

fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() >> 8)
}
fn inset(r: RECT, n: i32) -> RECT {
    rect(r.left + n, r.top + n, r.right - n, r.bottom - n)
}

struct Canvas(HDC, i32);
impl Canvas {
    fn new(dc: HDC, font: &Font) -> Self {
        unsafe {
            let stack = SaveDC(dc);
            SelectObject(dc, font.0.into());
            SelectObject(dc, GetStockObject(DC_BRUSH));
            SelectObject(dc, GetStockObject(NULL_PEN));
            SetBkMode(dc, TRANSPARENT);
            Self(dc, stack)
        }
    }
    fn fill(&self, r: RECT, color: u32, radius: i32) {
        unsafe {
            SetDCBrushColor(self.0, rgb(color));
            if radius == 0 {
                FillRect(self.0, &r, HBRUSH(GetStockObject(DC_BRUSH).0));
            } else {
                let _ = RoundRect(
                    self.0,
                    r.left,
                    r.top,
                    r.right,
                    r.bottom,
                    radius * 2,
                    radius * 2,
                );
            }
        }
    }
    fn text(&self, mut r: RECT, text: &str, color: u32, align: DRAW_TEXT_FORMAT) {
        unsafe {
            SetTextColor(self.0, rgb(color));
            DrawTextW(
                self.0,
                &mut text.encode_utf16().collect::<Vec<_>>(),
                &mut r,
                align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            let _ = RestoreDC(self.0, self.1);
        }
    }
}

impl Dialog {
    fn colors(&self) -> Colors {
        let dark = self
            .draft
            .borrow()
            .panel(self.panel)
            .is_some_and(|p| p.style.dark);
        Colors::new(dark, self.look.borrow().contrast)
    }

    pub(super) fn control_color(&self, dc: HDC, h: HWND) -> Option<HBRUSH> {
        let c = self.widget(unsafe { GetDlgCtrlID(h) })?;
        if !matches!(
            c.kind,
            Kind::Edit | Kind::Number(..) | Kind::Text | Kind::Track(..)
        ) {
            return None;
        }
        let colors = self.colors();
        let field = if c.kind == Kind::Text {
            self.child(c.id - LABEL)
        } else {
            h
        };
        unsafe {
            SetBkColor(dc, rgb(colors.paper));
            SetTextColor(
                dc,
                rgb(if IsWindowEnabled(field).as_bool() {
                    colors.ink
                } else {
                    colors.muted
                }),
            );
            SetDCBrushColor(dc, rgb(colors.paper));
            Some(HBRUSH(GetStockObject(DC_BRUSH).0))
        }
    }

    pub(super) fn background(&self, dc: HDC) {
        let look = self.look.borrow();
        let s = look.scale;
        let a = Colors::new(
            self.draft
                .borrow()
                .panel(self.panel)
                .is_some_and(|p| p.style.dark),
            look.contrast,
        );
        let b = Canvas::new(dc, &look.font);
        let mut client = RECT::default();
        if unsafe { GetClientRect(self.hwnd, &mut client) }.is_err() {
            return;
        }
        b.fill(client, a.paper, 0);
        for y in [s.px(s.tabs()) - 1, s.px(s.footer())] {
            b.fill(rect(0, y, s.px(s.w), y + 1), a.line, 0);
        }
        let issues = self.issues.borrow();
        let focus = unsafe { GetFocus() };
        for c in &look.widgets {
            if !c.visible(self.page.get()) || !matches!(c.kind, Kind::Edit | Kind::Number(..)) {
                continue;
            }
            let h = self.child(c.id);
            let active = h == focus;
            let enabled = unsafe { IsWindowEnabled(h) }.as_bool();
            let bad = issues.contains_key(&c.id);
            let outline = if bad {
                a.error
            } else if active {
                a.link
            } else if enabled {
                a.line
            } else {
                a.soft
            };
            let r = inset(c.area, -s.px(5));
            let stroke = if active || bad { s.px(2) } else { 1 };
            b.fill(r, outline, s.px(7));
            b.fill(inset(r, stroke), a.paper, s.px(7) - stroke);
        }
        if let Some(error) = issues.values().next() {
            b.text(
                s.scale(rect(s.margin(), s.footer(), s.w - s.margin() - 188, s.h)),
                error,
                a.error,
                DT_LEFT,
            );
        }
    }

    pub(super) fn custom(&self, d: &NMCUSTOMDRAW) -> bool {
        let look = self.look.borrow();
        if look.contrast {
            return false;
        }
        let Some(c) = self.widget(d.hdr.idFrom as _) else {
            return false;
        };
        if matches!(
            c.kind,
            Kind::Screen | Kind::Text | Kind::Edit | Kind::Number(..)
        ) {
            return false;
        }
        let s = look.scale;
        let px = |v| s.px(v);
        let a = self.colors();
        let b = Canvas::new(d.hdc, &look.font);
        // A trackbar's PREPAINT need not report a valid rc (including
        // WM_PRINTCLIENT); its thumb and channel are client-relative.
        let mut r = RECT::default();
        if unsafe { GetClientRect(d.hdr.hwndFrom, &mut r) }.is_err() {
            return false;
        }
        let x = (r.left + r.right) / 2;
        let y = (r.top + r.bottom) / 2;
        let h = d.hdr.hwndFrom;
        let enabled = unsafe { IsWindowEnabled(h) }.as_bool();
        let focus = unsafe { GetFocus() } == h;
        let hot = enabled && d.uItemState.contains(CDIS_HOT);
        let down = enabled && d.uItemState.contains(CDIS_SELECTED);
        let chosen = matches!(c.kind, Kind::Tab | Kind::Radio | Kind::Switch)
            && send(h, BM_GETCHECK, 0, 0) != 0;
        let ink = if enabled { a.ink } else { a.muted };
        b.fill(r, a.paper, 0);
        match c.kind {
            Kind::Tab => {
                b.fill(rect(r.left, r.bottom - 1, r.right, r.bottom), a.line, 0);
                if chosen {
                    b.fill(
                        rect(x - px(22), r.bottom - px(3), x + px(22), r.bottom),
                        a.blue,
                        px(1),
                    );
                }
                b.text(
                    r,
                    c.label,
                    if chosen || hot { a.link } else { ink },
                    DT_CENTER,
                );
            }
            Kind::Switch => {
                b.text(r, c.label, ink, DT_LEFT);
                let right = r.right - px(2);
                let thumb = right - px(if chosen { 11 } else { 27 });
                b.fill(
                    rect(right - px(38), y - px(11), right, y + px(11)),
                    if chosen { a.blue } else { a.muted },
                    px(11),
                );
                b.fill(
                    rect(thumb - px(8), y - px(8), thumb + px(8), y + px(8)),
                    0xffffff,
                    px(8),
                );
            }
            Kind::Color(target, color) => {
                let ws = self.current();
                let selected = ws.panel(self.panel).is_some_and(|p| {
                    if target == TINT {
                        p.style.tint == color
                    } else {
                        p.style.accent == color
                    }
                });
                let size = px(15)
                    .min((r.right - r.left) / 2)
                    .min((r.bottom - r.top) / 2);
                let dot = rect(x - size, y - size, x + size, y + size);
                b.fill(dot, if selected || hot { a.link } else { a.paper }, size);
                let dot = inset(dot, px(2));
                b.fill(dot, a.paper, size);
                let dot = inset(dot, px(1));
                b.fill(dot, a.line, size);
                b.fill(inset(dot, 1), color, size);
            }
            Kind::Track(..) => {
                let mut thumb = RECT::default();
                let mut channel = RECT::default();
                send(h, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as isize);
                send(h, TBM_GETCHANNELRECT, 0, (&raw mut channel) as isize);
                let x = (thumb.left + thumb.right) / 2;
                let line = rect(channel.left, y - px(2), channel.right, y + px(2));
                b.fill(line, a.line, px(2));
                let accent = if enabled { a.blue } else { a.muted };
                b.fill(RECT { right: x, ..line }, accent, px(2));
                let size = px(if down { 7 } else { 8 });
                let thumb = rect(x - size, y - size, x + size, y + size);
                b.fill(thumb, accent, size);
                b.fill(inset(thumb, px(3)), 0xffffff, size);
            }
            _ => {
                let (bg, fg) = match c.id {
                    SAVE if enabled => (
                        if down {
                            0x174899
                        } else if hot {
                            0x2676e7
                        } else {
                            a.blue
                        },
                        0xffffff,
                    ),
                    RESET if !hot => (a.paper, a.link),
                    _ if !enabled => (a.soft, a.muted),
                    _ if chosen || down => (a.active, a.link),
                    _ if hot => (a.soft, a.link),
                    _ => (a.soft, ink),
                };
                b.fill(r, bg, px(7));
                if !enabled && chosen {
                    b.fill(r, a.line, px(7));
                    b.fill(inset(r, 1), a.soft, px(7));
                }
                b.text(r, c.label, fg, DT_CENTER);
            }
        }
        if focus && send(h, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0 {
            unsafe {
                let _ = DrawFocusRect(d.hdc, &inset(r, px(3)));
            }
        }
        true
    }
}

//! Paint the surfaces of real Win32 buttons and trackbars. Hit testing,
//! capture, selected states and keyboard navigation stay with comctl32.
use super::*;
use crate::settings::theme::{self, Button, Canvas, Palette, inset, rgb};
use ui_core::Family;

pub(super) struct Look {
    pub scale: Metrics,
    pub widgets: Vec<Widget>,
    pub font: Font,
    heading: Font,
    pub(super) icon: Font,
    title: Font,
    pub(super) caption: Font,
    chevron: Font,
    pub(super) buffer: theme::Buffer,
    pub contrast: bool,
}

impl Look {
    pub fn field(&self, c: Widget) -> RECT {
        let r = c.area;
        let pad = self.scale.px(self.scale.field_padding());
        let side = self.scale.px(8);
        rect(r.left - side, r.top - pad, r.right + side, r.bottom + pad)
    }

    pub fn new(scale: Metrics) -> AppResult<Self> {
        let face = w!("Microsoft YaHei UI");
        let icons = w!("Segoe MDL2 Assets");
        Ok(Self {
            scale,
            widgets: scale.widgets(),
            font: theme::font(scale.px(14), 400, face)?,
            heading: theme::font(scale.px(15), 600, face)?,
            icon: theme::font(scale.px(16), 400, icons)?,
            title: theme::font(scale.px(19), 600, face)?,
            caption: theme::font(scale.px(13), 400, face)?,
            chevron: theme::font(scale.px(11), 400, icons)?,
            buffer: theme::Buffer::default(),
            contrast: theme::high_contrast(),
        })
    }

    fn surface(&self, b: &mut Canvas, client: RECT, page: i32) {
        let s = self.scale;
        let a = b.colors;
        let px = |n| s.px(n);
        let (top, bottom) = (px(s.tabs()), px(s.footer()));
        b.fill(client, a.paper, 0);
        let x = px(s.rail());
        if s.side() {
            if a.frosted() {
                b.mist(rect(0, 0, x, client.bottom));
            }
            b.fill(rect(x, 0, x + 1, client.bottom), a.line, 0);
        } else {
            b.fill(rect(0, top, client.right, top + 1), a.line, 0);
        }
        b.fill(rect(x, bottom, client.right, bottom + 1), a.line, 0);
        if s.channels() {
            // One separator per logical parameter, not per native child.
            for c in self.widgets.iter().filter(|c| c.page == page) {
                let id = match c.kind {
                    Kind::Text => c.id - LABEL,
                    Kind::Switch => c.id,
                    _ => continue,
                };
                let r = s.scale(s.channel(id));
                if r.left > px(6) {
                    b.fill(rect(r.left, r.top, r.left + 1, r.bottom), a.line, 0);
                }
                b.fill(rect(r.left, r.top, r.right, r.top + 1), a.line, 0);
            }
        } else {
            let [(first, _), (second, _)] = s.sections(page);
            let y = px((first.bottom + second.top) / 2);
            b.fill(rect(px(first.left), y, px(first.right), y + 1), a.line, 0);
        }
    }
}

impl Dialog {
    pub(super) fn colors(&self) -> Palette {
        let dark = self
            .draft
            .borrow()
            .panel(self.panel)
            .is_some_and(|p| p.style.dark);
        let look = self.look.borrow();
        Palette::styled(look.scale.design, dark, look.contrast)
    }

    pub(super) fn combo(&self, h: HWND, print: HDC, hot: bool) -> bool {
        let look = self.look.borrow();
        if look.contrast {
            return false;
        }
        let palette = self.colors();
        theme::Combo {
            buffer: &look.buffer,
            dpi: look.scale.dpi,
            palette,
            body: &look.font,
            icon: &look.chevron,
            backdrop: palette.paper,
        }
        .paint(h, print, hot)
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
                    colors.disabled
                }),
            );
            SetDCBrushColor(dc, rgb(colors.paper));
            Some(HBRUSH(GetStockObject(DC_BRUSH).0))
        }
    }

    pub(super) fn background(&self, dc: HDC) -> AppResult<()> {
        let look = self.look.borrow();
        let s = look.scale;
        let a = self.colors();
        let mut client = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut client) }.map_err(error)?;
        let issues = self.issues.borrow();
        let focus = unsafe { GetFocus() };
        let fields = || {
            look.widgets.iter().filter(|c| {
                c.visible(self.page.get()) && matches!(c.kind, Kind::Edit | Kind::Number(..))
            })
        };
        let field = |b: &mut Canvas, c: Widget, mut area: RECT| {
            let h = self.child(c.id);
            let enabled = unsafe { IsWindowEnabled(h) }.as_bool();
            let invalid = issues.contains_key(&c.id);
            if enabled && !invalid {
                let delta = self.motion.impulse(c.id);
                let side = (f64::from(s.px(2)) * delta.abs()).round() as i32;
                area.left += side;
                area.right -= side;
                if delta > 0. {
                    area.bottom -= side;
                } else {
                    area.top += side;
                }
            }
            b.field(area, enabled, h == focus, invalid);
        };
        // A keyboard step animates just the frame surrounding one native EDIT.
        // Do not rerasterize the entire dialog for that clipped invalidation.
        let mut clip = RECT::default();
        unsafe { GetClipBox(dc, &mut clip) };
        if clip.right > clip.left && clip.bottom > clip.top {
            for &c in fields() {
                let r = look.field(c);
                if clip.left >= r.left
                    && clip.top >= r.top
                    && clip.right <= r.right
                    && clip.bottom <= r.bottom
                {
                    return look.buffer.paint(dc, r, |image| {
                        let mut b = Canvas {
                            image,
                            dpi: s.dpi,
                            colors: a,
                        };
                        let area = rect(0, 0, r.right - r.left, r.bottom - r.top);
                        b.fill(area, a.paper, 0);
                        field(&mut b, c, area);
                    });
                }
            }
        }
        look.buffer.paint(dc, client, |image| {
            let mut b = Canvas {
                image,
                dpi: s.dpi,
                colors: a,
            };
            look.surface(&mut b, client, self.page.get());
            let dock = self
                .current()
                .panel(self.panel)
                .is_some_and(|p| p.style.layout == Layout::Dock);
            b.text(
                s.scale(rect(24, 0, s.w - 52, frame::HEADER)),
                if dock { "Dock" } else { "收纳盒" },
                &look.title,
                a.ink,
                DT_LEFT,
            );
            for &c in fields() {
                field(&mut b, c, look.field(c));
            }
            if let Some(error) = issues.values().next() {
                b.text(
                    s.scale(rect(
                        s.margin(),
                        s.footer(),
                        s.w - s.margin() - 2 * s.action_width() - 16,
                        s.h,
                    )),
                    error,
                    &look.font,
                    a.error,
                    DT_LEFT,
                );
            }
        })
    }

    pub(super) fn custom(&self, d: &NMCUSTOMDRAW) -> bool {
        let look = self.look.borrow();
        if d.hdr.idFrom == frame::CLOSE as usize {
            return frame::paint(d, &look.buffer, &self.motion, look.scale.dpi, self.colors());
        }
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
        let h = d.hdr.hwndFrom;
        // A trackbar's PREPAINT need not report a valid rc (including
        // WM_PRINTCLIENT); its thumb and channel are client-relative.
        let mut r = RECT::default();
        if unsafe { GetClientRect(h, &mut r) }.is_err() {
            return false;
        }
        let x = (r.left + r.right) / 2;
        let y = (r.top + r.bottom) / 2;
        let chosen = matches!(c.kind, Kind::Tab | Kind::Radio | Kind::Switch)
            && send(h, BM_GETCHECK, 0, 0) != 0;
        look.buffer
            .paint(d.hdc, r, |image| {
                let mut b = Canvas {
                    image,
                    dpi: s.dpi,
                    colors: a,
                };
                if a.frosted() && s.side() && (c.kind == Kind::Tab || c.id == RESET) {
                    b.mist(rect(
                        -c.area.left,
                        -c.area.top,
                        px(s.rail()) - c.area.left,
                        px(s.h) - c.area.top,
                    ));
                } else {
                    b.fill(r, a.paper, 0);
                }
                if matches!(c.kind, Kind::Track(..)) {
                    let state = b.slider(r, d, &self.motion);
                    if state.focused {
                        b.focus(r, false);
                    }
                    return;
                }
                let state = self.motion.button(d, chosen);
                match c.kind {
                    Kind::Color(target, color) => {
                        let ws = self.current();
                        let selected = ws.panel(self.panel).is_some_and(|p| {
                            if target == TINT {
                                p.style.tint == color
                            } else {
                                p.style.accent == color
                            }
                        });
                        let size =
                            px(15).min(x).min(y) - (state.press * f64::from(px(2))).round() as i32;
                        let (dot, radius) = match a.design.family() {
                            Family::Island => (rect(x - size, y - size, x + size, y + size), size),
                            Family::Deck => (rect(x - size, y - size, x + size, y + size), px(5)),
                            Family::Index => (rect(0, y - size, r.right, y + size), px(2)),
                        };
                        if selected || state.hot {
                            b.fill(dot, if selected { a.accent } else { a.muted }, radius);
                        }
                        b.panel(inset(dot, px(3)), color, a.border, radius);
                    }
                    _ => {
                        let (kind, font) = match c.kind {
                            Kind::Tab => {
                                let glyphs = ["\u{e80a}", "\u{e790}", "\u{e8d2}", "\u{e768}"];
                                let glyph = if s.w >= 480 {
                                    glyphs[(c.id - PAGE) as usize]
                                } else {
                                    ""
                                };
                                let kind = if s.side() {
                                    Button::SideTab(glyph, self.motion.side_indicator(c.id, c.area))
                                } else {
                                    Button::Tab(glyph, self.motion.indicator(c.id, c.area))
                                };
                                (kind, &look.heading)
                            }
                            Kind::Switch => (
                                Button::Switch(self.motion.toggle(c.id, chosen, state.enabled)),
                                &look.font,
                            ),
                            Kind::Radio => (
                                Button::Option(self.motion.indicator(c.id, c.area)),
                                &look.font,
                            ),
                            _ if c.id == SAVE => (Button::Primary, &look.font),
                            _ if c.id == RESET => (Button::Link, &look.font),
                            _ => (Button::Secondary, &look.font),
                        };
                        b.button(r, state, kind, c.label, font, &look.icon);
                    }
                }
                if state.focused {
                    let pad = (state.press * f64::from(px(2))).round() as i32;
                    b.focus(inset(r, pad), c.id == SAVE);
                }
            })
            .is_ok()
    }
}

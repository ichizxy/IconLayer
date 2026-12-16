//! Only the paint geometry moves. No HWND is resized during a gesture.
use super::*;
use ui_core::ControlFace;

fn tint(a: u32, b: u32, amount: f64) -> u32 {
    mix(a, b, (amount.clamp(0., 1.) * 255.).round() as u32)
}

impl Canvas<'_> {
    fn unit(&self) -> f64 {
        f64::from(self.dpi) / 96.
    }

    /// Fractional coverage on both axes. Clip *after* computing each row's
    /// ends, so a single shape crossing two child HWNDs has no seam.
    fn shape(&mut self, [l, t, r, b]: [f64; 4], radius: f64, color: u32) {
        let (w, h) = (self.image.w, self.image.h);
        if r <= l || b <= t || r <= 0. || l >= f64::from(w) {
            return;
        }
        let radius = radius.min((r - l) / 2.).min((b - t) / 2.).max(0.);
        let pixels = self.image.pixels();
        for y in (t.floor() as i32).max(0)..(b.ceil() as i32).min(h) {
            let v = f64::from(y);
            let top = t.max(v);
            let end = b.min(v + 1.);
            let cy = (top + end) / 2.;
            let dy = (radius - (cy - t).min(b - cy)).max(0.);
            let cut = radius - (radius * radius - dy * dy).max(0.).sqrt();
            let a = (l + cut).max(0.);
            let z = (r - cut).min(f64::from(w));
            if z <= a {
                continue;
            }
            let i = a.floor() as usize;
            let j = z.ceil() as usize;
            let row = &mut pixels[(y * w) as usize..][i..j];
            let height = end - top;
            if row.len() == 1 {
                row[0] = tint(row[0], color, (z - a) * height);
                continue;
            }
            let last = row.len() - 1;
            row[0] = tint(row[0], color, (1. - a.fract()) * height);
            row[last] = tint(row[last], color, (z - (j - 1) as f64) * height);
            if height >= 1. {
                row[1..last].fill(color);
            } else {
                for px in &mut row[1..last] {
                    *px = tint(*px, color, height);
                }
            }
        }
    }

    fn surface(&mut self, area: [f64; 4], radius: f64, fill: u32, edge: u32) {
        let [l, t, r, b] = area;
        self.shape(area, radius, edge);
        self.shape([l + 1., t + 1., r - 1., b - 1.], radius - 1., fill);
    }

    /// One reflected hairline and one soft lower edge. All layers use the
    /// same sub-pixel rectangle, including while crossing child windows.
    fn glass(&mut self, bounds: [f64; 4], radius: f64, face: u32, edge: u32) {
        let [l, t, r, b] = bounds;
        let u = self.unit();
        let shade = tint(self.colors.soft, self.colors.ink, 0.16);
        self.shape([l, t + u, r, b + u], radius, shade);
        self.surface(bounds, radius, face, edge);
        let light = tint(face, 0xffffff, if self.colors.dark { 0.22 } else { 0.65 });
        self.shape([l + radius, t + 1., r - radius, t + 1. + u], u, light);
    }

    /// A narrow reflected edge follows the curved face during compression.
    fn lip(&mut self, [l, t, r, _]: [f64; 4], radius: f64, fill: u32) {
        let u = self.unit();
        self.shape(
            [l + radius, t + u, r - radius, t + 1.8 * u],
            u,
            tint(fill, 0xffffff, 0.17),
        );
    }

    fn segment(&mut self, r: RECT, s: State, mark: Indicator) {
        let a = self.colors;
        let u = self.unit();
        let (w, h) = (f64::from(r.right), f64::from(r.bottom));
        let speed = (mark.velocity.abs() / (2200. * u)).min(1.);
        let (radius, stretch) = if a.frosted() {
            ((a.corner() as f64 + 2.) * u, 4. * speed * u)
        } else {
            a.design.control_face().segment(h, u, speed)
        };
        let left = if mark.first { 0. } else { -radius };
        let right = if mark.last { w } else { w + radius };
        let half = mark.width / 2. - 2. * u + stretch;
        let mut l = mark.center - half;
        let mut z = mark.center + half;
        if mark.first {
            l = l.max(u);
        }
        if mark.last {
            z = z.min(w - u);
        }
        let back = [left, 0., right, h];
        let accent = if s.enabled { a.accent } else { a.disabled };
        if a.frosted() {
            self.shape(back, radius, a.soft);
            if s.heat > 0. && !s.checked {
                let pad = (2. + s.press) * u;
                self.shape(
                    [pad, pad, w - pad, h - pad],
                    radius - u,
                    tint(a.soft, a.active, s.heat),
                );
            }
            let pad = (2. + speed + s.press) * u;
            let lens = [l, pad, z, h - pad];
            let fill = tint(a.paper, a.active, speed * 0.65);
            let edge = tint(a.border, a.soft, speed);
            self.glass(lens, radius - u, fill, edge);
            return;
        }
        match a.design.control_face() {
            ControlFace::Rounded => {
                self.shape(back, radius, a.soft);
                if s.heat > 0. && !s.checked {
                    let v = (2. + s.press) * u;
                    self.shape([v, v, w - v, h - v], radius, tint(a.soft, a.active, s.heat));
                }
                // Fade just the outline at speed so it won't cut a glyph
                // when the travelling lens spans neighboring labels.
                let fill = if s.enabled {
                    tint(a.active, a.accent, 0.065 * speed)
                } else {
                    a.paper
                };
                let edge = tint(a.border, accent, 0.66);
                let v = (2. + speed * 1.4 + 1.1 * s.press) * u;
                let body = [l, v, z, h - v];
                self.surface(body, radius, fill, tint(edge, fill, 0.86 * speed));
                self.lip(body, radius, fill);
            }
            ControlFace::Flat => {
                self.surface(back, radius, tint(a.paper, a.hover, s.heat), a.border);
                let pad = u * s.press;
                self.shape(
                    [l + pad, 2. * u + pad, z - pad, h - 2. * u - pad],
                    u,
                    a.active,
                );
                self.shape([l, h - 3. * u, z, h - u], 0., accent);
            }
        }
    }

    fn tab(&mut self, r: RECT, s: State, mark: Indicator, side: bool) {
        let a = self.colors;
        let u = self.unit();
        let (w, h) = (f64::from(r.right), f64::from(r.bottom));
        let speed = (mark.velocity.abs() / (3200. * u)).min(1.);
        let accent = if s.enabled { a.accent } else { a.disabled };
        if side {
            if s.heat > 0. {
                let inset = (1. + s.press) * u;
                self.shape([inset, inset, w - inset, h - inset], 2. * u, s.hover(a));
            }
            // The two windows project one continuous travelling index.
            let half = mark.width / 2. - 2. * u;
            let top = mark.center - half;
            let bottom = mark.center + half;
            if a.frosted() {
                let radius = (a.corner() as f64 + 2.) * u;
                let span = mark.width * 0.21 + 6. * speed * u;
                self.shape([0., top, w, bottom], radius, tint(a.active, a.paper, 0.12));
                self.shape(
                    [0., mark.center - span, 3. * u, mark.center + span],
                    1.5 * u,
                    accent,
                );
                return;
            }
            self.shape([0., top, w, bottom], 2. * u, a.active);
            self.shape([0., top, 3. * u, bottom], 0., accent);
            return;
        }

        let (half, base, depth, radius, color) = match a.design.control_face() {
            ControlFace::Rounded => {
                if s.heat > 0. {
                    let v = (7. + 2. * s.press) * u;
                    self.shape([2. * u, v, w - 2. * u, h - v], h / 2., s.hover(a));
                }
                let half = (mark.width * 0.36).min(27. * u) + speed * 17. * u;
                (half, h, (3. - 0.8 * speed) * u, 2. * u, accent)
            }
            ControlFace::Flat => {
                if s.heat > 0. {
                    self.shape([0., u, w, h - u], 2. * u, s.hover(a));
                }
                (mark.width / 2., h, 2. * u, 0., accent)
            }
        };
        self.shape(
            [mark.center - half, base - depth, mark.center + half, base],
            radius,
            color,
        );
    }

    fn action(&mut self, r: RECT, s: State, kind: Button) -> u32 {
        let a = self.colors;
        let u = self.unit();
        let (w, h) = (f64::from(r.right), f64::from(r.bottom));
        let flex = (s.rate.abs() / 27.).min(1.);
        let (x, y, radius) = if a.frosted() {
            (
                (1. + 1.4 * s.press) * u,
                (1. + 1.6 * s.press) * u,
                (a.corner() as f64 + 1. + s.press + flex) * u,
            )
        } else {
            a.design.control_face().action(h, u, s.press, flex)
        };
        let body = [x, y, w - x, h - y];
        let (fill, edge, ink) = match kind {
            Button::Primary if s.enabled => {
                let fill = tint(a.blue, 0, 0.1 * s.heat + 0.14 * s.press);
                (fill, tint(fill, 0, 0.16), a.on_blue)
            }
            Button::Link => {
                if !a.frosted() || s.heat > 0. {
                    self.shape(body, radius, s.hover(a));
                }
                return if s.enabled { a.accent } else { a.disabled };
            }
            _ if s.enabled => (s.hover(a), tint(a.border, a.accent, s.heat), a.ink),
            _ => (a.soft, a.line, a.disabled),
        };
        self.surface(body, radius, fill, edge);
        if s.enabled {
            self.lip(body, radius, fill);
        }
        ink
    }

    pub(crate) fn button(
        &mut self,
        r: RECT,
        s: State,
        kind: Button,
        label: &str,
        font: &Font,
        icon: &Font,
    ) {
        let a = self.colors;
        let ink = if s.enabled { a.ink } else { a.disabled };
        let offset = s.press;
        let v = (self.unit() * offset).round() as i32;
        let title = RECT {
            top: v,
            bottom: r.bottom + v,
            ..r
        };
        if a.contrast && !matches!(kind, Button::Switch(_)) {
            // Most hosts defer to the native control in this mode. Keep the
            // same system foreground/background pair for fully custom hosts.
            let active = s.enabled && (s.checked || s.pressed || matches!(kind, Button::Primary));
            let (bg, fg) = if active {
                (a.blue, a.on_blue)
            } else {
                (a.paper, ink)
            };
            self.panel(inset(r, 1), bg, ink, 0);
            self.text(title, label, font, fg, DT_CENTER);
            return;
        }
        match kind {
            Button::Tab(glyph, mark) | Button::SideTab(glyph, mark) => {
                let side = matches!(kind, Button::SideTab(..));
                self.tab(r, s, mark, side);
                let color = if !s.enabled {
                    a.disabled
                } else if s.checked {
                    a.accent
                } else {
                    tint(a.muted, a.accent, s.heat)
                };
                let width = self.px(15 * label.chars().count() as i32);
                let offset = if glyph.is_empty() { 0 } else { self.px(24) };
                let left = if side {
                    // Keep one text column even when names have different lengths.
                    (r.right - self.px(90)).clamp(self.px(6), self.px(14))
                } else {
                    (r.right - width - offset) / 2
                };
                if offset != 0 {
                    self.text(
                        RECT {
                            left,
                            right: left + self.px(18),
                            ..title
                        },
                        glyph,
                        icon,
                        color,
                        DT_CENTER,
                    );
                }
                self.text(
                    RECT {
                        left: offset + if side { left } else { 0 },
                        ..title
                    },
                    label,
                    font,
                    color,
                    if side { DT_LEFT } else { DT_CENTER },
                );
            }
            Button::Switch(knob) => {
                if s.heat > 0. {
                    self.fill(r, s.hover(a), self.px(a.corner()));
                }
                let left = self.switch(r, s, knob);
                self.text(
                    RECT {
                        left: self.px(8),
                        right: left - self.px(4),
                        ..r
                    },
                    label,
                    font,
                    ink,
                    DT_LEFT,
                );
            }
            Button::Option(mark) => {
                self.segment(r, s, mark);
                let color = if s.enabled && s.checked {
                    a.accent
                } else {
                    ink
                };
                self.text(title, label, font, color, DT_CENTER);
            }
            _ => {
                let color = self.action(r, s, kind);
                self.text(title, label, font, color, DT_CENTER);
            }
        }
    }
}

impl State {
    fn hover(self, a: Palette) -> u32 {
        tint(a.paper, tint(a.hover, a.active, self.press), self.heat)
    }
}

mod value;

#[cfg(test)]
mod tests;

//! Switches and trackbars share the same actuator in the Deck design.
//! Motion changes its grip and shoulders, never the native value or range.
use super::*;
use ui_core::Family;

impl Canvas<'_> {
    fn grip(&mut self, r: RECT, s: State, x: f64, travel: f64, lag: f64) {
        let a = self.colors;
        let u = self.unit();
        let y = f64::from(r.bottom) / 2.;
        let ry = ((8.5 + 0.5 * s.heat - s.press) * u).min(y);
        let rx = (6.7 - 0.7 * s.press + 1.5 * lag.abs()) * u;
        let cx = x + lag * u;
        // Clamp only the shoulders near an endpoint: the hairline always
        // tracks the OS position, including on immediate reversal.
        let l = (cx - rx).max(0.);
        let z = (cx + rx).min(f64::from(r.right));
        let face = tint(a.paper, a.active, 0.4 * s.heat);
        let edge = if s.enabled { a.muted } else { a.disabled };
        self.key([l, y - ry, z, y + ry], s.press, face, edge);
        let top = y - ry + 3. * u;
        let bottom = y + ry - 3.5 * u;
        let cap = tint(edge, a.signal(s.enabled), travel);
        self.shape([x - u, top, x + u, bottom], 0.5 * u, cap);
    }

    pub(super) fn switch(&mut self, r: RECT, s: State, knob: Spring) -> i32 {
        let a = self.colors;
        let u = self.unit();
        let cy = f64::from(r.bottom) * 0.5;
        let half = (10. * u).min(cy);
        let right = f64::from(r.right) - 8. * u;
        let left = right - 4. * half;
        let k = knob.value();
        let speed = (knob.velocity().abs() / 14.).min(1.);
        let track = [left, cy - half, right, cy + half];
        let cx = left + half + k * 2. * half;
        let ink = if s.enabled { a.ink } else { a.disabled };
        if a.contrast {
            self.surface(track, half, a.paper, ink);
            let d = half - 2. * u;
            self.shape([cx - d, cy - d, cx + d, cy + d], d, ink);
        } else if a.frosted() {
            let on = if s.enabled {
                tint(a.blue, 0, s.press * 0.10)
            } else {
                a.disabled
            };
            let off = if s.enabled {
                tint(a.muted, a.border, 0.38)
            } else {
                a.border
            };
            let fill = tint(off, on, k);
            self.surface(track, half, fill, tint(fill, a.ink, 0.12));
            self.lip(track, half, fill);
            // Let the pearl lengthen in flight without moving the hit box.
            let ry = half * (0.73 + 0.04 * s.heat - 0.08 * s.press - 0.04 * speed);
            let rx = ry + half * (0.28 * s.press + 0.52 * speed);
            let l = (cx - rx).max(left + 1.6 * u);
            let z = (cx + rx).min(right - 1.6 * u);
            self.shape([l, cy - ry + u, z, cy + ry + u], ry, tint(fill, 0, 0.20));
            self.shape([l, cy - ry, z, cy + ry], ry, a.on_blue);
        } else {
            match a.design.family() {
                Family::Island => {
                    // A constant light thumb keeps its contrast at midpoint.
                    let blue = if s.enabled {
                        tint(a.blue, 0, 0.1 * s.heat)
                    } else {
                        a.disabled
                    };
                    let off = if s.enabled {
                        tint(tint(a.muted, a.border, 0.4), 0, 0.16)
                    } else {
                        a.disabled
                    };
                    let fill = tint(off, blue, k);
                    self.shape(track, half, fill);
                    self.lip(track, half, fill);
                    let ry = half * (0.64 + 0.08 * s.heat - 0.11 * s.press - 0.06 * speed);
                    let rx = ry + half * (0.31 * s.press + 0.46 * speed);
                    let l = (cx - rx).max(left + 1.5 * u);
                    let z = (cx + rx).min(right - 1.5 * u);
                    self.shape([l, cy - ry, z, cy + ry], ry, a.on_blue);
                }
                Family::Deck => {
                    self.surface(track, 4. * u, a.soft, a.border);
                    let slot = [left + 4. * u, cy - 2. * u, right - 4. * u, cy + 2. * u];
                    self.shape(slot, u, a.border);
                    self.shape([slot[0], slot[1], cx, slot[3]], u, a.signal(s.enabled));
                    self.grip(r, s, cx, k, -speed * knob.velocity().signum());
                }
                Family::Index => {
                    let d = 8. * u;
                    let active = if s.enabled { a.accent } else { a.disabled };
                    let edge = tint(if s.enabled { a.muted } else { ink }, active, k);
                    self.surface([left + u, cy - d, right - u, cy + d], 2. * u, a.paper, edge);
                    let ry = d - (2. + 0.65 * s.press) * u;
                    let rx = ry + 2.5 * speed * u;
                    self.shape([cx - rx, cy - ry, cx + rx, cy + ry], u, edge);
                    let rail = left + 5. * u;
                    self.shape([rail, cy - u, cx - rx, cy + u], 0., active);
                }
            }
        }
        left.round() as i32
    }

    /// A real TRACKBAR_CLASSW at CDDS_PREPAINT. Read both rectangles back
    /// from the control instead of reconstructing its keyboard/drag range.
    pub(crate) fn slider(&mut self, r: RECT, draw: &NMCUSTOMDRAW, motion: &Controls) -> State {
        let h = draw.hdr.hwndFrom;
        let mut thumb = RECT::default();
        let mut channel = RECT::default();
        unsafe {
            SendMessageW(
                h,
                TBM_GETTHUMBRECT,
                None,
                Some(LPARAM((&raw mut thumb) as _)),
            );
            SendMessageW(
                h,
                TBM_GETCHANNELRECT,
                None,
                Some(LPARAM((&raw mut channel) as _)),
            );
        }
        let x = f64::from(thumb.left + thumb.right) / 2.;
        let (state, lag) = motion.scrub(draw, x);
        self.rail(r, channel, state, x, lag.value());
        state
    }

    pub(in crate::settings) fn rail(&mut self, r: RECT, channel: RECT, s: State, x: f64, lag: f64) {
        let y = f64::from(r.bottom) / 2.;
        let a = self.colors;
        let u = self.unit();
        let start = f64::from(channel.left);
        let end = f64::from(channel.right);
        let slider = ui_core::Slider {
            start,
            end,
            unit: u,
            thumb: x,
            lag,
            width: f64::from(r.right),
            height: f64::from(r.bottom),
        };
        let state = Interaction {
            enabled: s.enabled,
            heat: s.heat,
            press: s.press,
            dark: a.dark,
        };
        let style = a.design.resolve(Role::Slider, state);
        let (family, colors) = if a.contrast {
            (Family::Index, a.colors)
        } else {
            (a.design.family(), style.colors)
        };
        if !slider.paint(self, family, colors, state) {
            self.ticks(start, end, y, a.border);
            self.shape([start, y - 2. * u, end, y + 2. * u], u, a.border);
            self.shape([start, y - 2. * u, x, y + 2. * u], u, a.signal(s.enabled));
            self.grip(r, s, x, 1., slider.tail());
        }
    }

    // The fine dividers share one CPU access / GDI flush.
    fn ticks(&mut self, start: f64, end: f64, y: f64, color: u32) {
        let u = self.unit();
        let count = if end - start >= 120. * u { 20 } else { 10 };
        let (width, height) = (self.image.w, self.image.h);
        let bottom = ((y - 4. * u).round() as i32).min(height);
        let pixels = self.image.pixels();
        for i in 0..=count {
            let t = f64::from(i) / f64::from(count);
            let x = (start + (end - start) * t).round() as i32;
            if (0..width).contains(&x) {
                let len = if i % 5 == 0 { 9. } else { 6. };
                let top = (y - u * len).round() as i32;
                for row in top.max(0)..bottom {
                    pixels[(row * width + x) as usize] = color;
                }
            }
        }
    }
}

impl ui_core::Painter for Canvas<'_> {
    fn shape(&mut self, bounds: [f64; 4], radius: f64, rgb: u32) {
        Canvas::shape(self, bounds, radius, rgb);
    }

    fn thumb(&mut self, bounds: [f64; 4], radius: f64, rgb: u32) {
        if self.colors.frosted() {
            self.glass(bounds, radius, rgb, tint(rgb, 0, 0.16));
        } else {
            self.shape(bounds, radius, rgb);
        }
    }
}

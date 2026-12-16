//! Switches and trackbars share a common interaction state.
//! Motion changes its grip and shoulders, never the native value or range.
use super::*;
use ui_core::ControlFace;

impl Canvas<'_> {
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
            match a.design.control_face() {
                ControlFace::Rounded => {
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
                ControlFace::Flat => {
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
        let (face, colors) = if a.contrast {
            (ControlFace::Flat, a.colors)
        } else {
            (a.design.control_face(), style.colors)
        };
        slider.paint(self, face, colors, state);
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

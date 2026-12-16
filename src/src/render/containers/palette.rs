//! Resolve the theme, contrast mode and per-panel overrides once per frame.
//! No model, role or layout checks are needed by the compositor.
use super::*;
use surface::{light, mix};
use ui_core::material::{Bevel, Blur, Edge, Shadow, Tint, Wash};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    top: u32,
    bottom: u32,
    pub ink: u32,
    pub secondary: u32,
    pub accent: u32,
    pub active_ink: u32,
    pub alpha: u32,
    pub dark: bool,
    pub high: Option<Contrast>,
    pub glass: Option<ui_core::Glass>,
}

impl Palette {
    pub(super) fn requests_blur(f: &PanelFrame) -> bool {
        f.design.capabilities().wallpaper_blur
            && f.style.material != Material::Solid
            && (1..100).contains(&f.style.transparency)
            && Self::surface_style(f, f.style.dark).material.is_glass()
    }

    pub(super) fn surface_style(f: &PanelFrame, dark: bool) -> ui_core::Style {
        use ui_core::{Interaction, Role};
        let role = if f.style.layout == Layout::Dock {
            Role::Dock
        } else {
            Role::Panel
        };
        f.design.resolve(
            role,
            Interaction {
                dark,
                heat: f64::from(f.heat) / 255.,
                ..Default::default()
            },
        )
    }
}

impl Palette {
    /// Paint-only glow may extend into a gap. It never enlarges the file target.
    pub(super) fn focus_ring(self, panel: &PanelFrame, slot: &Slot) -> Rect {
        let Some(glass) = self.glass else {
            return slot.bounds;
        };
        if panel.style.layout == Layout::Dock && !panel.style.labels {
            return panel.lens_footprint(slot);
        }
        let mut r = slot.bounds;
        if panel.style.layout == Layout::Grid && slot.label.is_some() {
            r.bottom +=
                dp(panel.dpi, glass.caption_bleed_dip).min(dp(panel.dpi, panel.style.gap) / 2);
        }
        r
    }

    /// The theme supplies a base, not a rewrite of stored local overrides.
    pub(super) fn for_panel(f: &PanelFrame, high: Option<Contrast>) -> Self {
        Self::resolve(f, high, f.design.definition().background)
    }

    pub(super) fn resolve(
        f: &PanelFrame,
        high: Option<Contrast>,
        background: ui_core::BackgroundStyle,
    ) -> Self {
        let mut style = f.style;
        // Apply the global scheme at projection only; panel recipes retain
        // their saved dark variant, material, tint, accent and opacity.
        style.dark |= f.design.dark(crate::settings::theme::system_dark());
        let theme = Self::surface_style(f, style.dark);
        let glass = theme.material.glass(style.dark);
        let stops = match style.layout {
            Layout::Dock => background.dock,
            Layout::Grid | Layout::List => background.panel,
        };
        if high.is_some() {
            // Keep completely hidden chrome hidden. Visible material
            // must not dilute the user's system contrast pair.
            if (glass.is_some() || stops.is_some()) && style.transparency < 100 {
                style.transparency = 0;
            }
            return Self::new(style, high);
        }
        if style.material == Material::Solid {
            return Self {
                glass,
                ..Self::new(style, None)
            };
        }

        // Custom stops define the substrate independently of the optics.
        // The tint, accent and opacity remain properties of this panel.
        if let Some((top, bottom)) = stops {
            let weight = u32::from(background.local_tint) + u32::from(background.local_tint > 127);
            let local = |rgb| mix(0xff000000 | rgb, 0xff000000 | style.tint, weight);
            let mut top = local(top);
            let mut bottom = local(bottom);
            if style.material == Material::Mist {
                (top, bottom) = (mix(top, bottom, 72), mix(bottom, top, 72));
            }
            // A single gradient cannot cover both schemes. Check both ends
            // after the local tint and mist have been applied. If either
            // conflicts with the selected ink, use that scheme's recipe.
            if light(top) != style.dark && light(bottom) != style.dark {
                return Self::themed(style, theme.colors, glass, top, bottom);
            }
        }
        let Some(glass) = glass else {
            return Self::new(style, None);
        };

        // Mix every local tint into the same lit face and cold rim. Fixed
        // weights keep dark pigments legible without a luminance cutoff.
        let local = 0xff000000 | style.tint;
        let light = 0xff000000 | glass.light;
        let cold = 0xff000000 | glass.rim;
        let (face, edge) = if style.dark { (20, 12) } else { (44, 68) };
        let depth = if style.layout == Layout::Dock {
            145
        } else {
            83
        };
        let paper = mix(
            if style.dark { cold } else { light },
            0xff000000 | theme.colors.paper,
            glass.tint.into(),
        );
        let rim = mix(0xff000000 | theme.colors.soft, cold, depth);
        let mut top = mix(paper, local, face);
        let mut bottom = mix(rim, local, edge);
        if style.material == Material::Mist {
            (top, bottom) = (mix(top, bottom, 72), mix(bottom, top, 72));
        }
        let glow = u32::from(f.heat) / 6 + u32::from(f.paint.closed) / 5;
        top = mix(top, light, glow);
        bottom = mix(bottom, top, u32::from(f.paint.closed) / 4);
        Self::themed(style, theme.colors, Some(glass), top, bottom)
    }

    fn themed(
        style: Style,
        colors: ui_core::Colors,
        glass: Option<ui_core::Glass>,
        top: u32,
        bottom: u32,
    ) -> Self {
        let mut palette = Self::gradient(style, top, bottom);
        palette.glass = glass;
        if palette.alpha >= 152 {
            palette.ink = 0xff000000 | colors.ink;
            palette.secondary = mix(
                palette.ink,
                0xff000000 | colors.muted,
                if palette.alpha < 212 { 80 } else { 178 },
            );
            palette.active_ink = mix(palette.active_ink, palette.ink, 65);
        }
        palette
    }

    fn opacity(style: Style) -> u32 {
        ((100 - style.transparency) as u32 * 255 + 50) / 100
    }

    pub fn new(style: Style, high: Option<Contrast>) -> Self {
        if let Some(c) = high {
            return Self {
                top: c.window,
                bottom: c.window,
                ink: c.text,
                secondary: c.text,
                active_ink: c.highlight,
                dark: !light(c.window),
                accent: c.highlight,
                high,
                glass: None,
                alpha: Self::opacity(style),
            };
        }
        let tint = 0xff000000 | style.tint;
        let (top, bottom) = match (style.material, style.dark) {
            (Material::Glass, false) => {
                let porcelain = if light(tint) {
                    tint
                } else {
                    mix(tint, 0xffffffff, 195)
                };
                (
                    mix(porcelain, 0xffffffff, 170),
                    mix(porcelain, 0xffc8d9ef, 40),
                )
            }
            (Material::Glass, true) => (mix(0xff282e3c, tint, 35), mix(0xff131823, tint, 6)),
            (Material::Mist, false) => {
                let fog = if light(tint) {
                    tint
                } else {
                    mix(tint, 0xfff6f6f4, 183)
                };
                (mix(fog, 0xfff6f6f4, 139), mix(fog, 0xffd6dae3, 122))
            }
            (Material::Mist, true) => (mix(0xff262934, tint, 15), mix(0xff1e202a, tint, 12)),
            (Material::Solid, false) => (tint, tint),
            (Material::Solid, true) => {
                let graphite = mix(0xff11131a, tint, 38);
                (graphite, graphite)
            }
        };
        Self::gradient(style, top, bottom)
    }

    fn gradient(style: Style, top: u32, bottom: u32) -> Self {
        let alpha = Self::opacity(style);
        let accent = 0xff000000 | style.accent;
        let dark = !light(mix(top, bottom, 128));
        let ink = if dark || alpha < 152 {
            0xfffafdff
        } else {
            0xff182339
        };
        let secondary = if alpha < 152 {
            ink
        } else {
            mix(ink, bottom, 68)
        };
        let active_ink = if light(accent) == light(top) || dark {
            mix(accent, ink, 130)
        } else {
            mix(accent, ink, 44)
        };
        Self {
            top,
            bottom,
            ink,
            secondary,
            accent,
            active_ink,
            alpha,
            dark,
            high: None,
            glass: None,
        }
    }

    // At low opacity use the desktop glyph rim against unknown wallpaper.
    pub fn text(self, color: u32) -> Option<u32> {
        (self.alpha >= 152 || self.high.is_some()).then_some(color)
    }
}

impl Palette {
    pub(super) fn surface(self, f: &PanelFrame) -> Surface {
        let c = self;
        let glass = f.style.material == Material::Glass;
        let visible = c.high.is_none() && c.alpha != 0;
        let classic = f.style.header == Header::Classic && !f.collapsed && c.high.is_none();
        let tint = Tint {
            top: c.top,
            bottom: c.bottom,
            opacity: c.alpha as u8,
            ease_out: glass,
            wash: classic.then_some(Wash {
                bottom: f.grip.bottom,
                color: c.accent,
                weight: if c.dark { 58 } else { 27 },
            }),
        };
        let profile = f.design.definition().shadow;
        let strength = profile.strength(c.dark, f.heat);
        let shadow = (visible && profile.spread_dip > 0 && strength > 0).then(|| Shadow {
            spread: dp(f.dpi, profile.spread_dip),
            opacity: (c.alpha * strength / 255) as u8,
            lifted: profile.lifted,
        });
        let transmission = (c.alpha * 4).min(256) as u16;
        let blur = (c.high.is_none() && Self::requests_blur(f)).then(|| Blur {
            weight: transmission,
            tint_opacity: if glass {
                self.lit_opacity(f)
            } else {
                tint.opacity
            },
        });
        let diffuse = c.glass.is_some_and(|g| g.diffuse);
        let shade = if c.dark { 0x050b1b } else { 0x486c9e };
        let edge = Edge {
            width: if c.alpha == 0 {
                0
            } else if c.high.is_some() {
                dp(f.dpi, 2)
            } else {
                dp(f.dpi, f.style.border)
            },
            color: c
                .high
                .map_or_else(|| fade(mix(c.bottom, c.ink, 47), c.alpha), |high| high.text),
            bevel: (visible && glass).then(|| Bevel {
                width: dp(f.dpi, c.glass.map_or(6, |g| g.bevel_dip)),
                key: fade(
                    0xff000000 | c.glass.map_or(0xf7fcff, |g| g.key),
                    if c.glass.is_some() {
                        c.alpha + (255 - c.alpha) * c.alpha / 255
                    } else {
                        c.alpha
                    },
                ),
                shade: fade(0xff000000 | c.glass.map_or(shade, |g| g.shade), c.alpha),
                dark: c.dark,
                diffuse,
                caustic: c.glass.map_or(0, |g| g.caustic),
                // Only the immutable, opaque application backdrop is
                // refracted. Live sources are bound via 'blur' above.
                transmission: if diffuse || c.alpha == 255 {
                    0
                } else {
                    transmission
                },
            }),
        };
        Surface {
            contour: f.contour(),
            shadow,
            tint,
            blur,
            edge,
        }
    }

    // Only an available filtered background can carry more colour through
    // clear glass. Keep labels legible and both slider endpoints exact.
    fn lit_opacity(self, f: &PanelFrame) -> u8 {
        let opacity = self.alpha;
        let light = 255 - opacity;
        let paper = opacity.saturating_sub(152) * light / 117;
        let clear = if f.style.layout == Layout::Dock
            && !f.style.labels
            && f.style.header == Header::None
        {
            255 - u32::from(f.paint.closed)
        } else {
            0
        };
        (opacity - (paper * (255 - clear) + (opacity * light / 255) * clear) / 255) as u8
    }
}

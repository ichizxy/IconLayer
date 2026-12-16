//! A single face for the actual menu and its miniature preview.
use crate::{Colors, Design, mix_rgb};

#[derive(Clone, Copy, Debug)]
pub struct MenuStyle {
    pub paper_mix: u8,
    pub hover_uses_active: bool,
    /// None derives the glyph and selected ink from the semantic palette.
    pub icon: Option<u32>,
    pub active: Option<u32>,
    pub radius: i32,
    pub alpha: u8,
    pub shadow: bool,
}

impl MenuStyle {
    pub const DEFAULT: Self = Self {
        paper_mix: 0,
        hover_uses_active: false,
        icon: None,
        active: None,
        radius: 11,
        alpha: 250,
        shadow: true,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct MenuFace {
    pub colors: Colors,
    pub icon: u32,
    pub active: u32,
    pub radius: i32,
    pub alpha: u8,
    pub shadow: bool,
}

impl Design {
    /// None delegates both presentation and colors to the system menu.
    pub fn menu_face(self, system_dark: bool) -> Option<MenuFace> {
        let style = self.definition().menu?;
        let mut colors = self.colors(system_dark);
        colors.paper = mix_rgb(colors.paper, colors.soft, style.paper_mix.into());
        if style.hover_uses_active {
            colors.hover = colors.active;
        }
        Some(MenuFace {
            colors,
            icon: style
                .icon
                .unwrap_or_else(|| mix_rgb(colors.muted, colors.accent, 96)),
            active: style
                .active
                .unwrap_or_else(|| mix_rgb(colors.ink, colors.accent, 106)),
            radius: style.radius,
            alpha: style.alpha,
            shadow: style.shadow,
        })
    }
}

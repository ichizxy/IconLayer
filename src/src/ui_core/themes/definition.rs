//! Theme packages contain data, never host callbacks or permission grants.
use super::{ControlFace, EditorStyle, MenuStyle, PaletteStyle};
use crate::{Colors, ControlMotion, Material, PanelMotion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorScheme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Typography {
    pub family: &'static str,
    pub body: i32,
    pub heading: i32,
    pub title: i32,
    pub caption: i32,
    pub editor_heading: i32,
    pub menu: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emblem {
    Sun,
    Moon,
    Windows,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct PreviewStyle {
    /// Sky, haze, far, middle and near ridges in a settings thumbnail.
    pub colors: [u32; 5],
    pub emblem: Emblem,
    pub tint: u32,
    pub radius: i32,
    pub frost: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct MistStyle {
    pub ice: u32,
    pub sky_weight: u32,
    pub ice_weight: u32,
}

/// Optional gradient stops, in sRGB. None keeps the local recipe.
#[derive(Clone, Copy, Debug)]
pub struct BackgroundStyle {
    pub panel: Option<(u32, u32)>,
    pub dock: Option<(u32, u32)>,
    pub local_tint: u8,
    pub preview: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug)]
pub struct ShadowStyle {
    pub spread_dip: i32,
    pub light: u32,
    pub dark: u32,
    pub heat_divisor: u32,
    pub lifted: bool,
}

impl ShadowStyle {
    pub fn strength(self, dark: bool, heat: u8) -> u32 {
        let base = if dark { self.dark } else { self.light };
        base.saturating_add(u32::from(heat).checked_div(self.heat_divisor).unwrap_or(0))
            .min(255)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RoleStyle {
    pub radius: i32,
    pub material: Material,
    /// Additional tint at full hover for a frosted surface.
    pub heat_tint: u8,
}

impl RoleStyle {
    pub const fn solid(radius: i32) -> Self {
        Self {
            radius,
            material: Material::Solid,
            heat_tint: 0,
        }
    }

    pub const fn frosted(radius: i32, tint: u8, heat_tint: u8) -> Self {
        Self {
            radius,
            material: Material::Frosted { tint },
            heat_tint,
        }
    }

    pub(super) fn material(self, heat: f64) -> Material {
        match self.material {
            Material::Frosted { tint } => Material::Frosted {
                tint: tint
                    .saturating_add((heat.clamp(0., 1.) * f64::from(self.heat_tint)).round() as u8),
            },
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeDefinition {
    /// Bound by the package slot, not by a color recipe. None follows Windows.
    pub scheme: Option<ColorScheme>,
    pub light: Colors,
    pub dark: Colors,
    pub typography: Typography,
    pub preview: PreviewStyle,
    pub mist: MistStyle,
    pub background: BackgroundStyle,
    pub shadow: ShadowStyle,
    pub settings_radius: i32,
    pub settings_frost: bool,
    pub panel: RoleStyle,
    pub dock: RoleStyle,
    pub button_radius: i32,
    /// Initial outer radius in DIP. Does not override user geometry.
    pub panel_radius: Option<i32>,
    pub menu: Option<MenuStyle>,
    pub control_face: ControlFace,
    pub control_motion: ControlMotion,
    pub panel_motion: PanelMotion,
    pub editor: EditorStyle,
    pub palette: PaletteStyle,
}

impl ThemeDefinition {
    pub const BASE: Self = Self {
        scheme: None,
        light: Colors::LIGHT,
        dark: Colors::DARK,
        typography: Typography {
            family: "Microsoft YaHei UI",
            body: 14,
            heading: 15,
            title: 19,
            caption: 13,
            editor_heading: 16,
            menu: 14,
        },
        preview: PreviewStyle {
            colors: [0xc9ebff, 0x68bdff, 0x3e9ef3, 0x1d79dc, 0x0753b2],
            emblem: Emblem::None,
            tint: 0x1064af,
            radius: 5,
            frost: false,
        },
        mist: MistStyle {
            ice: 0x8dabe8,
            sky_weight: 51,
            ice_weight: 63,
        },
        background: BackgroundStyle {
            panel: None,
            dock: None,
            local_tint: 0,
            preview: None,
        },
        shadow: ShadowStyle {
            spread_dip: 15,
            light: 47,
            dark: 76,
            heat_divisor: 0,
            lifted: false,
        },
        settings_radius: 10,
        settings_frost: false,
        panel: RoleStyle::solid(10),
        dock: RoleStyle::solid(10),
        button_radius: 7,
        panel_radius: None,
        menu: None,
        control_face: ControlFace::Rounded,
        control_motion: ControlMotion::DEFAULT,
        panel_motion: PanelMotion::DEFAULT,
        editor: EditorStyle::DEFAULT,
        palette: PaletteStyle::DEFAULT,
    };
}

impl Default for ThemeDefinition {
    fn default() -> Self {
        Self::BASE
    }
}

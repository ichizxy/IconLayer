use crate::{Colors, Glass, PanelMotion, RoleStyle, ShadowStyle, ThemeDefinition};

impl ThemeDefinition {
    pub const FROST: Self = Self {
        light: colors(false),
        dark: colors(true),
        settings_frost: true,
        panel: RoleStyle::frosted(10, 192, 10),
        dock: RoleStyle::frosted(10, 158, 10),
        shadow: ShadowStyle {
            light: 63,
            dark: 98,
            heat_divisor: 20,
            lifted: true,
            ..Self::BASE.shadow
        },
        panel_motion: PanelMotion {
            magnetic: true,
            rolling: true,
            stretch_dip: 23,
            lens: 5.2,
            page: 6.8,
            spread: 0.48,
            ..PanelMotion::DEFAULT
        },
        ..Self::BASE
    };
}

pub(super) const fn colors(dark: bool) -> Colors {
    if dark {
        Colors {
            paper: 0x152833,
            soft: 0x10212b,
            ink: 0xf1f9fc,
            muted: 0xb1c8cf,
            disabled: 0x86a1af,
            line: 0x324954,
            border: 0x486570,
            hover: 0x223e49,
            active: 0x214852,
            accent: 0x85e5ee,
            blue: 0x096f80,
            ..Colors::DARK
        }
    } else {
        Colors {
            paper: 0xf6fafb,
            soft: 0xe7eff2,
            ink: 0x142b3a,
            muted: 0x455e6b,
            disabled: 0x738994,
            line: 0xd4e3e8,
            border: 0xacc5cf,
            hover: 0xe0eef1,
            active: 0xd0e9ee,
            accent: 0x086e80,
            blue: 0x086e80,
            ..Colors::LIGHT
        }
    }
}

pub(super) fn glass(tint: u8, dark: bool) -> Glass {
    Glass {
        tint,
        light: if dark { 0x417481 } else { 0xffffff },
        rim: if dark { 0x071827 } else { 0xafd1df },
        bevel_dip: 4,
        caption_bleed_dip: 3,
        key: 0xf7fcff,
        shade: if dark { 0x050b1b } else { 0x486c9e },
        diffuse: true,
        caustic: 0,
    }
}

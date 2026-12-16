use crate::{Emblem, MenuStyle, MistStyle, PreviewStyle, ThemeDefinition};

pub const DAY: ThemeDefinition = ThemeDefinition {
    preview: PreviewStyle {
        colors: [0x9fd9dd, 0x135069, 0x568b99, 0x35647e, 0x254c67],
        emblem: Emblem::Sun,
        tint: 0xfffae5,
        radius: 11,
        frost: true,
    },
    menu: Some(MenuStyle {
        paper_mix: 128,
        hover_uses_active: true,
        ..MenuStyle::DEFAULT
    }),
    ..ThemeDefinition::FROST
};

pub const NIGHT: ThemeDefinition = ThemeDefinition {
    preview: PreviewStyle {
        colors: [0x162943, 0x66789d, 0x516d94, 0x304d72, 0x1a3556],
        emblem: Emblem::Moon,
        tint: 0xeef6ff,
        radius: 11,
        frost: true,
    },
    mist: MistStyle {
        ice: 0x758ad6,
        sky_weight: 34,
        ice_weight: 63,
    },
    menu: Some(MenuStyle {
        active: Some(0xffffff),
        ..MenuStyle::DEFAULT
    }),
    ..ThemeDefinition::FROST
};

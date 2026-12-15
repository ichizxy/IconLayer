//! Semantic sRGB tokens shared by all renderers (0xRRGGBB).
use super::{Design, themes};

#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub paper: u32,
    pub soft: u32,
    pub ink: u32,
    pub muted: u32,
    pub disabled: u32,
    pub line: u32,
    pub border: u32,
    pub hover: u32,
    pub active: u32,
    pub accent: u32,
    /// Solid action fill (historical name), paired with `on_blue`.
    pub blue: u32,
    pub on_blue: u32,
    pub error: u32,
}

impl Colors {
    pub const LIGHT: Self = Self {
        paper: 0xffffff,
        soft: 0xf4f6fa,
        ink: 0x182335,
        muted: 0x526176,
        disabled: 0x7c8695,
        line: 0xdde2e9,
        border: 0xc8d1de,
        hover: 0xeff5fd,
        active: 0xe6effb,
        accent: 0x155da9,
        blue: 0x1765bf,
        on_blue: 0xffffff,
        error: 0xba2727,
    };
    pub const DARK: Self = Self {
        paper: 0x24272e,
        soft: 0x1a1e25,
        ink: 0xf4f6fa,
        muted: 0xb5c0d0,
        disabled: 0x929aa8,
        line: 0x404651,
        border: 0x535d6c,
        hover: 0x343f50,
        active: 0x253f60,
        accent: 0x8cc4ff,
        blue: 0x2868cf,
        on_blue: 0xffffff,
        error: 0xff9c99,
    };
}

impl Design {
    pub fn colors(self, dark: bool) -> Colors {
        match (self, dark) {
            (Design::Island, false) => Colors::LIGHT,
            (Design::Island, true) => Colors::DARK,
            (Design::Deck, false) => Colors {
                paper: 0xfffcf5,
                soft: 0xede9df,
                ink: 0x25241f,
                muted: 0x635e54,
                disabled: 0x888377,
                line: 0xd9d3c7,
                border: 0xbab4a6,
                hover: 0xf9eddb,
                active: 0xffe4c3,
                accent: 0x933800,
                blue: 0xb64200,
                ..Colors::LIGHT
            },
            (Design::Deck, true) => Colors {
                paper: 0x292925,
                soft: 0x1b1b19,
                ink: 0xfff9eb,
                muted: 0xc4bfb3,
                disabled: 0x99958b,
                line: 0x494740,
                border: 0x646158,
                hover: 0x403830,
                active: 0x523724,
                accent: 0xffb46d,
                blue: 0xc04500,
                ..Colors::DARK
            },
            (Design::Index, false) => Colors {
                paper: 0xfcfdfd,
                soft: 0xeff3f4,
                ink: 0x152628,
                muted: 0x4a6064,
                disabled: 0x78898c,
                line: 0xdbe3e5,
                border: 0xb7c6ca,
                hover: 0xe6eff0,
                active: 0xd9eee8,
                accent: 0x005647,
                blue: 0x036357,
                ..Colors::LIGHT
            },
            (Design::Index, true) => Colors {
                paper: 0x1b2528,
                soft: 0x131b1d,
                ink: 0xedf6f6,
                muted: 0xabbfc3,
                disabled: 0x8ca2a7,
                line: 0x334246,
                border: 0x4f6166,
                hover: 0x233438,
                active: 0x1e433e,
                accent: 0x79e0c3,
                blue: 0x007565,
                ..Colors::DARK
            },
            (Design::Frost, _) => themes::frost::colors(dark),
            (Design::Liquid, _) => themes::liquid::colors(dark),
        }
    }
}

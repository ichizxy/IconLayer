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
        match self {
            Design::Native if dark => Colors::DARK,
            Design::Native => Colors::LIGHT,
            Design::Day | Design::Night => themes::frost::colors(self.dark(dark)),
        }
    }
}

/// Interpolate opaque sRGB channels in 255ths, truncating each channel.
/// Raster interpolation uses a different scale and also carries alpha.
pub fn mix_rgb(a: u32, b: u32, t: u32) -> u32 {
    let channel = |n: u32| ((((a >> n) & 255) * (255 - t) + ((b >> n) & 255) * t) / 255) << n;
    channel(0) | channel(8) | channel(16)
}

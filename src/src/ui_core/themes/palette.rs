//! Quick styles: the projected swatch must be legible before it can be hit.
use crate::{Colors, Design, Rect, Spring, SpringSpec, mix_rgb};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteStyle {
    pub trigger_radius: i32,
    pub open_radius: i32,
    /// Hover/focus stop on the same axis as full expansion.
    pub detent: f64,
    pub readable_at: f64,
    pub drag_select: bool,
    pub precision_rail: bool,
    pub unfold: SpringSpec,
    pub legend: SpringSpec,
    pub flip: SpringSpec,
    pub value: SpringSpec,
    pub press: SpringSpec,
    pub hover: SpringSpec,
}

impl Design {
    pub fn palette_style(self) -> PaletteStyle {
        self.definition().palette
    }
}

impl PaletteStyle {
    pub const DEFAULT: Self = Self {
        trigger_radius: 16,
        open_radius: 22,
        detent: 0.30,
        readable_at: 0.88,
        drag_select: true,
        precision_rail: true,
        unfold: SpringSpec(325, 0.84),
        legend: SpringSpec(155, 0.96),
        flip: SpringSpec(278, 0.86),
        value: SpringSpec(132, 0.74),
        press: SpringSpec(115, 0.7),
        hover: SpringSpec(142, 0.93),
    };

    pub fn paper(self, colors: Colors, contrast: bool) -> u32 {
        if contrast {
            colors.paper
        } else {
            mix_rgb(colors.paper, colors.active, (255. * 0.19) as u32)
        }
    }

    pub fn reveal_start(self, index: usize) -> f64 {
        if matches!(index, 0 | 3) { 0.72 } else { 0.84 }
    }

    pub fn project(self, mut slot: Rect, t: f64, px: impl Fn(i32) -> i32) -> (Rect, i32) {
        let travel = (px(32) - (px(32) as f64 * t).round() as i32).max(px(4) - slot.top);
        slot.top += travel;
        slot.bottom += travel;
        (slot, 0)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PaletteAxis {
    Unfold,
    Legend,
    Flip,
    Value,
    Press,
    Hover,
}

impl PaletteAxis {
    pub fn spring(self, design: Design) -> Spring {
        let style = design.palette_style();
        match self {
            Self::Unfold => style.unfold,
            Self::Legend => style.legend,
            Self::Flip => style.flip,
            Self::Value => style.value,
            Self::Press => style.press,
            Self::Hover => style.hover,
        }
        .spring(0.)
    }
}

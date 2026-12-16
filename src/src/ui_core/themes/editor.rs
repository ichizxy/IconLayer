//! Crop chrome only: never alter the sampled image or the native hit area.
use crate::{Design, Spring, SpringSpec};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorStyle {
    pub preview_ground: u32,
    pub preview_radius: i32,
    pub guide_length: f64,
    pub guide_weight: f64,
    pub badge_roundness: f64,
    /// Closed radius, open radius and maximum velocity stretch in DIP.
    pub sheet_corners: (i32, i32, i32),
    pub contact: SpringSpec,
    pub zoom: SpringSpec,
    pub badge: SpringSpec,
    pub mark: SpringSpec,
    pub sheet: SpringSpec,
}

impl EditorStyle {
    pub const DEFAULT: Self = Self {
        preview_ground: 0x526d91,
        preview_radius: 12,
        guide_length: 15.,
        guide_weight: 2.6,
        badge_roundness: 1.,
        sheet_corners: (7, 14, 8),
        contact: SpringSpec(160, 0.76),
        zoom: SpringSpec(138, 0.74),
        badge: SpringSpec(205, 0.70),
        mark: SpringSpec(202, 0.83),
        sheet: SpringSpec(245, 0.86),
    };

    pub fn sheet_spring(self) -> Spring {
        self.sheet.spring(0.)
    }
}

impl Design {
    pub fn editor_style(self) -> EditorStyle {
        self.definition().editor
    }
}

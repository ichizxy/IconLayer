//! Crop chrome only: never alter the sampled image or the native hit area.
use crate::{Design, Spring};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorStyle {
    pub preview_ground: u32,
    pub preview_radius: i32,
    pub guide_length: f64,
    pub guide_weight: f64,
    pub badge_roundness: f64,
    /// Closed radius, open radius and maximum velocity stretch in DIP.
    pub sheet_corners: (i32, i32, i32),
    sheet_response_ms: u32,
    sheet_damping: f64,
}

impl EditorStyle {
    pub fn sheet_spring(self) -> Spring {
        Spring::new(0., self.sheet_response_ms, self.sheet_damping)
    }
}

impl Design {
    pub fn editor_style(self) -> EditorStyle {
        EditorStyle {
            preview_ground: 0x526d91,
            preview_radius: 12,
            guide_length: 15.,
            guide_weight: 2.6,
            badge_roundness: 1.,
            sheet_corners: (7, 14, 8),
            sheet_response_ms: 245,
            sheet_damping: 0.86,
        }
    }
}

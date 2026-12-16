//! Fractional control geometry. High contrast can force the flat variant.
use crate::Design;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlFace {
    Rounded,
    Flat,
}

impl Design {
    pub fn control_face(self) -> ControlFace {
        self.definition().control_face
    }
}

impl ControlFace {
    /// Outer radius and stretch of a moving segmented selection.
    pub fn segment(self, height: f64, unit: f64, speed: f64) -> (f64, f64) {
        match self {
            Self::Rounded => (height * 0.5, 7. * speed * unit),
            Self::Flat => (2. * unit, 0.),
        }
    }

    /// Horizontal inset, vertical inset and radius under pressure.
    pub fn action(self, height: f64, unit: f64, press: f64, flex: f64) -> (f64, f64, f64) {
        match self {
            // The sides bow out while the top and bottom compress.
            Self::Rounded => (
                (1. + press * 1.8 - flex * 1.4).max(0.) * unit,
                (1. + press * 2.2 + flex * 0.65).max(0.) * unit,
                height * 0.34 + (4. * press + 2. * flex) * unit,
            ),
            Self::Flat => ((1. + press) * unit, (1. + press) * unit, 2. * unit),
        }
    }
}

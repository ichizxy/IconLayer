use super::{Design, Spring};

/// Undamped period in milliseconds and damping ratio (1 = critical).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringSpec(pub u32, pub f64);

impl SpringSpec {
    pub fn spring(self, initial: f64) -> Spring {
        Spring::new(initial, self.0, self.1)
    }
}

#[derive(Clone, Copy)]
pub enum Control {
    Heat,
    Press,
    Toggle,
    Center,
    Width,
    Thumb,
    Step,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlMotion {
    pub heat: SpringSpec,
    pub press: SpringSpec,
    pub toggle: SpringSpec,
    pub center: SpringSpec,
    pub width: SpringSpec,
    pub thumb: SpringSpec,
    pub step: SpringSpec,
}

impl ControlMotion {
    pub const DEFAULT: Self = Self {
        heat: SpringSpec(145, 1.),
        press: SpringSpec(125, 0.64),
        toggle: SpringSpec(192, 0.74),
        center: SpringSpec(218, 0.81),
        width: SpringSpec(195, 0.85),
        thumb: SpringSpec(132, 0.68),
        step: SpringSpec(160, 0.62),
    };
}

impl Control {
    pub fn spring(self, initial: f64, design: Design) -> Spring {
        let motion = design.definition().control_motion;
        match self {
            Self::Heat => motion.heat,
            Self::Press => motion.press,
            Self::Toggle => motion.toggle,
            Self::Center => motion.center,
            Self::Width => motion.width,
            Self::Thumb => motion.thumb,
            Self::Step => motion.step,
        }
        .spring(initial)
    }
}

/// Spring frequencies in units of one local transition duration.
#[derive(Clone, Copy, Debug)]
pub struct PanelMotion {
    pub preview: bool,
    /// A continuous focus lens follows magnified Dock items.
    pub magnetic: bool,
    /// Adjacent page faces share a rolling edge inside each box cell.
    pub rolling: bool,
    pub stretch_dip: i32,
    pub fold: f64,
    pub peek: f64,
    pub page: f64,
    pub lens: f64,
    /// Gaussian radius and lift per unit of scale, in DIPs.
    pub lens_radius_dip: i32,
    pub lens_lift_dip: i32,
    /// Fraction of the panel transition duration spent on a wheel impulse.
    pub scroll_duration: f64,
    pub spread: f64,
}

impl PanelMotion {
    pub const DEFAULT: Self = Self {
        preview: true,
        magnetic: false,
        rolling: false,
        stretch_dip: 18,
        fold: 6.2,
        peek: 6.6,
        page: 7.8,
        lens: 6.,
        lens_radius_dip: 60,
        lens_lift_dip: 8,
        scroll_duration: 0.5,
        spread: 0.55,
    };

    pub fn vertical(self, _vertical_edge: bool, _horizontal_content: bool) -> bool {
        false
    }
}

impl Design {
    pub fn panel_motion(self) -> PanelMotion {
        self.definition().panel_motion
    }
}

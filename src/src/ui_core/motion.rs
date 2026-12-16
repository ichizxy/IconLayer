use super::{Design, Spring, themes};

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

impl Control {
    pub fn spring(self, initial: f64, _design: Design) -> Spring {
        let (response, damping) = match self {
            Self::Heat => (145, 1.),
            Self::Press => (125, 0.64),
            Self::Toggle => (192, 0.74),
            Self::Center => (218, 0.81),
            Self::Width => (195, 0.85),
            Self::Thumb => (132, 0.68),
            Self::Step => (160, 0.62),
        };
        Spring::new(initial, response, damping)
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
    pub spread: f64,
}

impl PanelMotion {
    pub fn vertical(self, _vertical_edge: bool, _horizontal_content: bool) -> bool {
        false
    }
}

impl Design {
    pub fn panel_motion(self) -> PanelMotion {
        let mut motion = PanelMotion {
            preview: true,
            magnetic: false,
            rolling: false,
            stretch_dip: 18,
            fold: 6.2,
            peek: 6.6,
            page: 7.8,
            lens: 6.,
            spread: 0.55,
        };
        if matches!(self, Self::Day | Self::Night) {
            themes::frost::tune(&mut motion);
        }
        motion
    }
}

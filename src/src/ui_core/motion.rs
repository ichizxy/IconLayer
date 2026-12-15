use super::{Design, Family, Spring, themes};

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
    pub fn spring(self, initial: f64, design: Design) -> Spring {
        if design == Design::Liquid {
            return themes::liquid::spring(self, initial);
        }
        let (response, damping) = match self {
            Self::Heat => (145, 1.),
            Self::Press => (125, 0.64),
            Self::Toggle => (192, 0.74),
            Self::Center => (218, 0.81),
            Self::Width => (195, 0.85),
            Self::Thumb => (132, 0.68),
            Self::Step => (160, 0.62),
        };
        // Short-travel keys bottom out sooner; an editor caret has no bounce.
        let (response, damping) = match design.family() {
            Family::Island => (response, damping),
            Family::Deck => (response * 4 / 5, (damping + 0.08_f64).min(1.)),
            Family::Index => (response * 2 / 3, 1.),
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
    axis: Axis,
}

#[derive(Clone, Copy, Debug)]
enum Axis {
    Horizontal,
    Edge,
    Content,
}

impl PanelMotion {
    pub fn vertical(self, vertical_edge: bool, horizontal_content: bool) -> bool {
        match self.axis {
            Axis::Horizontal => false,
            Axis::Edge => vertical_edge,
            Axis::Content => !horizontal_content,
        }
    }
}

impl Design {
    pub fn panel_motion(self) -> PanelMotion {
        let mut motion = PanelMotion {
            preview: false,
            magnetic: false,
            rolling: false,
            stretch_dip: 0,
            fold: 6.2,
            peek: 6.6,
            page: 7.8,
            lens: 6.,
            spread: 0.55,
            axis: Axis::Horizontal,
        };
        match self.family() {
            Family::Island => {
                motion.preview = true;
                motion.stretch_dip = 18;
                match self {
                    Self::Frost => themes::frost::tune(&mut motion),
                    Self::Liquid => themes::liquid::tune(&mut motion),
                    _ => {}
                }
            }
            Family::Deck => {
                motion.page = 8.6;
                motion.lens = 8.6;
                motion.spread = 0.72;
                motion.axis = Axis::Edge;
            }
            Family::Index => {
                motion.page = 5.8;
                motion.lens = 5.8;
                motion.spread = 0.38;
                motion.axis = Axis::Content;
            }
        }
        motion
    }
}

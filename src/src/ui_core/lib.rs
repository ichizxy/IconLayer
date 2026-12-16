//! Platform-neutral UI primitives. Hosts supply input and frame time;
//! renderers consume physical geometry without laying out a second scene.
#![forbid(unsafe_code)]

pub mod budget;
mod cadence;
mod colors;
pub mod crop;
pub mod damage;
pub mod delivery;
mod geometry;
pub mod material;
mod motion;
pub mod popup;
pub mod raster;
pub mod scene;
mod slider;
mod spring;
pub mod text;
mod themes;

pub use cadence::Cadence;
pub use colors::{Colors, mix_rgb};
pub use geometry::{Contour, Point, Rect, corner_inset};
pub use motion::{Control, PanelMotion};
pub use slider::{Painter, Slider};
pub use spring::Spring;
pub use themes::{ControlFace, EditorStyle, Glass, PaletteAxis, PaletteStyle};

/// Visual effects supported by a design, never permission to sample a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub wallpaper_blur: bool,
}

struct Registration {
    id: &'static str,
    label: &'static str,
    capabilities: Capabilities,
}

// Design, ALL and registration() come from designs.tsv in picker order.
include!(concat!(env!("OUT_DIR"), "/designs.rs"));

#[test]
fn registry_pins_the_three_settings_choices() {
    assert_eq!(Design::ALL.map(Design::id), ["day", "night", "native"]);
    assert_eq!(Design::ALL.map(Design::label), ["白天", "黑夜", "原生"]);
    assert_eq!(Design::default(), Design::Day);
    assert_eq!(Design::INITIAL, Design::Day);
    for fallback in [false, true] {
        assert_eq!(
            Design::ALL.map(|d| d.dark(fallback)),
            [false, true, fallback]
        );
    }
    for design in Design::ALL {
        assert_eq!(Design::from_id(design.id()), Some(design));
        assert!(!design.label().is_empty());
    }
    for removed in ["island", "deck", "index", "frost", "liquid"] {
        assert_eq!(Design::from_id(removed), None);
    }
}

impl Default for Design {
    fn default() -> Self {
        Self::INITIAL
    }
}

impl Design {
    pub const INITIAL: Self = Self::Day;

    pub const fn dark(self, fallback: bool) -> bool {
        match self {
            Self::Day => false,
            Self::Night => true,
            Self::Native => fallback,
        }
    }

    pub fn id(self) -> &'static str {
        self.registration().id
    }
    pub fn label(self) -> &'static str {
        self.registration().label
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.id() == id)
    }

    pub fn capabilities(self) -> Capabilities {
        self.registration().capabilities
    }

    /// Optional (tint, accent) for a new or explicitly reset box or Dock.
    /// Once assigned, both colors belong to the panel across design changes.
    pub fn initial_panel_colors(self) -> Option<(u32, u32)> {
        let panel = self.resolve(Role::Panel, Interaction::default());
        panel
            .material
            .is_glass()
            .then_some((panel.colors.soft, panel.colors.accent))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Settings,
    Panel,
    Dock,
    Button,
    Slider,
}

#[derive(Clone, Copy, Debug)]
pub struct Interaction {
    pub dark: bool,
    pub enabled: bool,
    pub heat: f64,
    pub press: f64,
}

impl Default for Interaction {
    fn default() -> Self {
        Self {
            dark: false,
            enabled: true,
            heat: 0.,
            press: 0.,
        }
    }
}

/// Tint weight in 0..=255, independent of user-set opacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Material {
    Solid,
    Frosted { tint: u8 },
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub colors: Colors,
    /// Nominal control/indicator corner in DIP, not an override of local geometry.
    pub radius: i32,
    pub material: Material,
}

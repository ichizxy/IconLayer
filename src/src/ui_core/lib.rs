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
pub use colors::Colors;
pub use geometry::{Contour, Point, Rect, corner_inset};
pub use motion::{Control, PanelMotion};
pub use slider::{Painter, Slider};
pub use spring::Spring;
pub use themes::Glass;

/// Layout compatibility is independent of persistence and color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Island,
    Deck,
    Index,
}

/// Visual effects supported by a design, never permission to sample a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub wallpaper_blur: bool,
}

struct Registration {
    id: &'static str,
    label: &'static str,
    family: Family,
    capabilities: Capabilities,
}

// Design, ALL, LEGACY and registration() come from designs.tsv in picker order.
include!(concat!(env!("OUT_DIR"), "/designs.rs"));

#[test]
fn registry_keeps_previous_preferences_and_comparison_tracks() {
    assert_eq!(Design::default().id(), "island");
    assert_eq!(Design::INITIAL.id(), "frost");
    assert_eq!(Design::LEGACY.map(Design::id), ["island", "deck", "index"]);
    for design in Design::ALL {
        assert_eq!(Design::from_id(design.id()), Some(design));
        assert!(!design.label().is_empty());
    }
    assert_eq!(Design::from_id("Island"), None);
}

impl Default for Design {
    /// Unstyled projections, historical snapshots and v1 preferences.
    fn default() -> Self {
        Self::Island
    }
}

impl Design {
    /// First launch only. An existing record with no design stays Island.
    pub const INITIAL: Self = Self::Frost;

    pub fn id(self) -> &'static str {
        self.registration().id
    }
    pub fn label(self) -> &'static str {
        self.registration().label
    }
    pub fn family(self) -> Family {
        self.registration().family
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

    pub fn resolve(self, role: Role, state: Interaction) -> Style {
        let mut colors = self.colors(state.dark);
        let radius = match (role, self.family()) {
            (Role::Settings, _) if self == Self::Liquid => 14,
            (Role::Button | Role::Slider, _) if self == Self::Liquid => 11,
            (Role::Settings | Role::Panel | Role::Dock, Family::Island) => 10,
            (Role::Settings, Family::Deck) => 5,
            (Role::Panel | Role::Dock, Family::Deck) => 6,
            (Role::Panel | Role::Dock, Family::Index) => 3,
            (_, Family::Island) => 7,
            (_, Family::Deck) => 4,
            (_, Family::Index) => 2,
        };
        let material = match self {
            Self::Frost => themes::frost::material(role, state.heat),
            Self::Liquid => themes::liquid::material(role, state.heat),
            Self::Island | Self::Deck | Self::Index => Material::Solid,
        };
        if !state.enabled {
            colors.accent = colors.disabled;
        }
        Style {
            colors,
            radius,
            material,
        }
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
    Polished { tint: u8 },
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub colors: Colors,
    /// Nominal control/indicator corner in DIP, not an override of local geometry.
    pub radius: i32,
    pub material: Material,
}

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
pub use motion::{Control, ControlMotion, PanelMotion, SpringSpec};
pub use slider::{Painter, Slider};
pub use spring::Spring;
pub use themes::*;

/// Visual effects supported by a design, never permission to sample a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub wallpaper_blur: bool,
}

struct Package {
    id: &'static str,
    label: &'static str,
    day: Design,
    night: Design,
    capabilities: Capabilities,
}

struct Registration {
    theme: Theme,
    definition: &'static ThemeDefinition,
    id: &'static str,
    label: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/designs.rs"));

impl Theme {
    pub const fn id(self) -> &'static str {
        self.package().id
    }

    pub const fn label(self) -> &'static str {
        self.package().label
    }

    pub const fn resolve(self, scheme: ColorScheme) -> Design {
        match scheme {
            ColorScheme::Light => self.package().day,
            ColorScheme::Dark => self.package().night,
        }
    }

    pub const fn supports_scheme(self) -> bool {
        self.package().day.definition().scheme.is_some()
    }
}

#[test]
fn every_package_resolves_in_order_without_duplicating_system_designs() {
    use ColorScheme::{Dark, Light};
    assert_eq!(&Theme::ALL[..2], &[Theme::Default, Theme::Native]);
    assert_eq!(Theme::Default.label(), "默认");
    assert_eq!(Theme::Native.label(), "原生");
    let mut resolved = Vec::new();
    for theme in Theme::ALL {
        let [day, night] = [Light, Dark].map(|scheme| theme.resolve(scheme));
        assert_eq!([day.theme(), night.theme()], [theme; 2]);
        assert_eq!(theme.supports_scheme(), day != night);
        resolved.push(day);
        if theme.supports_scheme() {
            assert_eq!(day.definition().scheme, Some(Light));
            assert_eq!(night.definition().scheme, Some(Dark));
            if theme != Theme::Default {
                assert_eq!(day.id(), format!("{}_day", theme.id()));
                assert_eq!(night.id(), format!("{}_night", theme.id()));
            }
            resolved.push(night);
        } else {
            assert_eq!(day, Design::Native);
            assert_eq!(day.definition().scheme, None);
            assert!(day.definition().menu.is_none());
            assert!(!day.capabilities().wallpaper_blur);
        }
    }
    assert_eq!(resolved, Design::ALL);
}

#[test]
fn registry_keeps_the_original_choices_and_roundtrips_all_ids() {
    let originals = [Design::Day, Design::Night, Design::Native];
    assert_eq!(originals.map(Design::id), ["day", "night", "native"]);
    assert_eq!(originals.map(Design::label), ["白天", "黑夜", "原生"]);
    assert_eq!(Design::default(), Design::Day);
    assert_eq!(Design::INITIAL, Design::Day);
    for fallback in [false, true] {
        assert_eq!(originals.map(|d| d.dark(fallback)), [false, true, fallback]);
    }
    for design in Design::ALL {
        assert_eq!(Design::from_id(design.id()), Some(design));
        assert!(!design.label().is_empty());
    }
    for alias in ["builtin", "custom", "beautified"] {
        assert_eq!(Design::from_id(alias), None);
    }
}

impl Default for Design {
    fn default() -> Self {
        Self::INITIAL
    }
}

impl Design {
    pub const INITIAL: Self = Self::Day;

    pub const fn theme(self) -> Theme {
        self.registration().theme
    }

    pub const fn definition(self) -> &'static ThemeDefinition {
        self.registration().definition
    }

    pub const fn dark(self, fallback: bool) -> bool {
        match self.definition().scheme {
            Some(ColorScheme::Light) => false,
            Some(ColorScheme::Dark) => true,
            None => fallback,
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
        self.theme().package().capabilities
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
    Frosted {
        tint: u8,
    },
    /// Custom optics, indexed by the effective panel darkness.
    Glass(&'static [Glass; 2]),
}

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub colors: Colors,
    /// Nominal control/indicator corner in DIP, not an override of local geometry.
    pub radius: i32,
    pub material: Material,
}

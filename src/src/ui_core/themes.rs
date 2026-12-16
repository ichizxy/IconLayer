//! Role styles and component tokens. Hosts own system colours, source
//! permissions, local opacity, DPI scaling and native input.
use crate::{Design, Interaction, Material, Role, Style};

mod controls;
mod editor;
pub(super) mod frost;
mod palette;
#[cfg(test)]
mod tests;

pub use controls::ControlFace;
pub use editor::EditorStyle;
pub use palette::{PaletteAxis, PaletteStyle};

impl Design {
    pub fn resolve(self, role: Role, state: Interaction) -> Style {
        // The host can request dark glass for an explicitly dark local recipe.
        // Settings and ordinary controls always use the selected scheme.
        let mut colors = match role {
            Role::Panel | Role::Dock if state.dark && self == Self::Day => frost::colors(true),
            _ => self.colors(state.dark),
        };
        if !state.enabled {
            colors.accent = colors.disabled;
        }
        let radius = match role {
            Role::Settings | Role::Panel | Role::Dock => 10,
            Role::Button | Role::Slider => 7,
        };
        let material = match self {
            Self::Day | Self::Night => frost::material(role, state.heat),
            Self::Native => Material::Solid,
        };
        Style {
            colors,
            radius,
            material,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass {
    pub tint: u8,
    pub light: u32,
    pub rim: u32,
    pub bevel_dip: i32,
    /// Extra space below a grid caption, limited by the local cell gap.
    pub caption_bleed_dip: i32,
    pub key: u32,
    pub shade: u32,
    pub diffuse: bool,
    pub caustic: u8,
}

impl Material {
    pub fn is_glass(self) -> bool {
        !matches!(self, Self::Solid)
    }

    pub fn glass(self, dark: bool) -> Option<Glass> {
        match self {
            Self::Solid => None,
            Self::Frosted { tint } => Some(frost::glass(tint, dark)),
        }
    }
}

#[test]
fn role_tints_do_not_imply_wallpaper_access() {
    use crate::{Design, Interaction, Role};
    for design in [Design::Day, Design::Night] {
        for dark in [false, true] {
            for heat in [0., 1.] {
                let state = Interaction {
                    dark,
                    heat,
                    ..Default::default()
                };
                let [settings, panel, dock] = [Role::Settings, Role::Panel, Role::Dock]
                    .map(|role| design.resolve(role, state).material.glass(dark).unwrap());
                assert!(settings.tint > panel.tint && panel.tint > dock.tint);
                assert!(design.capabilities().wallpaper_blur);
            }
        }
    }
}

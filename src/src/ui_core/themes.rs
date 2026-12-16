//! Role styles and component tokens. Hosts own system colours, source
//! permissions, local opacity, DPI scaling and native input.
use crate::{Design, Interaction, Material, Role, Style};

mod controls;
mod definition;
mod editor;
mod frost;
mod menu;
mod palette;
#[cfg(test)]
mod tests;

pub use controls::ControlFace;
pub use definition::*;
pub use editor::EditorStyle;
pub use menu::{MenuFace, MenuStyle};
pub use palette::{PaletteAxis, PaletteStyle};

impl Design {
    pub fn resolve(self, role: Role, state: Interaction) -> Style {
        // The host can request dark glass for an explicitly dark local recipe.
        // Settings and ordinary controls always use the selected scheme.
        let theme = self.definition();
        let mut colors = match role {
            Role::Panel | Role::Dock if state.dark => theme.dark,
            _ => self.colors(state.dark),
        };
        if !state.enabled {
            colors.accent = colors.disabled;
        }
        let tokens = match role {
            // Keep the nominal tint for callers of resolve(). The actual
            // settings pane uses a switch and MistStyle, not panel optics.
            Role::Settings if theme.settings_frost => {
                RoleStyle::frosted(theme.settings_radius, 232, 0)
            }
            Role::Settings => RoleStyle::solid(theme.settings_radius),
            Role::Panel => theme.panel,
            Role::Dock => theme.dock,
            Role::Button => RoleStyle::solid(theme.button_radius),
            // Slider geometry follows the track and ControlFace.
            Role::Slider => RoleStyle::solid(7),
        };
        Style {
            colors,
            radius: tokens.radius,
            material: tokens.material(state.heat),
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
            Self::Glass(variants) => Some(variants[usize::from(dark)]),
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

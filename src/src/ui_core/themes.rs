//! Optical tokens for layered surfaces. Colours are sRGB, not composited
//! pixels. Source permission, local opacity and DPI stay with the host.
use crate::Material;

pub(super) mod frost;
pub(super) mod liquid;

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
            Self::Polished { tint } => Some(liquid::glass(tint, dark)),
        }
    }
}

#[test]
fn role_tints_do_not_imply_wallpaper_access() {
    use crate::{Design, Interaction, Role};
    for design in [Design::Frost, Design::Liquid] {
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
                assert_eq!(
                    design.capabilities().wallpaper_blur,
                    design == Design::Frost
                );
            }
        }
    }
}

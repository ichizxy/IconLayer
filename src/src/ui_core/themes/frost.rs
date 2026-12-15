use crate::{Colors, Glass, Material, PanelMotion, Role};

pub(crate) fn tune(motion: &mut PanelMotion) {
    motion.magnetic = true;
    motion.rolling = true;
    motion.stretch_dip = 23;
    motion.lens = 5.2;
    motion.page = 6.8;
    motion.spread = 0.48;
}

pub(crate) fn colors(dark: bool) -> Colors {
    if dark {
        Colors {
            paper: 0x152833,
            soft: 0x10212b,
            ink: 0xf1f9fc,
            muted: 0xb1c8cf,
            disabled: 0x86a1af,
            line: 0x324954,
            border: 0x486570,
            hover: 0x223e49,
            active: 0x214852,
            accent: 0x85e5ee,
            blue: 0x096f80,
            ..Colors::DARK
        }
    } else {
        Colors {
            paper: 0xf6fafb,
            soft: 0xe7eff2,
            ink: 0x142b3a,
            muted: 0x455e6b,
            disabled: 0x738994,
            line: 0xd4e3e8,
            border: 0xacc5cf,
            hover: 0xe0eef1,
            active: 0xd0e9ee,
            accent: 0x086e80,
            blue: 0x086e80,
            ..Colors::LIGHT
        }
    }
}

pub(crate) fn material(role: Role, heat: f64) -> Material {
    let heat = (heat.clamp(0., 1.) * 10.).round() as u8;
    let tint = match role {
        Role::Settings => 232,
        Role::Panel => 192 + heat,
        Role::Dock => 158 + heat,
        Role::Button | Role::Slider => return Material::Solid,
    };
    Material::Frosted { tint }
}

pub(super) fn glass(tint: u8, dark: bool) -> Glass {
    Glass {
        tint,
        light: if dark { 0x417481 } else { 0xffffff },
        rim: if dark { 0x071827 } else { 0xafd1df },
        bevel_dip: 4,
        caption_bleed_dip: 3,
        key: 0xf7fcff,
        shade: if dark { 0x050b1b } else { 0x486c9e },
        diffuse: true,
        caustic: 0,
    }
}

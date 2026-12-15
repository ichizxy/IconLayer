//! A polished lens: ice-blue key light on an iris-coloured return.
use crate::{Colors, Control, Glass, Material, PanelMotion, Role, Spring};

pub(crate) fn tune(motion: &mut PanelMotion) {
    motion.magnetic = true;
    motion.rolling = true;
    motion.stretch_dip = 26;
    motion.fold = 5.6;
    motion.peek = 6.2;
    motion.lens = 6.4;
    motion.page = 6.0;
    motion.spread = 0.36;
}

// The contact responds quickly; the moving lens trails and rounds out last.
pub(crate) fn spring(control: Control, initial: f64) -> Spring {
    let (response, damping) = match control {
        Control::Heat => (175, 1.0),
        Control::Press => (110, 0.68),
        Control::Toggle => (215, 0.66),
        Control::Center => (232, 0.75),
        Control::Width => (248, 0.72),
        Control::Thumb => (146, 0.74),
        Control::Step => (173, 0.66),
    };
    Spring::new(initial, response, damping)
}

pub(crate) fn colors(dark: bool) -> Colors {
    if dark {
        Colors {
            paper: 0x211f3c,
            soft: 0x15162e,
            ink: 0xf6f5ff,
            muted: 0xc3c3e0,
            disabled: 0x8e90ad,
            line: 0x39395e,
            border: 0x615e92,
            hover: 0x33325b,
            active: 0x39306a,
            accent: 0xc5beff,
            blue: 0x6547d4,
            ..Colors::DARK
        }
    } else {
        Colors {
            paper: 0xfaf9ff,
            soft: 0xeae9ff,
            ink: 0x211c42,
            muted: 0x56557a,
            disabled: 0x7b7b97,
            line: 0xdcdaf4,
            border: 0xb5afe3,
            hover: 0xe8e5ff,
            active: 0xded9ff,
            accent: 0x5138be,
            blue: 0x5c42cf,
            ..Colors::LIGHT
        }
    }
}

pub(crate) fn material(role: Role, heat: f64) -> Material {
    let heat = (heat.clamp(0., 1.) * 14.).round() as u8;
    let tint = match role {
        Role::Settings => 212,
        Role::Panel => 156 + heat,
        Role::Dock => 112 + heat,
        Role::Button | Role::Slider => return Material::Solid,
    };
    Material::Polished { tint }
}

pub(super) fn glass(tint: u8, dark: bool) -> Glass {
    Glass {
        tint,
        light: if dark { 0x638fc7 } else { 0xe3feff },
        rim: if dark { 0x343170 } else { 0x9e91ee },
        bevel_dip: 9,
        caption_bleed_dip: 3,
        key: 0xdfffff,
        shade: if dark { 0x160941 } else { 0x5742c6 },
        diffuse: false,
        caustic: 176,
    }
}

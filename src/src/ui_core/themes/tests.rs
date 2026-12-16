use super::*;
use crate::{Control, Spring};
use std::time::{Duration, Instant};

#[test]
fn system_scheme_only_changes_native_chrome() {
    let paper = |design: Design, dark| {
        design
            .resolve(
                Role::Settings,
                Interaction {
                    dark,
                    ..Default::default()
                },
            )
            .colors
            .paper
    };
    for dark in [false, true] {
        assert_eq!(paper(Design::Day, dark), frost::colors(false).paper);
        assert_eq!(paper(Design::Night, dark), frost::colors(true).paper);
        assert_eq!(
            paper(Design::Native, dark),
            if dark {
                crate::Colors::DARK.paper
            } else {
                crate::Colors::LIGHT.paper
            }
        );
    }
    let recipe = Interaction {
        dark: true,
        ..Default::default()
    };
    assert_eq!(
        Design::Day.resolve(Role::Dock, recipe).colors.paper,
        frost::colors(true).paper
    );
}

#[test]
fn radius_and_finish_follow_the_role() {
    use Design::*;
    use Material::*;
    use Role::*;

    for design in [Day, Night, Native] {
        let radii = [10, 10, 10, 7, 7];
        let styles = [Settings, Panel, Dock, Button, Slider].map(|role| {
            design.resolve(
                role,
                Interaction {
                    heat: 0.5,
                    enabled: false,
                    ..Default::default()
                },
            )
        });
        assert_eq!(styles.map(|s| s.radius), radii);
        assert!(styles.iter().all(|s| s.colors.accent == s.colors.disabled));
        let glass = match design {
            Day | Night => [232, 197, 163].map(|tint| Frosted { tint }),
            _ => [Solid; 3],
        };
        assert_eq!(
            styles.map(|s| s.material),
            [glass[0], glass[1], glass[2], Solid, Solid]
        );
    }
}

#[test]
fn editor_and_palette_keep_their_own_motion() {
    let now = Instant::now();
    let sample = |mut spring: Spring| {
        spring.retarget(1., now, true);
        spring.tick(now + Duration::from_millis(43));
        (spring.value(), spring.velocity())
    };
    for design in [Design::Day, Design::Night, Design::Native] {
        let editor = design.editor_style();
        assert_eq!(editor.sheet_corners, (7, 14, 8));
        assert_eq!(
            sample(editor.sheet_spring()),
            sample(Spring::new(0., 245, 0.86))
        );
        let palette = design.palette_style();
        assert_eq!((palette.detent, palette.readable_at), (0.30, 0.88));
        assert!(palette.drag_select);
        assert_eq!(
            sample(PaletteAxis::Unfold.spring(design)),
            sample(Spring::new(0., 325, 0.84))
        );
        assert_eq!(
            sample(Control::Press.spring(0., design)),
            sample(Spring::new(0., 125, 0.64))
        );
    }
}

#[test]
fn built_in_menu_ink_and_shadow_keep_their_original_values() {
    use crate::mix_rgb;
    for system_dark in [false, true] {
        assert!(Design::Native.menu_face(system_dark).is_none());
        for (design, day) in [(Design::Day, true), (Design::Night, false)] {
            let face = design.menu_face(system_dark).unwrap();
            let colors = design.colors(system_dark);
            let (paper, hover, active) = if day {
                (
                    mix_rgb(colors.paper, colors.soft, 128),
                    colors.active,
                    mix_rgb(colors.ink, colors.accent, 106),
                )
            } else {
                (colors.paper, colors.hover, 0xffffff)
            };
            assert_eq!(
                (face.colors.paper, face.colors.hover, face.active),
                (paper, hover, active)
            );
            assert_eq!(face.icon, mix_rgb(colors.muted, colors.accent, 96));
            assert_eq!((face.radius, face.alpha, face.shadow), (11, 250, true));
            let shadow = design.definition().shadow;
            assert_eq!(
                (shadow.strength(false, 0), shadow.strength(true, 255)),
                (63, 110)
            );
        }
    }
}

#[test]
fn registered_packages_have_usable_controls_and_surface_geometry() {
    for design in Design::ALL {
        let def = design.definition();
        for radius in [
            def.settings_radius,
            def.button_radius,
            def.panel.radius,
            def.dock.radius,
        ] {
            assert!(radius >= 0, "{design:?}: {radius}");
        }
        assert!(
            def.shadow.spread_dip >= 0 && def.preview.radius >= 0,
            "{design:?}"
        );
        assert!(
            def.mist.ice_weight <= 255 && def.mist.sky_weight <= 255,
            "{design:?}"
        );
        let palette = def.palette;
        assert!(
            0. < palette.detent
                && palette.detent < palette.readable_at
                && palette.readable_at <= 1.,
            "{design:?}"
        );
        let editor = def.editor;
        let control = def.control_motion;
        for spec in [
            control.heat,
            control.press,
            control.toggle,
            control.center,
            control.width,
            control.thumb,
            control.step,
            editor.contact,
            editor.zoom,
            editor.badge,
            editor.mark,
            editor.sheet,
            palette.unfold,
            palette.legend,
            palette.flip,
            palette.value,
            palette.press,
            palette.hover,
        ] {
            assert!(
                spec.0 > 0 && spec.1.is_finite() && spec.1 > 0.,
                "{design:?}: {spec:?}"
            );
        }
    }
}

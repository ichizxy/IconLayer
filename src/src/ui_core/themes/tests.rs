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

    for design in Design::ALL {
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
    for design in Design::ALL {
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

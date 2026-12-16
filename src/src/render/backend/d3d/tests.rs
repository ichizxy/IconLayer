use super::*;
use ui_core::{
    Contour,
    material::{Bevel, Edge, Foreground, Shadow, Texture, Tint, Wash},
    raster::fade,
};

#[test]
fn selection_ignores_warmup_and_outliers_and_requires_a_gain() {
    for (gpu, keep) in [(99, false), (95, false), (94, true), (130, false)] {
        let mut choice = Choice::new(true);
        for v in [1, 400, 100, 700, 100, gpu, 100, gpu, 200, gpu, 100, gpu] {
            choice.record(v);
        }
        assert_eq!(matches!(choice, Choice::Gpu), keep);
        assert_eq!(matches!(choice, Choice::Cpu), !keep);
    }
}

#[test]
#[ignore = "requires a hardware D3D11 compute device; no WARP or CPU substitute"]
fn hardware_matches_cpu_with_clips_and_translucent_layers() {
    let before = crate::render::GPU_PATCHES.get();
    let mut gpu = Glass::open(false).expect("D3D11 hardware");
    let bounds = Rect {
        left: -151,
        top: -11,
        right: 924,
        bottom: 709,
    };
    let count = width(bounds) * height(bounds);
    let color = |i: usize| 0xff000000 | ((i as u32).wrapping_mul(451939) & 0xffffff);
    let texture = Texture::new(bounds, 111, 72, (0..111 * 72).map(color).collect()).unwrap();
    let clear = 0x01000000;
    let backdrop = vec![clear; count];
    let mut expected: Vec<_> = (0..count)
        .map(|i| {
            if i % 3 == 0 {
                clear
            } else {
                fade(color(i), (i % 256) as u32)
            }
        })
        .collect();
    let mut actual = expected.clone();
    let art: Vec<_> = (0..count)
        .map(|i| fade(color(i + 28), (i % 256) as u32))
        .collect();
    for (i, weight) in [256, 128, 1, 255, 256, 0, 0].into_iter().enumerate() {
        if matches!(i, 4 | 5) {
            expected.fill(clear);
            actual.fill(clear);
        }
        let area = match i {
            0 => Rect {
                left: -22,
                top: 42,
                right: 471,
                bottom: 411,
            },
            2 => Rect {
                left: 99,
                top: 165,
                ..bounds
            },
            3 => Rect {
                right: -149,
                ..bounds
            },
            _ => bounds,
        };
        let draw = Draw {
            area,
            contour: Contour {
                bounds: Rect {
                    left: -131,
                    top: 11,
                    right: 905,
                    bottom: 690,
                },
                radius: 29,
            },
            shadow: Some(Shadow {
                spread: 13,
                opacity: 45,
                lifted: true,
            }),
            background: (i < 5).then_some((
                Background::Underlay {
                    texture: &texture,
                    clear,
                },
                weight,
            )),
            tint: Tint {
                top: 0xff856622,
                bottom: 0xff464833,
                opacity: 89,
                ease_out: true,
                wash: Some(Wash {
                    color: 0xff522405,
                    bottom: 201,
                    weight: 109,
                }),
            },
            edge: Edge {
                width: 2,
                color: 0x55151515,
                bevel: Some(Bevel {
                    width: 7,
                    ..Default::default()
                }),
            },
            foreground: Foreground {
                bounds,
                pixels: &art,
            },
        };
        Target {
            bounds,
            pixels: &mut expected,
            backdrop: &backdrop,
        }
        .cpu(&mut vec![])
        .draw_surface(draw);
        gpu.draw(
            Target {
                bounds,
                pixels: &mut actual,
                backdrop: &backdrop,
            },
            draw,
        )
        .unwrap();
        if let Some(j) = actual.iter().zip(&expected).position(|(x, y)| x != y) {
            panic!(
                "pass {i}, pixel {j}: D3D {:08x} CPU {:08x}",
                actual[j], expected[j]
            );
        }
    }
    assert_eq!(crate::render::GPU_PATCHES.get() - before, 6);
}

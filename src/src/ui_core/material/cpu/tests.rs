use super::*;
use crate::damage::{Damage, GlassChange};
use crate::material::{Bevel, Blur, Contour, Edge, Foreground, Shadow, Surface, Target, Wash};

fn plane(r: Rect, pixel: impl Fn(i32, i32) -> u32) -> Vec<u32> {
    (r.top..r.bottom)
        .flat_map(|y| (r.left..r.right).map(move |x| (x, y)))
        .map(|(x, y)| pixel(x, y))
        .collect()
}

fn panel() -> Surface {
    Surface {
        contour: Contour {
            bounds: rect(-34, -10, 93, 47),
            radius: 11,
        },
        shadow: Some(Shadow {
            spread: 7,
            opacity: 73,
            lifted: true,
        }),
        blur: Some(Blur {
            weight: 256,
            tint_opacity: 101,
        }),
        tint: Tint {
            top: 0xffb8e1f2,
            bottom: 0xff342719,
            opacity: 155,
            ease_out: true,
            wash: Some(Wash {
                bottom: 5,
                color: 0xfff10192,
                weight: 61,
            }),
        },
        edge: Edge {
            width: 2,
            color: 0xb5405178,
            bevel: Some(Bevel {
                width: 6,
                key: 0xe8d6dfe7,
                shade: 0x88132743,
                caustic: 82,
                transmission: 219,
                ..Default::default()
            }),
        },
    }
}

#[test]
fn lifted_shadow_saturates_at_the_face_then_fades_row_by_row() {
    let mut s = panel();
    s.contour = Contour {
        bounds: rect(0, 0, 10, 10),
        radius: 0,
    };
    s.shadow = Some(Shadow {
        spread: 24,
        opacity: 255,
        lifted: true,
    });
    let bounds = rect(0, 10, 10, 24);
    let mut pixels = [0; 240];
    s.clip(bounds).unwrap().draw(
        &mut Cpu {
            bounds,
            pixels: &mut pixels,
            backdrop: Backdrop::Solid(0),
            scratch: &mut Vec::new(),
        },
        None,
        Foreground {
            bounds: Rect::default(),
            pixels: &[],
        },
    );
    // The first sample of the lifted profile rounds to 256 before packing.
    let alpha = [
        255, 229, 203, 180, 158, 139, 121, 104, 90, 76, 64, 54, 44, 36, 29, 23, 18, 13, 10, 7, 5,
        3, 2, 1,
    ];
    for (i, row) in pixels.chunks_exact(10).enumerate() {
        assert_eq!(row, [alpha[i] << 24; 10], "shadow row {i}");
    }
}

#[test]
fn tall_face_preserves_gradient_phase_in_a_single_pixel_clip() {
    let mut s = panel();
    s.contour = Contour {
        bounds: rect(0, -8_388_608, 1, 8_388_609),
        radius: 0,
    };
    s.tint = Tint {
        top: 0xff000000,
        bottom: 0xffffffff,
        opacity: 255,
        ease_out: false,
        wash: None,
    };
    s.edge.width = 0;
    s.edge.bevel = None;
    let bounds = rect(0, 0, 1, 1);
    let mut pixels = [0];
    s.clip(bounds).unwrap().draw(
        &mut Cpu {
            bounds,
            pixels: &mut pixels,
            backdrop: Backdrop::Solid(0),
            scratch: &mut Vec::new(),
        },
        None,
        Foreground {
            bounds,
            pixels: &[0],
        },
    );
    // Truncating the last row's interpolation weight gives 255/256.
    assert_eq!(pixels[0], 0xfffefefe);
}

#[test]
fn underlay_respects_clear_pixel_layer_order_and_partial_transmission() {
    let bounds = rect(-85, -9, 256, 4);
    let mut s = panel();
    s.contour = Contour { bounds, radius: 0 };
    s.edge.bevel = None;
    s.edge.width = 0;
    let light = 0xffd26532;
    let texture = Texture::new(bounds, 1, 1, vec![light]).unwrap();
    let ink = plane(bounds, |x, _| fade(0xff4387c1, (x - bounds.left) as u32));
    let previous = plane(bounds, |_, y| {
        [0x01000000, 0, 0x82113612, 0xffc2763e][(y - bounds.top) as usize]
    });
    for clear in [0, 0x01000000] {
        for weight in [0, 1, 101, 255, 256] {
            s.blur.as_mut().unwrap().weight = weight;
            let mut pixels = previous.clone();
            s.clip(bounds).unwrap().draw(
                &mut Cpu {
                    bounds,
                    pixels: &mut pixels,
                    backdrop: Backdrop::Solid(clear),
                    scratch: &mut Vec::new(),
                },
                Some(Background::Underlay {
                    texture: &texture,
                    clear,
                }),
                Foreground {
                    bounds,
                    pixels: &ink,
                },
            );
            let tint = Tint {
                opacity: s.blur.unwrap().tint_opacity,
                ..s.tint
            };
            for (i, &dst) in previous.iter().enumerate() {
                let through = if dst == clear {
                    light
                } else {
                    over(light, dst)
                };
                let fill = tint_row(tint, bounds, bounds.top + (i / 256) as i32);
                let expected = over(mix(dst, through, weight.into()), over(fill, ink[i]));
                assert_eq!(
                    pixels[i], expected,
                    "pixel={i}, weight={weight}, clear={clear}"
                );
            }
        }
    }
}

#[test]
fn backend_light_reads_match_a_fully_transmitting_cpu_face_on_an_offset_clip() {
    let bounds = rect(-45, -19, 117, 65);
    let clip = rect(-10, 2, 40, 9);
    let mut s = panel();
    s.blur.as_mut().unwrap().tint_opacity = 0;
    let sky = plane(bounds, |x, y| {
        0xff000000 | ((x as u32 & 255) << 16) | (y as u32 & 255)
    });
    let fog = Fog::new(&sky, w(bounds) as usize);
    let clear = 0x01000000;
    let blank = vec![clear; sky.len()];
    let data = (0..31 * 17).map(|i| 0xff000000 | (i * 17077)).collect();
    let texture = Texture::new(bounds, 31, 17, data).unwrap();
    let mut scratch = Vec::new();
    for (source, backdrop) in [
        (Background::Fog(&fog), &sky),
        (
            Background::Underlay {
                texture: &texture,
                clear,
            },
            &blank,
        ),
    ] {
        let mut pixels = backdrop.clone();
        let target = Target {
            bounds,
            pixels: &mut pixels,
            backdrop: Backdrop::Pixels(backdrop),
        };
        let mut light = plane(clip, |_, _| 0);
        target.read_light(source, clip, &mut light, &mut scratch);
        assert!(light.iter().any(|&p| p != light[0]));
        s.clip(clip).unwrap().draw(
            &mut target.cpu(&mut scratch),
            Some(source),
            Foreground {
                bounds: clip,
                pixels: &vec![0; light.len()],
            },
        );
        let cpu = plane(clip, |x, y| {
            pixels[((y - bounds.top) * w(bounds) + x - bounds.left) as usize]
        });
        assert_eq!(light, cpu);
    }
}

#[test]
fn uniform_backdrop_matches_a_pixel_plane_under_bevels_and_prior_layers() {
    let bounds = rect(-45, -19, 117, 65);
    let s = panel();
    let patch = s.clip(bounds).unwrap();
    let face = patch.face.unwrap();
    let ink = plane(face, |_, _| 0);
    for clear in [0x01000000, 0xff337755] {
        let pixels = plane(bounds, |_, _| clear);
        let render = |backdrop| {
            let mut dst = pixels.clone();
            for p in dst.iter_mut().step_by(7) {
                *p = over(*p, 0x820f3028);
            }
            s.clip(bounds).unwrap().draw(
                &mut Cpu {
                    bounds,
                    pixels: &mut dst,
                    backdrop,
                    scratch: &mut Vec::new(),
                },
                None,
                Foreground {
                    bounds: face,
                    pixels: &ink,
                },
            );
            dst
        };
        assert_eq!(
            render(Backdrop::Solid(clear)),
            render(Backdrop::Pixels(&pixels))
        );
    }
}

#[test]
fn one_pixel_damage_matches_whole_bevel_foreground_and_shadow() {
    let area = rect(-45, -19, 117, 65);
    let sky = plane(area, |x, y| {
        0xff000000 | ((x as u32 & 255) << 16) | (y as u32 & 255)
    });
    let fog = Fog::new(&sky, w(area) as usize);
    let clear = 0x01000000;
    let blank = vec![clear; sky.len()];
    let data = (0..31 * 17).map(|i| 0xff000000 | (i * 17077)).collect();
    let texture = Texture::new(area, 31, 17, data).unwrap();
    for (source, backdrop) in [
        (None, &sky),
        (Some(Background::Fog(&fog)), &sky),
        (
            Some(Background::Underlay {
                texture: &texture,
                clear,
            }),
            &blank,
        ),
    ] {
        let mut s = panel();
        s.edge.bevel.as_mut().unwrap().diffuse = source.is_some();
        let mut base = backdrop.clone();
        for p in base.iter_mut().step_by(7) {
            *p = over(*p, 0x820f3028);
        }
        let mut scratch = Vec::new();
        let mut paint = |pixels: &mut [u32], clip| {
            let Some(patch) = s.clip(clip) else { return };
            let bounds = patch.face.unwrap_or_default();
            let ink = plane(bounds, |x, y| {
                fade(0xfff75d24, ((x * 7 + y * 11) & 255) as u32)
            });
            patch.draw(
                &mut Cpu {
                    bounds: area,
                    pixels,
                    backdrop: Backdrop::Pixels(backdrop),
                    scratch: &mut scratch,
                },
                source,
                Foreground {
                    bounds,
                    pixels: &ink,
                },
            );
        };
        let mut whole = base.clone();
        paint(&mut whole, area);
        let mut strips = base.clone();
        for x in area.left..area.right {
            paint(&mut strips, rect(x, area.top, 1, h(area)));
        }
        assert_ne!(base, whole);
        assert_eq!(strips, whole);
        assert!(scratch.is_empty());
    }
}

#[test]
fn filtered_texel_damage_reconstructs_the_next_frame_without_repainting_the_shadow() {
    let bounds = rect(-45, -19, 117, 65);
    let s = panel();
    let pane = s.filter_bounds().unwrap();
    let clear = 0x01000000;
    let backdrop = vec![clear; (w(bounds) * h(bounds)) as usize];
    let mut data = vec![0xff000000; 31 * 17];
    let old = Texture::new(bounds, 31, 17, data.clone()).unwrap();
    data[8 * 31 + 9] = 0xffffffff;
    let new = Texture::new(bounds, 31, 17, data).unwrap();
    let mut damage = Damage::new(bounds);
    damage.glass(pane, |r| new.changed(&old, r).map(GlassChange::Photo));
    let (patches, _) = damage.finish(None);
    let [dirty] = patches[..] else {
        panic!("expected one photo patch")
    };
    assert_eq!(dirty.intersection(pane), Some(dirty));
    assert!(w(dirty) < w(pane) && h(dirty) < h(pane));
    assert!(!new.changed_in(
        &old,
        Rect {
            left: dirty.right,
            ..bounds
        }
    ));
    let ink = vec![0; (w(pane) * h(pane)) as usize];
    let paint = |pixels: &mut [u32], texture, clip| {
        Paint::new(bounds, clip, pixels).restore(clip, &backdrop);
        s.clip(clip).unwrap().draw(
            &mut Cpu {
                bounds,
                pixels,
                backdrop: Backdrop::Solid(clear),
                scratch: &mut Vec::new(),
            },
            Some(Background::Underlay { texture, clear }),
            Foreground {
                bounds: pane,
                pixels: &ink,
            },
        );
    };
    let mut incremental = backdrop.clone();
    let mut full = backdrop.clone();
    paint(&mut incremental, &old, bounds);
    paint(&mut full, &new, bounds);
    assert_ne!(incremental, full);
    paint(&mut incremental, &new, dirty);
    assert_eq!(incremental, full);
}

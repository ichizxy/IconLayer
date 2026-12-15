//! Deterministic offscreen motion. No file enumeration, HWND or input injection.
use super::*;
use crate::{
    Item,
    model::{LayoutItem, Mods, NativeLayout, Point},
    screens::{Layout, Monitor},
};
use std::time::Instant;

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn dual_panel() -> AppResult<(Desktop, Rect)> {
    // Match the shuffled 69+22 native layout in model/native_tests.rs.
    let mut points = Vec::new();
    let monitors = [(0, 69), (2560, 22)].map(|(left, count)| {
        for i in 0..count {
            let k = (i * 31) % 198;
            points.push(Some(point(left + 20 + k / 9 * 115, 7 + k % 9 * 150)));
        }
        Monitor {
            id: left.to_string(),
            dpi: 144,
            work: Rect {
                left,
                top: 0,
                right: left + 2560,
                bottom: 1394,
            },
        }
    });
    let layout = Layout {
        bounds: Rect {
            left: 0,
            top: 0,
            right: 5120,
            bottom: 1440,
        },
        monitors: monitors.into(),
    };
    let items: Vec<_> = (0..points.len())
        .map(|i| Item {
            name: format!("样本-{i:02}.txt"),
            source: Default::default(),
        })
        .collect();
    let rows = items
        .iter()
        .map(|item| LayoutItem {
            key: None,
            unresolved_leaf: None,
            name: item.name.clone(),
            kind: String::new(),
            modified: None,
            size: None,
        })
        .collect();
    let mut desktop = Desktop::listed_native(
        rows,
        NativeLayout {
            points,
            icon: 74,
            step: point(115, 150),
            grid: true,
            auto: false,
        },
    )?;
    layout.reflow(&items, false, &mut desktop)?;
    Ok((desktop, layout.bounds))
}

#[test]
fn incremental_motion_matches_fresh_pixels() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut d, _) = dual_panel()?;
        let mut images = Images::stock()?;
        // Crop across the seam, with a nonzero origin and some frames
        // partially off-canvas. Compare all pixels, including empty gutters.
        let area = Rect {
            left: 1930,
            top: 85,
            right: 3520,
            bottom: 1160,
        };
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let mut compare = |d: &Desktop, focus| -> AppResult<()> {
            canvas.draw(d, &mut images, focus)?;
            canvas.check_patches(d, &images, focus, &[area])?;
            Ok(())
        };
        let origin = point(2540, 600);
        assert_eq!(d.hit(origin), None);
        d.down(origin, Mods::default());
        // Reverse both axes, cross icons, collapse to lines/points, then
        // move beyond the viewport and back while the selection changes.
        for (x, y) in [
            (2680, 790),
            (2681, 790),
            (2681, 789),
            (3000, 920),
            (3700, 1300),
            (3350, 810),
            (2541, 810),
            (2540, 810),
            (2540, 600),
            (1900, 600),
            (1900, 599),
            (1900, 100),
            (2181, 160),
            (2941, 135),
            (2942, 136),
        ] {
            d.move_to(point(x, y));
            compare(&d, true)?;
        }
        compare(&d, false)?;
        d.up(point(2942, 136));
        compare(&d, true)?;

        d.select_item(0);
        d.set_selected(42, true);
        d.down(point(57, 44), Mods::default());
        for x in [2000, 2010, 2020, 2559, 2560, 2561, 2000] {
            d.move_to(point(x, 150));
            compare(&d, true)?;
        }
        d.cancel();
        compare(&d, true)
    })
}

#[test]
fn clipped_images_keep_the_unclipped_sampling_grid() {
    let image = Image {
        w: 5,
        h: 3,
        data: (0..15)
            .map(|i| if i % 4 == 0 { 0 } else { 0x80402000 + i })
            .collect(),
    };
    let area = Rect {
        left: -12,
        top: 6,
        right: 8,
        bottom: 18,
    };
    let clip = Rect {
        left: -7,
        top: 9,
        right: 0,
        bottom: 15,
    };
    for (w, h, alpha) in [(5, 3, 255), (9, 7, 148), (16, 12, 107), (0, 2, 255)] {
        let mut actual = [0x80402010; 240];
        let mut expected = actual;
        Paint::new(area, clip, &mut actual).image(image.view(), -9, 8, w, h, alpha);
        let mut reference = Paint::new(area, clip, &mut expected);
        for y in 0..h {
            for x in 0..w {
                let src = image.data[(y * image.h / h * image.w + x * image.w / w) as usize];
                reference.dot(-9 + x, 8 + y, fade(src, alpha));
            }
        }
        assert_eq!(actual, expected);
    }
}

#[test]
fn drag_bitmap_uses_the_displayed_footprint_not_the_thumbnail_size() {
    let thumbnail = Image {
        w: 1,
        h: 2,
        data: vec![0x80402010, 0x00123456],
    };
    let image = drag_bitmap(&thumbnail, 3);
    assert_eq!((image.w, image.h), (3, 3));
    assert_eq!(image.data, [0, 0x80402010, 0, 0, 0x80402010, 0, 0, 0, 0]);
}

#[test]
#[ignore = "release measurement: cargo test --release offscreen_motion -- --ignored --nocapture"]
fn offscreen_motion() -> AppResult<()> {
    crate::check::menus::private(|| {
        let (mut desktop, bounds) = dual_panel()?;
        let mut canvas = Canvas::new(bounds, Background::Transparent)?;
        let mut images = Images::stock()?;
        let drag = |i| point(1360 + 25 * i, 270 + i * 2);
        let small = |i| point(96 + 12 * i, 50 + 6 * i);
        let wide = |i| point(96 + 50 * i, 50 + 13 * i);
        for (name, group, path) in [
            ("drag", &[0][..], drag as fn(i32) -> Point),
            ("pair", &[0, 45], drag),
            ("spread", &[0, 42], drag),
            ("marquee", &[], small),
            ("wide_marquee", &[], wide),
        ] {
            let origin = if group.is_empty() {
                point(4, 1)
            } else {
                desktop.select_item(0);
                for &id in &group[1..] {
                    desktop.set_selected(id, true);
                }
                point(57, 44)
            };
            assert_eq!(desktop.hit(origin), group.first().copied());
            desktop.down(origin, Mods::default());
            desktop.move_to(path(0));
            canvas.draw(&desktop, &mut images, true)?;
            assert_eq!(desktop.marquee().is_some(), group.is_empty());
            assert_eq!(
                desktop.frames().iter().filter(|f| f.ghost).count(),
                group.len()
            );
            let mut model = Vec::new();
            let mut draw = Vec::new();
            for cycle in 0..4 {
                for i in (1..=96).chain((0..96).rev()) {
                    let p = path(i);
                    let start = Instant::now();
                    desktop.move_to(p);
                    let paint = Instant::now();
                    canvas.draw(&desktop, &mut images, true)?;
                    let elapsed = paint.elapsed();
                    if cycle != 0 {
                        model.push((paint - start).as_nanos());
                        draw.push(elapsed.as_nanos());
                    }
                }
            }
            for (phase, mut times) in [("move", model), ("draw", draw)] {
                times.sort_unstable();
                let n = times.len();
                let p50 = times[(n - 1) / 2];
                let p95 = times[(95 * n).div_ceil(100) - 1];
                println!("{name} {phase} frames={n} p50_ns={p50} p95_ns={p95}");
            }
            canvas.check_patches(&desktop, &images, true, &[canvas.bounds])?;
            desktop.cancel();
            canvas.draw(&desktop, &mut images, true)?;
            canvas.check_patches(&desktop, &images, true, &[canvas.bounds])?;
        }
        Ok(())
    })
}

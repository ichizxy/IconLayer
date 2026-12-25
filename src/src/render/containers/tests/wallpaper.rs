use super::*;
use crate::render::Wallpaper;
use std::sync::Arc;

// Optional evidence from this private test DIB, never a window or screen grab.
fn capture(canvas: &mut Canvas, name: &str) -> AppResult<()> {
    if let Some(dir) = std::env::var_os("ICON_LAYER_SURFACE_EXPORT") {
        let path = std::path::PathBuf::from(dir).join(format!("{name}.png"));
        let file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
        canvas.dib.image().write(file)?;
    }
    Ok(())
}

#[test]
fn one_canvas_command_can_change_the_finish_without_rebuilding_its_foreground() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-32, -8, 520, 320);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["样本"])?;
        let mut ws = Workspace::default();
        let id = ws.create(Layout::Dock, "常用", placement(&ms[0], 36, 0, 420, 80))?;
        let tab = ws.panel(id).unwrap().active;
        ws.move_items(d.layout_items(), &[0], Some(tab), 0)?;
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        let mut images = Images::stock()?;
        let mut c = Canvas::new(area, Background::Transparent)?;
        c.draw(&d, &mut images, true)?;
        let frame = Arc::new(Wallpaper::new(area, 1, 1, vec![0xff522013]).unwrap());
        assert!(c.set_wallpaper(Some(frame.clone())));
        c.draw(&d, &mut images, true)?;
        let original = c.dib.image();
        let panel = &c.previous.as_ref().unwrap().panels.layers[0];
        let mut s = panel.surface;
        let r = s.contour.bounds;
        let mut pixels = panel.foreground.take().unwrap();
        let y = center(r).y;
        let first = ((y - r.top) * w(r)) as usize;
        let at = ((y - area.top) * w(area) + r.left - area.left) as usize;
        assert_eq!(pixels[first], 0, "tint cannot be baked into the cache");
        // Even foreground on a bevel is neither tinted nor filtered.
        pixels[first] = 0xffe408ff;
        let strip = rect(area.left, y, w(area), 1);
        let shadow = rect(r.left - 4, y, 3, 1);
        assert!(s.clip(shadow).unwrap().face.is_none());
        let mut draw = |s: Surface| {
            c.dib.pixels().fill(0x01000000);
            s.clip(strip).unwrap().draw(
                &mut c,
                Some(surface::Source::Live(&frame)),
                Foreground {
                    bounds: r,
                    pixels: &pixels,
                },
            );
            c.dib.image()
        };
        let lit = draw(s);
        assert_eq!(lit.data[at], pixels[first]);
        assert_eq!(
            lit.data[at + 1..at + w(r) as usize],
            original.data[at + 1..at + w(r) as usize]
        );
        assert_ne!(lit.data[at - 2], 0x01000000);
        s.shadow = None;
        assert!(s.clip(shadow).is_none());
        let flat = draw(s);
        assert_eq!(flat.data[at - 2], 0x01000000);
        assert_eq!(
            flat.data[at..at + w(r) as usize],
            lit.data[at..at + w(r) as usize]
        );
        s.blur = None;
        assert_eq!(s.filter_bounds(), None);
        let plain = draw(s);
        assert_eq!(plain.data[at], pixels[first]);
        assert_eq!(plain.data[at + 12], surface::tint_row(s.tint, r, y));
        assert_ne!(plain.data[at + 12], lit.data[at + 12]);
        Ok(())
    })
}

#[test]
fn moving_light_keeps_both_labels_and_icons_sharp_and_skips_the_gap() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-24, -16, 896, 352);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["海岸线", "日落", "初夏", "山谷", "晨雾", "落日余晖"])?;
        let mut ws = Workspace::default();
        let a = ws.create(Layout::Grid, "收藏", placement(&ms[0], 32, 40, 348, 240))?;
        let b = ws.create(Layout::List, "壁纸", placement(&ms[0], 516, 40, 348, 240))?;
        for (id, dark, items) in [(a, false, [0, 1, 2]), (b, true, [3, 4, 5])] {
            let panel = ws.panel_mut(id).unwrap();
            panel.style.dark = dark;
            panel.style.transparency = 34;
            panel.style.radius = 42;
            let tab = panel.active;
            ws.move_items(d.layout_items(), &items, Some(tab), 0)?;
        }
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        let mut images = Images::stock()?;
        for (id, art) in [2, 6, 8, 8, 2, 6].into_iter().enumerate() {
            images.cache_sample(
                id,
                d.board.slot(id).unwrap().image_size,
                &crate::fixture::landscape(art),
            );
        }
        let beam = |x: i32| {
            let pixels = (0..112 * 44)
                .map(|n| {
                    let dx = (area.left + n % 112 * 8 + 4 - x).abs();
                    if dx < 96 { 0xfffff8de } else { 0xff05132f }
                })
                .collect();
            Arc::new(Wallpaper::new(area, 112, 44, pixels).unwrap())
        };
        let [left, right] = [0, 1].map(|i| d.board.frames()[i].bounds);
        let offset = |x, y| ((y - area.top) * w(area) + x - area.left) as usize;
        let indices =
            |r: Rect| (r.top..r.bottom).flat_map(move |y| offset(r.left, y)..offset(r.right, y));
        let mut c = Canvas::new(area, Background::Transparent)?;
        c.draw(&d, &mut images, true)?;
        let fallback = c.dib.image();
        capture(&mut c, "unlit")?;
        let mut sharp = Vec::new();
        for (i, id) in [0, 3].into_iter().enumerate() {
            let slot = d.board.slot(id).unwrap();
            let ink = Palette::for_panel(&d.board.frames()[i], None).ink;
            let letters: Vec<_> = indices(slot.label.unwrap())
                .filter(|&k| fallback.data[k] == ink)
                .collect();
            assert!(!letters.is_empty());
            println!("label {id}: {} opaque glyph pixels", letters.len());
            sharp.extend(letters);
            sharp.extend(indices(slot.icon));
        }
        let gap = offset(center(area).x, center(left).y);
        let mut samples = Vec::new();
        let [x0, x1] = [0, 3].map(|id| center(d.board.slot(id).unwrap().icon).x);
        for (name, x) in [
            ("dark", -200),
            ("left", x0),
            ("cross", center(area).x),
            ("right", x1),
            ("return", -200),
        ] {
            assert!(c.submitted(c.layer_frame()));
            assert!(c.set_wallpaper(Some(beam(x))));
            // A matching colour alone cannot show that the gap wasn't repainted.
            c.dib.pixels()[gap] = 0xffaa5533;
            c.draw(&d, &mut images, true)?;
            assert_eq!(c.dib.pixels()[gap], 0xffaa5533);
            c.dib.pixels()[gap] = fallback.data[gap];
            c.check_patches(&d, &images, true, &[area, rect(x0, area.top, 1, h(area))])?;
            let pixels = c.dib.pixels();
            assert!(sharp.iter().all(|&k| pixels[k] == fallback.data[k]));
            for r in [left, right] {
                for (x, y) in [(r.left, r.top), (r.right - 7, r.bottom - 7)] {
                    assert!(indices(rect(x, y, 7, 7)).all(|k| pixels[k] == fallback.data[k]));
                }
            }
            samples.push([x0, x1].map(|x| pixels[offset(x, left.bottom - 24)] & 255));
            println!(
                "{name}: blue={:?}, dirty={:?}",
                samples.last().unwrap(),
                c.layer_frame().dirty
            );
            capture(&mut c, name)?;
            assert!(c.submitted(c.layer_frame()));
            assert!(!c.set_wallpaper(Some(beam(x))));
            c.draw(&d, &mut images, true)?;
            assert!(c.layer_frame().dirty.is_none());
        }
        assert_eq!(samples[0][0], samples[2][0]);
        assert!(samples[2][1] < samples[3][1]);
        assert_eq!(samples[0], samples[4]);
        for (i, frame) in [1, 3].into_iter().enumerate() {
            assert!(samples[frame][i] > samples[0][i] + 30);
            assert_eq!(samples[frame][1 - i], samples[0][1 - i]);
        }
        assert!(c.set_wallpaper(None));
        c.draw(&d, &mut images, true)?;
        assert!(c.dib.pixels() == fallback.data);

        // Change only texels outside the left pane. The filter halo reaches
        // its interior, but neither its shadow nor the right pane.
        assert!(c.set_wallpaper(Some(beam(-200))));
        c.draw(&d, &mut images, true)?;
        let before = c.dib.image();
        assert!(c.submitted(c.layer_frame()));
        assert!(c.set_wallpaper(Some(beam(left.left - 96))));
        c.draw(&d, &mut images, true)?;
        let halo = c.layer_frame().dirty.unwrap();
        println!("off-pane light: halo={halo:?}");
        assert_eq!(intersection(halo, left), Some(halo));
        assert!(w(halo) < 48);
        assert!(indices(halo).any(|k| c.dib.pixels()[k] != before.data[k]));
        c.check_patches(&d, &images, true, &[area])?;
        let shadow = offset(left.left - 3, center(left).y);
        assert_ne!(c.dib.pixels()[shadow], 0x01000000);
        assert!(c.submitted(c.layer_frame()));
        let first = ws.panel_mut(a).unwrap();
        first.placement.x += 66;
        first.style.radius = 12;
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        c.draw(&d, &mut images, true)?;
        assert_eq!(c.dib.pixels()[shadow], 0x01000000);
        assert!(!c.layer_frame().dirty.unwrap().overlaps(right));
        c.check_patches(&d, &images, true, &[area])?;
        capture(&mut c, "moved")?;
        c.contrast = Some(Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xffffff00,
            active_text: 0xff000000,
        });
        c.draw(&d, &mut images, true)?;
        assert!(c.wallpaper.is_none() && !c.set_wallpaper(Some(beam(x1))));
        assert_eq!(c.dib.pixels()[offset(x1, right.bottom - 24)], 0xff000000);
        capture(&mut c, "contrast")?;
        Ok(())
    })
}

fn source(area: Rect, center: i32) -> Arc<Wallpaper> {
    let (cols, rows) = ((w(area) + 7) / 8, (h(area) + 7) / 8);
    let pixels = (0..cols * rows)
        .map(|i| {
            let x = area.left + (i % cols) * 8 + 4;
            let y = (i / cols) * 8;
            if (112..216).contains(&y) {
                if x & 8 == 0 { 0xfffafafa } else { 0xff020202 }
            } else if (x - center).abs() < 62 {
                0xffff6830
            } else {
                0xff073778
            }
        })
        .collect();
    Arc::new(Wallpaper::new(area, cols as usize, rows as usize, pixels).unwrap())
}

#[test]
fn live_foreground_survives_only_unchanged_ui_and_never_contains_light() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-60, 0, 540, 400);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["山海"])?;
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 40, 32, 406, 312))?;
        let tab = ws.panel(grid).unwrap().active;
        ws.move_items(d.layout_items(), &[0], Some(tab), 0)?;
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        let mut images = Images::stock()?;
        let mut c = Canvas::new(area, Background::Transparent)?;
        c.draw(&d, &mut images, true)?;
        let check =
            |c: &mut Canvas, d: &Desktop, images: &mut Images, cached: bool| -> AppResult<()> {
                c.draw(d, images, true)?;
                let panel = &c.previous.as_ref().unwrap().panels.layers[0];
                let data = panel.foreground.take();
                assert_eq!(data.as_ref().is_some_and(|v| !v.is_empty()), cached);
                panel.foreground.set(data);
                c.check_patches(d, images, true, &[area, rect(132, 0, 1, h(area))])?;
                Ok(())
            };
        let full = |color| Arc::new(Wallpaper::new(area, 1, 1, vec![color]).unwrap());
        for color in [0xff592312, 0xff7654ab] {
            assert!(c.set_wallpaper(Some(full(color))));
            check(&mut c, &d, &mut images, true)?;
        }
        // A late image replaces the stock fallback with no layout change.
        images.cache_sample(
            0,
            d.board.slot(0).unwrap().image_size,
            &Image {
                w: 1,
                h: 1,
                data: vec![0xff1ca864],
            },
        );
        check(&mut c, &d, &mut images, false)?;
        for (i, color) in [0xff123456, 0xff8dc679, 0xff197a02, 0xff918472]
            .into_iter()
            .enumerate()
        {
            assert!(c.set_wallpaper(Some(full(color))));
            check(&mut c, &d, &mut images, true)?;
            match i {
                0 => c.cut.push(0),
                1 => c.editing = Some(crate::render::Editing::Desktop(0)),
                2 => d.set_labels(
                    &text::LabelFont {
                        family: Some("Segoe UI".into()),
                        points: None,
                    },
                    true,
                    |_| {
                        Ok(crate::model::MeasuredLabels {
                            line_px: 16,
                            labels: vec![vec!["山海".into()]],
                            titles: vec![],
                        })
                    },
                )?,
                _ => assert!(c.set_wallpaper(None)),
            }
            check(&mut c, &d, &mut images, false)?;
        }
        Ok(())
    })
}

#[test]
fn live_moving_light_is_screen_anchored_and_only_damages_affected_panes() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-501, -37, 1131, 507);
        let ms = [
            monitor(rect(-501, -37, 501, 507), 96),
            monitor(rect(0, -37, 630, 507), 120),
        ];
        let mut d = sample(&ms, &["海岸", "图库"])?;
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 40, 32, 406, 312))?;
        let dock = ws.create(Layout::Dock, "常用", placement(&ms[1], 36, 0, 416, 80))?;
        for (i, id) in [grid, dock].into_iter().enumerate() {
            let tab = ws.panel(id).unwrap().active;
            ws.move_items(d.layout_items(), &[i], Some(tab), 0)?;
        }
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        let mut images = Images::stock()?;
        let art = Image {
            w: 1,
            h: 1,
            data: vec![0xffbd1754],
        };
        for id in [0, 1] {
            images.cache_sample(id, d.board.slot(id).unwrap().image_size, &art);
        }
        let [a, b] = [0, 1].map(|i| d.board.frames()[i].bounds);
        let p = Point {
            x: a.right - 84,
            y: a.bottom - 58,
        };
        let q = Point {
            x: b.right - 59,
            y: center(b).y,
        };
        let at = |pt: Point| ((pt.y - area.top) * w(area) + pt.x - area.left) as usize;
        let mut c = Canvas::new(area, Background::Transparent)?;
        assert_eq!(c.wallpaper_bounds(), None);
        c.draw(&d, &mut images, true)?;
        let fallback = c.dib.image();
        assert_eq!(c.wallpaper_bounds(), Some(area));
        assert!(c.submitted(c.layer_frame()));
        let mut samples = vec![];
        for x in [p.x, p.x - 151, q.x, p.x] {
            assert!(c.set_wallpaper(Some(source(area, x))));
            assert_eq!(c.layer_frame().dirty, None);
            c.draw(&d, &mut images, true)?;
            let frame = c.layer_frame();
            let dirty = frame.dirty.unwrap();
            assert_ne!(dirty, area);
            if samples.len() == 1 {
                assert_eq!(intersection(dirty, a), Some(dirty));
                assert!(w(dirty) < w(a));
            }
            let pixels = c.dib.pixels();
            assert_eq!(pixels[0], 0x01000000);
            assert_eq!(
                pixels[at(Point {
                    x: a.left,
                    y: a.top
                })],
                fallback.data[at(Point {
                    x: a.left,
                    y: a.top
                })]
            );
            for id in [0, 1] {
                let icon = center(d.board.slot(id).unwrap().icon);
                assert_eq!(pixels[at(icon)], art.data[0]);
            }
            let stripes = |x| {
                pixels[at(Point {
                    x,
                    y: area.top + 168,
                })] & 255
            };
            let delta = stripes(p.x).abs_diff(stripes(p.x + 8));
            assert!(delta <= 1);
            let pair = [pixels[at(p)], pixels[at(q)]];
            println!("x={x} glass={pair:x?} stripes=248->{delta} dirty={dirty:?}");
            samples.push(pair);
            c.check_patches(
                &d,
                &images,
                true,
                &[
                    area,
                    rect(p.x, area.top, 1, h(area)),
                    rect(b.left, b.top, w(b), 1),
                ],
            )?;
            assert!(c.submitted(frame));
            assert!(!c.set_wallpaper(Some(source(area, x))));
            c.draw(&d, &mut images, true)?;
            assert_eq!(c.layer_frame().dirty, None);
        }
        assert_eq!(samples[0], samples[3]);
        let red = |pixel: u32| (pixel >> 16) & 255;
        assert!(red(samples[0][0]) > red(samples[1][0]) + 24);
        assert!(red(samples[2][1]) > red(samples[1][1]) + 24);
        assert!(!c.set_wallpaper(Some(source(rect(0, 0, 1131, 507), 0))));
        assert!(c.set_wallpaper(None));
        c.draw(&d, &mut images, true)?;
        assert!(c.dib.pixels() == fallback.data);
        assert!(!c.set_wallpaper(None));
        // Replace a pending frame, move across the seam and overlap the Dock.
        assert!(c.set_wallpaper(Some(source(area, p.x))));
        assert!(c.set_wallpaper(Some(source(area, q.x))));
        ws.panel_mut(grid).unwrap().placement = placement(&ms[1], 50, 105, 410, 276);
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        d.sync_board();
        c.draw(&d, &mut images, true)?;
        c.check_patches(&d, &images, true, &[area])?;
        assert_eq!(c.dib.pixels()[at(p)], 0x01000000);
        Ok(())
    })
}

#[test]
fn only_translucent_frost_on_a_transparent_canvas_requests_frames() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-75, -24, 524, 392);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &[])?;
        let mut images = Images::stock()?;
        let mut ws = Workspace::default();
        let id = ws.create(Layout::List, "资料", placement(&ms[0], 40, 32, 390, 302))?;
        let frame = source(area, 160);
        let mut c = Canvas::new(area, Background::Transparent)?;
        for (design, material, t, active) in [
            (Design::Day, Material::Mist, 30, true),
            (Design::Native, Material::Glass, 30, false),
            (Design::Night, Material::Mist, 30, true),
            (Design::Day, Material::Glass, 0, false),
            (Design::Day, Material::Glass, 100, false),
            (Design::Day, Material::Solid, 42, false),
            (Design::Native, Material::Glass, 30, false),
            (Design::Day, Material::Glass, 90, true),
        ] {
            let style = &mut ws.panel_mut(id).unwrap().style;
            style.material = material;
            style.transparency = t;
            d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
            d.board.set_design(design);
            c.draw(&d, &mut images, true)?;
            assert_eq!(c.wallpaper_bounds(), active.then_some(area));
            assert_eq!(c.set_wallpaper(Some(frame.clone())), active);
            c.draw(&d, &mut images, true)?;
            if design == Design::Native {
                // A preceding sampled frame must not survive the switch,
                // even if another frame arrives while the switch is drawn.
                let mut fresh = Canvas::new(area, Background::Transparent)?;
                fresh.draw(&d, &mut images, true)?;
                assert!(c.dib.pixels() == fresh.dib.pixels());
            }
            if t == 90 {
                let alpha = c.dib.pixels()[w(area) as usize * 200 + 200] >> 24;
                assert!((26..255).contains(&alpha));
            }
        }
        c.contrast = Some(Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xffaa2277,
            active_text: 0xffffff00,
        });
        c.draw(&d, &mut images, true)?;
        assert_eq!(c.wallpaper_bounds(), None);
        assert!(!c.set_wallpaper(Some(frame.clone())));
        c.contrast = None;
        c.draw(&d, &mut images, true)?;
        assert!(c.set_wallpaper(Some(frame.clone())));
        for bg in [Background::Preview, Background::Solid(0xff555555)] {
            let mut other = Canvas::new(area, bg)?;
            other.draw(&d, &mut images, true)?;
            assert_eq!(other.wallpaper_bounds(), None);
            assert!(!other.set_wallpaper(Some(frame.clone())));
        }
        Ok(())
    })
}

#[test]
fn invalid_or_unbounded_wallpaper_is_rejected() {
    let area = rect(-32, -80, 96, 64);
    for (a, w, h, pixels) in [
        (area, 1, 1, vec![0]),
        (area, usize::MAX, 1, vec![]),
        (area, 2, 1, vec![u32::MAX]),
        (area, 0, 1, vec![]),
        (rect(0, 0, 32769, 1), 1, 1, vec![u32::MAX]),
        (
            Rect {
                left: i32::MIN,
                ..area
            },
            1,
            1,
            vec![u32::MAX],
        ),
    ] {
        assert!(Wallpaper::new(a, w, h, pixels).is_none());
    }
}

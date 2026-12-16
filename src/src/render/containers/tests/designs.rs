//! ICON_LAYER_DESIGN_EXPORT=1 captures the application DIB, not the desktop.
use super::*;
use crate::{fixture, motion_preview::sample::ITEMS};

#[test]
fn panel_and_dock_backgrounds_reach_the_compositor_without_a_wallpaper() -> AppResult<()> {
    let area = rect(0, 0, 640, 480);
    let m = monitor(area, 96);
    let mut ws = Workspace::default();
    ws.create(Layout::Grid, "工作", placement(&m, 40, 36, 384, 224))?;
    ws.create(Layout::Dock, "常用", placement(&m, 40, 0, 480, 80))?;
    let mut board = Board::new(ws, &[], &[m], false);
    let mut canvas = Canvas::new(area, Background::Transparent)?;
    for design in Design::ALL {
        board.set_design(design);
        let profile = design.definition().shadow;
        let dark = design.dark(crate::settings::theme::system_dark());
        let custom = ui_core::BackgroundStyle {
            panel: Some(if dark {
                (0x445566, 0x556677)
            } else {
                (0xfff8ef, 0xf0d6b4)
            }),
            dock: Some(if dark {
                (0x223344, 0x667788)
            } else {
                (0xffecd8, 0xf4c397)
            }),
            local_tint: 32,
            preview: None,
        };
        for mut frame in board.frames().iter().cloned() {
            frame.style.transparency = 0;
            frame.style.border = 0;
            frame.heat = 170;
            let colors = Palette::for_panel(&frame, None);
            let surface = colors.surface(&frame);
            let strength = profile.strength(colors.dark, frame.heat);
            assert_eq!(
                surface.shadow.is_some(),
                profile.spread_dip > 0 && strength > 0
            );
            if let Some(shadow) = surface.shadow {
                assert_eq!(shadow.spread, profile.spread_dip);
                assert_eq!(shadow.opacity, strength as u8);
                assert_eq!(shadow.lifted, profile.lifted);
                assert_eq!(surface.footprint(), inset(frame.bounds, -shadow.spread));
            }
            let surface = Palette::resolve(&frame, None, custom).surface(&frame);
            let stops = if frame.style.layout == Layout::Dock {
                custom.dock
            } else {
                custom.panel
            };
            let (top, bottom) = stops.unwrap();
            let local = |rgb| surface::mix(0xff000000 | rgb, 0xff000000 | frame.style.tint, 32);
            assert_eq!(
                (surface.tint.top, surface.tint.bottom),
                (local(top), local(bottom))
            );
            let r = frame.bounds;
            let p = center(r);
            let one = rect(p.x, p.y, 1, 1);
            surface.clip(one).unwrap().draw(
                &mut canvas,
                None,
                Foreground {
                    bounds: one,
                    pixels: &[0],
                },
            );
            assert_eq!(
                canvas.dib.pixels()[(p.y * w(area) + p.x) as usize],
                surface::tint_row(surface.tint, r, p.y)
            );
            frame.style.material = Material::Solid;
            let solid = Palette::resolve(&frame, None, custom).surface(&frame);
            assert_eq!(solid.tint.top, solid.tint.bottom);
            assert!(solid.blur.is_none() && solid.edge.bevel.is_none());
        }
    }
    Ok(())
}

#[test]
fn incompatible_gradients_restore_the_local_scheme_without_changing_blur() -> AppResult<()> {
    use crate::shelf::edit::RECIPES;
    let m = monitor(rect(0, 0, 640, 480), 96);
    let mut ws = Workspace::default();
    ws.create(Layout::Grid, "工作", placement(&m, 40, 36, 384, 224))?;
    ws.create(Layout::Dock, "常用", placement(&m, 40, 0, 480, 80))?;
    let board = Board::new(ws, &[], &[m], false);
    let plain = ui_core::ThemeDefinition::BASE.background;
    let warm = ui_core::BackgroundStyle {
        panel: Some((0xfff8ef, 0xf0d6b4)),
        dock: Some((0xffecd8, 0xf4c397)),
        local_tint: 36,
        ..plain
    };
    let cool = ui_core::BackgroundStyle {
        panel: Some((0x102a3c, 0x21435a)),
        dock: Some((0x172431, 0x364651)),
        ..warm
    };
    for mut f in board.frames().iter().cloned() {
        for (recipe, background) in [(2, warm), (0, cool), (1, cool)] {
            f.style = RECIPES[recipe].apply(f.style);
            for transparency in [0, 22] {
                f.style.transparency = transparency;
                let expected = Palette::resolve(&f, None, plain).surface(&f);
                let palette = Palette::resolve(&f, None, background);
                let actual = palette.surface(&f);
                assert_eq!(actual.tint.top, expected.tint.top);
                assert_eq!(actual.tint.bottom, expected.tint.bottom);
                assert_eq!(actual.tint.opacity, expected.tint.opacity);
                assert_eq!(actual.blur.is_some(), expected.blur.is_some());
                assert_eq!(palette.accent, 0xff000000 | f.style.accent);
                for stop in [actual.tint.top, actual.tint.bottom] {
                    assert_ne!(surface::light(stop), surface::light(palette.ink));
                    assert_ne!(surface::light(stop), surface::light(palette.secondary));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn frost_turn_keeps_a_single_seam_and_reverses_in_place() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(0, 0, 640, 400);
        let ms = [monitor(area, 144)];
        let mut d = sample(&ms, &["旧页", "新页"])?;
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 20, 20, 340, 180))?;
        let old = ws.panel(grid).unwrap().active;
        let new = ws.add_tab(grid, "图库")?;
        ws.move_items(d.layout_items(), &[0], Some(old), 0)?;
        ws.move_items(d.layout_items(), &[1], Some(new), 0)?;
        ws.activate(old)?;
        let board = Board::new(ws, d.layout_items(), &ms, true);
        {
            let design = Design::Native;
            let mut b = board.clone();
            b.set_design(design);
            b.cycle(grid, 1);
            assert!(b.frames()[0].paint.turn_left.is_none());
        }
        d.board = board;
        d.board.set_design(Design::Day);
        let slot = *d.board.slot(0).unwrap();
        let mut images = Images::stock()?;
        let colors = [0xffff0000, 0xff0000ff];
        for (id, color) in colors.into_iter().enumerate() {
            images.cache_sample(
                id,
                slot.image_size,
                &Image {
                    w: 1,
                    h: 1,
                    data: vec![color],
                },
            );
        }
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let mut high = Canvas::new(area, Background::Transparent)?;
        high.contrast = Some(Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xffffff00,
            active_text: 0xff000000,
        });
        let at = center(slot.icon);
        let start = (at.y * w(area) + slot.icon.left) as usize;
        let line = start..start + w(slot.icon) as usize;
        d.board.cycle(grid, 1);
        let mut crossed = false;
        for dt in [36, 9, 12, 8, 18, 8] {
            d.board.tick(Duration::from_millis(dt));
            d.sync_board();
            let f = &d.board.frames()[0];
            let live = f.slots[0];
            assert_eq!(f.paint.turn_left, Some(new));
            let hit = if live.alpha >= 128 {
                Part::Item(live.id)
            } else {
                Part::Body
            };
            assert_eq!(f.hit(at).unwrap().part, hit);
            let visible = if live.alpha >= 128 {
                live.id
            } else {
                f.paint.slots[0].id
            };
            high.draw(&d, &mut images, true)?;
            assert!(
                high.dib.pixels()[line.clone()]
                    .iter()
                    .all(|&p| p == colors[visible])
            );
            canvas.draw(&d, &mut images, true)?;
            let before = canvas.dib.image();
            let pixels = &before.data[line.clone()];
            let blue = pixels.partition_point(|&p| p & 255 != 0);
            crossed |= blue != 0 && blue != pixels.len();
            assert!(pixels[..blue].iter().all(|p| p & 0xffffff00 == 0xff000000));
            assert!(
                pixels[blue..]
                    .iter()
                    .all(|p| p & 0xff00ffff == 0xff000000 && p & 0xff0000 != 0)
            );
            let content =
                (slot.bounds.top * w(area)) as usize..(slot.bounds.bottom * w(area)) as usize;
            d.board.cycle(grid, -1);
            d.sync_board();
            canvas.draw(&d, &mut images, true)?;
            assert!(canvas.dib.pixels()[content.clone()] == before.data[content]);
        }
        assert!(crossed);
        d.board.set_motion(false);
        assert!(d.board.slot(1).is_some() && !d.board.animating());
        assert!(d.board.frames()[0].paint.turn_left.is_none());
        Ok(())
    })
}

#[test]
fn selection_surrounds_only_the_artwork_and_preserves_the_cell_target() -> AppResult<()> {
    let m = monitor(rect(0, 0, 960, 720), 144);
    let ms = [m];
    let d = sample(&ms, &["图标"])?;
    let mut ws = Workspace::default();
    let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 20, 20, 320, 240))?;
    let panel = ws.panel_mut(grid).unwrap();
    panel.style.gap = 10;
    let tab = panel.active;
    ws.move_items(d.layout_items(), &[0], Some(tab), 0)?;
    let mut board = Board::new(ws, d.layout_items(), &ms, false);
    for design in Design::ALL {
        board.set_design(design);
        let f = &board.frames()[0];
        let slot = f.slots[0];
        let colors = Palette::for_panel(f, None);
        let ring = colors.focus_ring(f, &slot);
        let gap = crate::model::Point {
            x: slot.bounds.middle().x,
            y: slot.bounds.bottom,
        };
        assert_eq!(w(ring), h(ring));
        assert_eq!(ring.intersection(slot.icon), Some(slot.icon));
        assert!(!ring.contains(gap));
        assert!(ring.bottom <= slot.label.unwrap().top);
        assert_eq!(board.hit(gap).unwrap().part, Part::Body);
        assert_eq!(board.target(slot.id).unwrap().bounds, slot.bounds);
    }
    Ok(())
}

#[test]
fn frost_local_accent_survives_design_changes() -> AppResult<()> {
    crate::check::menus::private(|| {
        let m = monitor(rect(0, 0, 640, 480), 96);
        let mut ws = Workspace::default();
        ws.create(Layout::Grid, "冰川", placement(&m, 40, 36, 384, 224))?;
        ws.create(Layout::Dock, "常用", placement(&m, 40, 0, 480, 80))?;
        let mut board = Board::new(ws.clone(), &[], &[m], false);
        for design in Design::ALL.into_iter().chain([Design::INITIAL]) {
            board.set_design(design);
            assert_eq!(board.workspace(), &ws);
            for frame in board.frames() {
                let palette = Palette::for_panel(frame, None);
                assert_eq!(palette.accent, 0xff326be8, "{design:?}");
            }
        }
        Ok(())
    })
}

#[test]
fn frost_local_tint_changes_continuously() -> AppResult<()> {
    crate::check::menus::private(|| {
        let m = monitor(rect(0, 0, 640, 480), 96);
        let mut ws = Workspace::default();
        ws.create(Layout::Grid, "工作", placement(&m, 40, 36, 384, 224))?;
        ws.create(Layout::Dock, "常用", placement(&m, 40, 0, 480, 80))?;
        let mut board = Board::new(ws, &[], &[m], false);
        board.set_design(Design::Day);
        for mut frame in board.frames().iter().cloned() {
            let area = rect(frame.bounds.left, frame.bounds.top, 1, h(frame.bounds));
            let column = |frame: &mut PanelFrame, tint| {
                frame.style.tint = tint;
                let s = Palette::for_panel(frame, None).surface(frame);
                (area.top..area.bottom)
                    .map(|y| surface::tint_row(s.tint, s.contour.bounds, y))
                    .collect::<Vec<_>>()
            };
            for dark in [false, true] {
                for material in [Material::Glass, Material::Mist] {
                    frame.style.dark = dark;
                    frame.style.material = material;
                    for tint in [0xe9f2ff, 0x919192] {
                        let original = column(&mut frame, tint);
                        let adjacent = column(&mut frame, tint - 1);
                        assert_ne!(original, column(&mut frame, 0xc35046));
                        for (a, b) in original.into_iter().zip(adjacent) {
                            for (x, y) in a.to_be_bytes().into_iter().zip(b.to_be_bytes()) {
                                assert!(x.abs_diff(y) <= 1, "{tint:06x}: {a:08x} vs {b:08x}");
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    })
}

#[test]
fn frosted_edges_follow_local_material_and_drop_out_in_high_contrast() -> AppResult<()> {
    let m = monitor(rect(0, 0, 640, 480), 96);
    let mut ws = Workspace::default();
    ws.create(Layout::Grid, "资料", placement(&m, 40, 36, 384, 224))?;
    ws.create(Layout::Dock, "常用", placement(&m, 40, 0, 480, 80))?;
    let mut board = Board::new(ws, &[], &[m], false);
    board.set_design(Design::Night);
    let high = Contrast {
        window: 0xff000000,
        text: 0xffffffff,
        highlight: 0xffaa2277,
        active_text: 0xffffff00,
    };
    for mut frame in board.frames().iter().cloned() {
        frame.style.transparency = 30;
        for dark in [false, true] {
            frame.style.dark = dark;
            for material in [Material::Glass, Material::Mist, Material::Solid] {
                frame.style.material = material;
                let s = Palette::for_panel(&frame, None).surface(&frame);
                assert_eq!(s.tint.opacity, 179);
                assert_eq!(s.blur.is_some(), material != Material::Solid);
                assert!(s.shadow.is_some());
                assert_eq!(s.edge.bevel.is_some(), material == Material::Glass);
                if let Some(b) = s.edge.bevel {
                    assert!(b.diffuse && b.caustic == 0);
                }
                let palette = Palette::for_panel(&frame, Some(high));
                let s = palette.surface(&frame);
                assert_eq!(palette.ink, high.text);
                assert_eq!((s.tint.top, s.tint.bottom), (high.window, high.window));
                assert_eq!(s.tint.opacity, 255);
                assert!(s.shadow.is_none() && s.blur.is_none() && s.edge.bevel.is_none());
            }
        }
    }
    Ok(())
}

#[test]
fn live_designs_and_preview_strip_match_independent_redraws() -> AppResult<()> {
    crate::check::menus::private(|| {
        let root = if std::env::var("ICON_LAYER_DESIGN_EXPORT").as_deref() == Ok("1") {
            fixture::project_target()?;
            let dir = fixture::fresh_dir("designs")?;
            println!("design_capture={}", fixture::evidence(&dir));
            Some(dir)
        } else {
            None
        };
        let area = rect(-360, -40, 970, 550);
        let ms = [monitor(area, 120)];
        let names = ITEMS.map(|n| n.split('.').next().unwrap());
        let mut d = sample(&ms, &names)?;
        let mut images = Images::copy_sample_folder(0, 48)?;
        let folder = images.peek(0, 48).clone();
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 40, 36, 384, 224))?;
        let list = ws.create(Layout::List, "文件", placement(&ms[0], 456, 36, 280, 224))?;
        let dock = ws.create(Layout::Dock, "常用", placement(&ms[0], 132, 0, 512, 80))?;
        ws.panel_mut(list).unwrap().style.dark = true;
        let active = ws.panel(grid).unwrap().active;
        let other = ws.add_tab(grid, "图库")?;
        let groups = [
            (active, 0..8),
            (other, 8..12),
            (ws.panel(list).unwrap().active, 12..16),
            (ws.panel(dock).unwrap().active, 16..24),
        ];
        for (tab, ids) in groups {
            ws.move_items(d.layout_items(), &ids.collect::<Vec<_>>(), Some(tab), 0)?;
        }
        ws.activate(active)?;
        d.board = Board::new(ws, d.layout_items(), &ms, true);
        let mut colors = [2, 6, 8].into_iter().cycle();
        for (id, name) in ITEMS.iter().enumerate() {
            let img = match name.rsplit_once('.') {
                Some((_, "png")) => fixture::landscape(colors.next().unwrap()),
                Some(_) => continue,
                None => folder.clone(),
            };
            for size in [
                d.board.slot(0).unwrap().image_size,
                d.board.slot(16).unwrap().image_size,
            ] {
                images.cache_sample(id, size, &img);
            }
        }
        let mut canvas = Canvas::new(area, Background::Preview)?;
        let mut fresh = Canvas::new(area, Background::Preview)?;
        let mut record = |name: &str, d: &mut Desktop, light: u8| -> AppResult<()> {
            d.sync_board();
            let start = std::time::Instant::now();
            canvas.set_preview_light(light);
            let input = start.elapsed();
            canvas.draw(d, &mut images, true)?;
            if root.is_some() && name.starts_with("Day") {
                println!(
                    "{name}: light={input:?} raster={:?}",
                    start.elapsed() - input
                );
            }
            fresh.set_preview_light(light);
            let old = fresh.previous.take();
            fresh.draw(d, &mut images, true)?;
            assert!(canvas.dib.pixels() == fresh.dib.pixels(), "{name}");
            if let Some(previous) = old {
                let dirty = canvas.previous.as_ref().unwrap().damage(&previous, area);
                assert!(!dirty.contains(&area), "{name}");
                if name.ends_with("-idle") {
                    assert!(dirty.is_empty(), "{name}");
                }
            }
            if !name.ends_with("-idle")
                && let Some(root) = &root
            {
                let path = root.join(format!("{name}.png"));
                let file = std::fs::File::create_new(path).map_err(|e| e.to_string())?;
                canvas.dib.image().write(file)?;
            }
            Ok(())
        };
        d.move_to(center(d.board.slot(19).unwrap().icon));
        let settle = Duration::from_secs(1);
        d.board.tick(settle);
        for design in Design::ALL {
            d.board.set_design(design);
            d.board.tick(settle);
            d.select_item(2);
            record(&format!("{design:?}"), &mut d, 0)?;
            record(&format!("{design:?}-idle"), &mut d, 0)?;
            if let Some(defaults) = design.initial_panel_colors() {
                record(&format!("{design:?}-dawn"), &mut d, 255)?;
                record(&format!("{design:?}-dawn-idle"), &mut d, 255)?;
                record(&format!("{design:?}-dusk"), &mut d, 99)?;
                let glacier = d.board.workspace().clone();
                for (name, colors) in [
                    ("adjacent", (0xe9f2fe, 0x326be8)),
                    ("new", defaults),
                    ("glacier", (0xe9f2ff, 0x326be8)),
                ] {
                    let mut next = glacier.clone();
                    for panel in &mut next.panels {
                        (panel.style.tint, panel.style.accent) = colors;
                    }
                    d.set_workspace(next);
                    d.board.tick(settle);
                    record(&format!("{design:?}-{name}"), &mut d, 0)?;
                }
                assert_eq!(d.board.workspace(), &glacier);
                let click = center(d.board.slot(19).unwrap().icon);
                d.down(click, Default::default());
                assert_eq!(d.pressed(), Some(19));
                record(&format!("{design:?}-press"), &mut d, 0)?;
                d.up(click);
                record(&format!("{design:?}-release"), &mut d, 0)?;
                d.select_item(2);
            }
            d.board.cycle(grid, 1);
            d.board.tick(Duration::from_millis(39));
            record(&format!("{design:?}-turn"), &mut d, 0)?;
            d.board.cycle(grid, -1);
            d.board.tick(settle);
        }
        for design in Design::ALL {
            d.board.set_design(design);
            d.leave();
            let mut snap = |name: &str, d: &mut Desktop| {
                if design == Design::Native {
                    record(name, d, 0)
                } else {
                    record(&format!("{design:?}-{name}"), d, 0)
                }
            };
            let click = center(
                d.board
                    .frames()
                    .iter()
                    .find(|f| f.id == grid)
                    .unwrap()
                    .fold
                    .unwrap(),
            );
            assert!(d.board.down(click));
            d.board.up(click)?;
            d.board.tick(settle);
            snap("compact", &mut d)?;
            let at = center(d.board.frames().last().unwrap().grip);
            d.move_to(at);
            d.board.tick(Duration::from_millis(44));
            snap("enter", &mut d)?;
            d.leave();
            d.board.tick(Duration::from_millis(53));
            snap("reverse", &mut d)?;
            d.move_to(at);
            d.board.tick(settle);
            snap("preview", &mut d)?;
            let peek = &d.board.frames().last().unwrap().paint.peek;
            if !design.panel_motion().preview {
                assert!(peek.is_empty());
                d.leave();
                d.board.tick(settle);
                assert!(d.board.down(at));
                d.board.up(at)?;
                d.board.tick(settle);
                assert!(d.board.visible(0));
                snap("full", &mut d)?;
                continue;
            }
            assert_eq!(peek.len(), 4);
            d.board.drop_feedback(Some(at));
            snap("append", &mut d)?;
            d.board.drop_feedback(None);
            d.move_to(at);
            let item = center(d.board.frames().last().unwrap().paint.peek[0].icon);
            assert!(d.board.down(item));
            d.board.up(item)?;
            d.board.tick(Duration::from_millis(48));
            snap("expand", &mut d)?;
            let slots = &d.board.frames().last().unwrap().slots;
            for (i, slot) in slots.iter().enumerate() {
                assert!(
                    slots[i + 1..]
                        .iter()
                        .all(|s| intersection(slot.icon, s.icon).is_none())
                );
            }
            d.board.tick(settle);
            assert!(!d.board.animating() && d.board.visible(0));
            snap("full", &mut d)?;
        }
        Ok(())
    })
}

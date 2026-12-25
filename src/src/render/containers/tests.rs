use super::*;
use crate::{
    model::{LayoutAction, LayoutItem, ObjectKey, Point, Screen, View, board::Board},
    render::{Background, Canvas},
    screens::Monitor,
    shelf::{Placement, Workspace},
};
use std::time::Duration;

mod backend;
mod designs;
mod dock;
mod gestures;
mod scaling;
mod wallpaper;

fn center(r: Rect) -> Point {
    Point {
        x: r.left + w(r) / 2,
        y: r.top + h(r) / 2,
    }
}

fn monitor(work: Rect, dpi: u32) -> Monitor {
    Monitor {
        id: format!("monitor-{dpi}"),
        work,
        dpi,
    }
}

fn placement(m: &Monitor, x: i32, y: i32, width: i32, height: i32) -> Placement {
    Placement {
        screen: m.id.clone(),
        x,
        y,
        width,
        height,
    }
}

fn sample_items(names: &[&str]) -> Vec<LayoutItem> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| LayoutItem {
            key: Some(ObjectKey {
                identity: i.to_le_bytes().to_vec(),
                leaf: name.as_bytes().to_vec(),
            }),
            unresolved_leaf: None,
            name: (*name).to_owned(),
            kind: String::new(),
            size: None,
            modified: None,
        })
        .collect()
}

fn sample_screen(m: &Monitor, names: &[&str]) -> Screen {
    Screen {
        id: m.id.clone(),
        work: m.work,
        physical_dpi: m.dpi,
        dpi: m.dpi,
        line_px: dp(m.dpi, 16),
        checkboxes: false,
        labels: names.iter().map(|name| vec![name.to_string()]).collect(),
    }
}

fn sample(ms: &[Monitor], names: &[&str]) -> AppResult<Desktop> {
    let screens = ms.iter().map(|m| sample_screen(m, names)).collect();
    let mut desktop = Desktop::listed(sample_items(names), View::default());
    desktop.reflow(screens)?;
    Ok(desktop)
}

#[test]
fn night_keeps_caption_in_its_slot_and_art_full_bleed_through_zoom() -> AppResult<()> {
    crate::check::menus::private(|| {
        for dpi in [96, 144] {
            let area = rect(0, 0, 780, 520);
            let ms = [monitor(area, dpi)];
            let mut d = sample(&ms, &["项目", "海岸"])?;
            let mut ws = Workspace::default();
            let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 30, 28, 340, 178))?;
            let dock = ws.create(Layout::Dock, "常用", placement(&ms[0], 30, 0, 420, 80))?;
            for (id, panel) in [grid, dock].into_iter().enumerate() {
                let tab = ws.panel(panel).unwrap().active;
                ws.move_items(d.layout_items(), &[id], Some(tab), 0)?;
            }
            d.board = Board::new(ws, d.layout_items(), &ms, true);
            d.board.set_design(Design::Night);
            d.sync_board();
            let label = d.board.slot(0).unwrap().label.unwrap();
            let rest = *d.board.slot(1).unwrap();
            let color = 0xffbd1754;
            let solid = Image {
                w: 1,
                h: 1,
                data: vec![color],
            };
            let mut images = Images::stock()?;
            images.cache_sample(1, rest.image_size, &solid);
            let mut canvas = Canvas::new(area, Background::Transparent)?;
            // Compare to the edit state to locate the actual rasterized glyphs
            // without relying on the installed font's baseline or ink colour.
            canvas.editing = Some(crate::render::Editing::Desktop(0));
            canvas.draw(&d, &mut images, true)?;
            let bare = canvas.dib.image();
            canvas.editing = None;
            canvas.draw(&d, &mut images, true)?;
            let last = canvas
                .dib
                .pixels()
                .iter()
                .zip(&bare.data)
                .rposition(|(a, b)| a != b)
                .unwrap();
            assert!((label.top..label.bottom).contains(&(last as i32 / w(area))));

            let mut peak = 0;
            for (hover, ms) in [(false, 0), (true, 24), (true, 200), (false, 28), (true, 24)] {
                if hover {
                    d.move_to(center(rest.icon));
                } else {
                    d.leave();
                }
                d.board.tick(Duration::from_millis(ms));
                d.sync_board();
                canvas.draw(&d, &mut images, true)?;
                let slot = d.board.slot(1).unwrap();
                // Magnification changes the art, not the resting cell.
                let r = slot.icon;
                let strip = rect(r.left, center(r).y, w(r), 1);
                canvas.check_patches(&d, &images, true, &[area, strip])?;
                let start = (strip.top * w(area) + r.left) as usize;
                let scanline = &canvas.dib.pixels()[start..start + w(r) as usize];
                assert_eq!(
                    scanline.iter().filter(|&&p| p == color).count(),
                    w(slot.icon) as usize
                );
                peak = peak.max(w(slot.icon));
            }
            assert!(peak > w(rest.icon));
            assert_eq!(w(rest.icon), dp(dpi, 48));
            let zoom = d.board.workspace().panel(dock).unwrap().style.zoom;
            assert_eq!(peak, w(rest.icon) + (w(rest.icon) * zoom + 50) / 100);

            // High contrast and transparent panels also keep full artwork.
            let mut ws = d.board.workspace().clone();
            ws.panel_mut(dock).unwrap().style.transparency = 100;
            for high in [true, false] {
                canvas.contrast = high.then_some(Contrast {
                    window: 0xff000000,
                    text: 0xffffffff,
                    highlight: 0xffffff00,
                    active_text: 0xff000000,
                });
                if !high {
                    d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
                    d.board.set_design(Design::Night);
                }
                d.leave();
                canvas.draw(&d, &mut images, true)?;
                let r = d.board.slot(1).unwrap().icon;
                let start = (center(r).y * w(area) + r.left) as usize;
                assert!(
                    canvas.dib.pixels()[start..start + w(r) as usize]
                        .iter()
                        .all(|&p| p == color)
                );
            }
        }
        Ok(())
    })
}

#[test]
fn night_full_bleed_art_never_shrinks_as_the_dock_size_increases() -> AppResult<()> {
    crate::check::menus::private(|| {
        let color = 0xffbd1754;
        let solid = Image {
            w: 1,
            h: 1,
            data: vec![color],
        };
        let mut images = Images::stock()?;
        for dpi in [96, 120, 144, 168, 192] {
            let area = rect(0, 0, dp(dpi, 340), dp(dpi, 240));
            let ms = [monitor(area, dpi)];
            let mut d = sample(&ms, &["海岸"])?;
            let mut ws = Workspace::default();
            let dock = ws.create(Layout::Dock, "常用", placement(&ms[0], 10, 0, 320, 132))?;
            let tab = ws.panel(dock).unwrap().active;
            ws.move_items(d.layout_items(), &[0], Some(tab), 0)?;
            let mut canvas = Canvas::new(area, Background::Transparent)?;
            // At 96 DPI, 6% crosses from zero to a single pixel at size 17.
            for zoom in [6, 80] {
                let mut previous = [0; 2];
                for size in 16..=96 {
                    let style = &mut ws.panel_mut(dock).unwrap().style;
                    style.icon_size = size;
                    style.zoom = zoom;
                    d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
                    d.board.set_design(Design::Night);
                    d.leave();
                    let rest = *d.board.slot(0).unwrap();
                    assert_eq!(w(rest.icon), dp(dpi, size));
                    images.cache_sample(0, rest.image_size, &solid);
                    for (hover, last) in [false, true].into_iter().zip(&mut previous) {
                        if hover {
                            d.move_to(center(rest.icon));
                        }
                        canvas.draw(&d, &mut images, true)?;
                        let slot = d.board.slot(0).unwrap();
                        assert_eq!(slot.image_size, rest.image_size);
                        let r = slot.icon;
                        let at = (center(r).y * w(area) + r.left) as usize;
                        let row = &canvas.dib.pixels()[at..at + w(r) as usize];
                        let width = row.iter().filter(|&&p| p == color).count() as i32;
                        assert!(
                            width >= *last,
                            "{dpi}dpi, size={size}, zoom={zoom}, hover={hover}: {last} -> {width}"
                        );
                        *last = width;
                        assert_eq!(width, w(r));
                        if size == 35 {
                            let strip = rect(r.left, center(r).y, w(r), 1);
                            canvas.check_patches(&d, &images, true, &[area, strip])?;
                        }
                    }
                    assert_eq!(previous[1] - previous[0], (w(rest.icon) * zoom + 50) / 100);
                }
            }
        }
        Ok(())
    })
}

#[test]
fn opacity_and_contour_have_no_residual_tint() -> AppResult<()> {
    crate::check::menus::private(|| {
        let bounds = rect(-130, 0, 540, 380);
        let m = monitor(bounds, 96);
        let mut desktop = sample(std::slice::from_ref(&m), &[])?;
        let mut ws = Workspace::default();
        let id = ws.create(Layout::Grid, "收纳盒", placement(&m, 50, 40, 356, 236))?;
        let mut canvas = Canvas::new(bounds, Background::Transparent)?;
        let mut images = Images::stock()?;
        for design in Design::ALL {
            for material in [Material::Glass, Material::Mist, Material::Solid] {
                for (percent, alpha) in [(0, 255), (50, 128), (51, 126), (100, 1)] {
                    let style = &mut ws.panel_mut(id).unwrap().style;
                    style.transparency = percent;
                    style.material = material;
                    desktop.board = Board::new(ws.clone(), &[], std::slice::from_ref(&m), false);
                    desktop.board.set_design(design);
                    canvas.draw(&desktop, &mut images, true)?;
                    let pixels = canvas.dib.pixels();
                    let at = |x, y| pixels[(y * w(bounds) + x) as usize];
                    assert_eq!(at(125, 108) >> 24, alpha);
                    if percent == 100 {
                        // Header and actionable title remain visible; the entire
                        // shape, including the shadow beyond its bounds, is gone.
                        assert!(pixels[..80 * 540].iter().any(|&p| p != 0x01000000));
                        assert!(pixels[222 * 540..].iter().all(|&p| p == 0x01000000));
                        assert_eq!(at(50, 40), 0x01000000);
                    }
                    assert!(pixels.iter().all(|p| {
                        p.to_be_bytes()[1..]
                            .iter()
                            .all(|&v| u32::from(v) <= p >> 24)
                    }));
                }
            }
        }
        Ok(())
    })
}

#[test]
fn icon_style_damage_and_inheritance() -> AppResult<()> {
    use desktop_settings::icons::{Plate, Scope, Selected, Style as Icons};
    crate::check::menus::private(|| {
        let area = rect(-32, -20, 660, 460);
        let ms = [monitor(area, 120)];
        let mut d = sample(&ms, &["Alpha", "Beta"])?;
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let mut ws = Workspace::default();
        let panel = ws.create(Layout::Grid, "工作", placement(&ms[0], 150, 56, 328, 200))?;
        let tab = ws.panel(panel).unwrap().active;
        ws.move_items(d.layout_items(), &[1], Some(tab), 0)?;
        d.install_board(ws, &ms, false);
        d.select_item(0);
        let before = d.icon_frame(0).bounds;
        let slot = d.board.slot(1).unwrap().bounds;
        let item = crate::render::icon_style::item_scope(&d, 1).unwrap();
        let custom = Icons {
            plate: Plate::Circle,
            selected: Selected::Both,
            color: Some(0xff0000),
            ..Default::default()
        };
        let mut draw = |c: &mut Canvas| -> AppResult<Vec<u32>> {
            c.draw(&d, &mut images, true)?;
            c.check_patches(&d, &images, true, &[before, slot])?;
            Ok(c.dib.pixels().to_vec())
        };
        let base = draw(&mut canvas)?;
        std::sync::Arc::make_mut(&mut canvas.icons).set(Scope::Panel(panel), custom);
        let changed = draw(&mut canvas)?;
        assert!(changed != base);
        std::sync::Arc::make_mut(&mut canvas.icons).set(item, Icons::default());
        assert!(draw(&mut canvas)? == base);
        std::sync::Arc::make_mut(&mut canvas.icons).global = custom;
        assert!(draw(&mut canvas)? != base);
        assert_eq!(before, d.icon_frame(0).bounds);
        assert_eq!(slot, d.board.slot(1).unwrap().bounds);
        Ok(())
    })
}

#[test]
fn empty_board_preserves_desktop_and_partial_patches_clip_the_foreground() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-32, -20, 660, 460);
        let ms = [monitor(area, 120)];
        let mut d = sample(&ms, &["Alpha", "New 设计.key"])?;
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        d.select_item(1);
        canvas.draw(&d, &mut images, true)?;
        let baseline = canvas.dib.image();
        d.board = Board::new(Workspace::default(), d.layout_items(), &ms, false);
        canvas.previous = None;
        canvas.draw(&d, &mut images, true)?;
        assert_eq!(canvas.dib.pixels(), baseline.data);
        let mut ws = Workspace::default();
        let panel = ws.create(Layout::List, "设计", placement(&ms[0], 50, 56, 328, 178))?;
        let p = ws.panel_mut(panel).unwrap();
        p.style.radius = 48;
        p.style.header = Header::Classic;
        let active = p.active;
        ws.move_items(d.layout_items(), &[1], Some(active), 0)?;
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        let slot = *d.board.slot(1).unwrap();
        d.board.drop_feedback(Some(center(slot.icon)));
        canvas.draw(&d, &mut images, true)?;
        let r = d.board.frames()[0].bounds;
        let patches = [
            rect(r.left - 5, r.top, 2, 30),
            rect(r.left + 1, r.top, 3, h(r)),
            rect(slot.icon.left + 4, r.top - 5, 1, h(r) + 14),
            rect(slot.icon.right - 14, slot.icon.top, 80, 11),
            rect(r.right - 56, r.top + 8, 54, 26),
            rect(r.left, r.bottom - 4, w(r), 10),
        ];
        canvas.check_patches(&d, &images, true, &patches)?;
        let scene = canvas.previous.as_ref().unwrap();
        assert_eq!(scene.frames.iter().filter(|f| f.id == 1).count(), 1);
        assert!(scene.damage(scene, area).is_empty());
        Ok(())
    })
}

#[test]
fn restacking_skips_bystanders_and_preserves_overlaps() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(0, 0, 1130, 670);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["灵感", "工作", "常用"])?;
        let mut ws = Workspace::default();
        let a = ws.create(Layout::Grid, "灵感", placement(&ms[0], 44, 70, 290, 226))?;
        let b = ws.create(Layout::Grid, "工作", placement(&ms[0], 520, 70, 290, 226))?;
        let dock = ws.create(Layout::Dock, "常用", placement(&ms[0], 440, 500, 450, 96))?;
        for (i, id) in [a, b, dock].into_iter().enumerate() {
            let tab = ws.panel(id).unwrap().active;
            ws.move_items(d.layout_items(), &[i], Some(tab), 0)?;
        }
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let mut full = Canvas::new(area, Background::Transparent)?;
        let mut draw = |d: &Desktop, images: &mut Images| -> AppResult<Vec<Rect>> {
            canvas.draw(d, images, true)?;
            let before = full.previous.take();
            full.draw(d, images, true)?;
            assert!(canvas.dib.pixels() == full.dib.pixels());
            let current = canvas.previous.as_ref().unwrap();
            Ok(before.map_or_else(Vec::new, |old| current.damage(&old, area)))
        };

        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        draw(&d, &mut images)?;
        let first = &d.board.frames()[0];
        let from = center(first.grip);
        let to = center(d.board.frames()[1].grip);
        // Expected physical shadow, independent of the draw command.
        let extent = |f: &PanelFrame| {
            if f.style.transparency == 100 {
                f.bounds
            } else {
                inset(f.bounds, -15)
            }
        };
        let source = extent(first);
        let target = extent(&d.board.frames()[1]);
        assert!(d.board.down(from));
        d.board.move_to(Point {
            x: from.x + 18,
            ..from
        });
        let moved = extent(d.board.frames().last().unwrap());
        let swept = crate::render::enclosing(source, moved);
        assert_eq!(draw(&d, &mut images)?, [swept]);
        d.board.cancel();
        assert_eq!(draw(&d, &mut images)?, [swept]);

        assert!(d.board.down(from));
        d.board.move_to(to);
        assert_eq!(d.board.hint().unwrap().kind, HintKind::Merge);
        draw(&d, &mut images)?;
        d.board.up(to)?;
        assert_eq!(d.board.frames().len(), 2);
        assert_eq!(draw(&d, &mut images)?, [target]);

        // Restore the third panel, then move only disjoint layers in Z.
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        draw(&d, &mut images)?;
        ws.raise(a)?;
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        assert!(draw(&d, &mut images)?.is_empty());
        // A thumbnail can arrive in the same frame as a raise.
        ws.raise(b)?;
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
        images = Images::copy_sample_folder(1, d.board.slot(1).unwrap().image_size)?;
        assert_eq!(draw(&d, &mut images)?, [target]);

        // First only shadows reach the neighbouring panel; then a transparent
        // panel's labels and icons cross the other panel's body.
        for (x, transparency) in [(340, 16), (100, 100)] {
            ws.panel_mut(b).unwrap().placement.x = x;
            ws.panel_mut(a).unwrap().style.transparency = transparency;
            ws.raise(b)?;
            d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
            draw(&d, &mut images)?;
            let f = d.board.frames();
            let overlap = intersection(extent(&f[1]), extent(&f[2])).unwrap();
            ws.raise(a)?;
            d.board = Board::new(ws.clone(), d.layout_items(), &ms, false);
            assert_eq!(draw(&d, &mut images)?, [overlap]);
        }
        Ok(())
    })
}

#[test]
fn animation_reorder_drop_and_reload_match_full_redraw() -> AppResult<()> {
    crate::check::menus::private(|| {
        let ms = [
            monitor(rect(0, 0, 780, 610), 144),
            monitor(rect(-650, 0, 650, 610), 96),
        ];
        let area = rect(-650, 0, 1430, 610);
        let mut d = sample(
            &ms,
            &[
                "旅行",
                "Studio",
                "后期方案-第三稿.txt",
                "Sketch",
                "Á-1",
                "Samples",
            ],
        )?;
        let mut ws = Workspace::default();
        let a = ws.create(Layout::Grid, "项目", placement(&ms[0], 45, 38, 330, 205))?;
        let b = ws.create(Layout::Dock, "Dock", placement(&ms[1], 68, 380, 455, 84))?;
        let active = ws.panel(a).unwrap().active;
        let dock = ws.panel(b).unwrap().active;
        let tab = ws.add_tab(a, "下载")?;
        ws.move_items(d.layout_items(), &[0, 1, 2], Some(active), 0)?;
        ws.move_items(d.layout_items(), &[3, 4], Some(dock), 0)?;
        ws.move_items(d.layout_items(), &[5], Some(tab), 0)?;
        ws.activate(active)?;
        d.board = Board::new(ws.clone(), d.layout_items(), &ms, true);
        let mut canvas = Canvas::new(area, Background::Transparent)?;
        let mut images = Images::stock()?;
        let compare =
            |d: &Desktop, canvas: &mut Canvas, images: &mut Images, focused| -> AppResult<()> {
                canvas.draw(d, images, focused)?;
                canvas.check_patches(d, images, focused, &[area])?;
                Ok(())
            };
        compare(&d, &mut canvas, &mut images, true)?;
        let old = canvas.dib.image();
        let slot = *d.board.slot(0).unwrap();
        images = Images::copy_sample_folder(0, slot.image_size)?;
        compare(&d, &mut canvas, &mut images, true)?;
        assert_ne!(
            old.data,
            canvas.dib.pixels(),
            "changed serial must redraw the loaded icon"
        );
        d.select_item(0);
        compare(&d, &mut canvas, &mut images, true)?;
        compare(&d, &mut canvas, &mut images, false)?;
        canvas.editing = Some(crate::render::Editing::Desktop(0));
        compare(&d, &mut canvas, &mut images, true)?;
        let edited = canvas.dib.image();
        canvas.editing = None;
        compare(&d, &mut canvas, &mut images, true)?;
        assert_ne!(edited.data, canvas.dib.pixels());
        let p = center(d.board.slot(4).unwrap().icon);
        d.board.move_to(p);
        for dt in [8, 14, 21, 60] {
            d.board.tick(Duration::from_millis(dt));
            assert_eq!(slot.image_size, d.board.slot(0).unwrap().image_size);
            compare(&d, &mut canvas, &mut images, true)?;
        }
        d.board.drop_feedback(Some(center(slot.bounds)));
        compare(&d, &mut canvas, &mut images, true)?;
        d.board.drop_feedback(None);
        let f = &d.board.frames()[0];
        let (start, to) = (center(f.tabs[0].bounds), center(f.tabs[1].bounds));
        assert!(d.board.down(start));
        for p in [to, Point { x: -240, y: 110 }, Point { x: -350, y: 535 }] {
            d.board.move_to(p);
            compare(&d, &mut canvas, &mut images, true)?;
        }
        d.board.cancel();
        let f = &d.board.frames()[0];
        let origin = Point {
            x: f.bounds.left + dp(f.dpi, 12),
            y: center(f.grip).y,
        };
        assert!(d.board.down(origin));
        let landing = Point { x: -485, y: 172 };
        for p in [Point { x: 20, y: 119 }, Point { x: -123, y: 120 }, landing] {
            d.board.move_to(p);
            compare(&d, &mut canvas, &mut images, true)?;
        }
        d.board.up(landing)?;
        for dt in [10, 16, 250] {
            d.board.tick(Duration::from_millis(dt));
            compare(&d, &mut canvas, &mut images, true)?;
        }
        ws.panel_mut(a).unwrap().style.header = Header::Minimal;
        ws.panel_mut(a).unwrap().style.radius = 48;
        ws.panel_mut(a).unwrap().placement = placement(&ms[1], 40, 390, 330, 190);
        ws.raise(a)?;
        let rows = d.layout_items().to_vec();
        d.board.replace(ws.clone(), &rows);
        for dt in [6, 24, 75, 200] {
            d.board.tick(Duration::from_millis(dt));
            compare(&d, &mut canvas, &mut images, true)?;
        }
        ws.raise(b)?;
        d.board.replace(ws.clone(), &rows);
        compare(&d, &mut canvas, &mut images, true)?;
        canvas.contrast = Some(Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xffffff00,
            active_text: 0xff000000,
        });
        ws.panel_mut(a).unwrap().collapsed = true;
        d.board.replace(ws, &rows);
        for dt in [10, 50, 200] {
            d.board.tick(Duration::from_millis(dt));
            compare(&d, &mut canvas, &mut images, true)?;
        }
        d.apply(LayoutAction::Visible)?;
        compare(&d, &mut canvas, &mut images, true)?;
        assert!(canvas.dib.pixels().iter().all(|&p| p == 0x01000000));
        Ok(())
    })
}

#[test]
fn frost_filters_only_owned_light_and_rebuilds_clipped_pixels_exactly() -> AppResult<()> {
    crate::check::menus::private(|| {
        let area = rect(-290, -84, 537, 389);
        let ms = [monitor(area, 96)];
        let mut d = sample(&ms, &["项目"])?;
        let mut ws = Workspace::default();
        let grid = ws.create(Layout::Grid, "工作", placement(&ms[0], 30, 24, 440, 306))?;
        let tab = ws.panel(grid).unwrap().active;
        ws.move_items(d.layout_items(), &[0], Some(tab), 0)?;
        d.board = Board::new(ws, d.layout_items(), &ms, false);
        d.board.set_design(Design::Day);
        let mut images = Images::stock()?;
        let slot = *d.board.slot(0).unwrap();
        let art = Image {
            w: 1,
            h: 1,
            data: vec![0xffb31243],
        };
        images.cache_sample(slot.id, slot.image_size, &art);
        let mut canvas = Canvas::new(area, Background::Preview)?;
        // Fine stripes above the half-tone break, broad light/dark fields below.
        for (i, p) in canvas.backdrop.preview_pixels().iter_mut().enumerate() {
            let (x, y) = (i % 537, i / 537);
            let light = if y < 188 { x % 4 < 2 } else { x < 258 };
            *p = if light { 0xfffafafa } else { 0xff020202 };
        }
        let at = |x: usize, y: usize| y * 537 + x;
        let icon = center(slot.icon);
        let center = at((icon.x - area.left) as usize, (icon.y - area.top) as usize);
        let mut samples = Vec::new();
        for light in [0, 255, 81, 0] {
            canvas.set_preview_light(light);
            canvas.draw(&d, &mut images, true)?;
            let expected = canvas.dib.image();
            assert_eq!(expected.data[center], art.data[0]);
            if light == 0 {
                let blue = |x| expected.data[at(x, 132)] & 255;
                let backdrop = canvas.backdrop.preview_pixels();
                let clear = |x| backdrop[at(x, 132)] & 255;
                let delta = blue(300).abs_diff(blue(302));
                let raw = clear(300).abs_diff(clear(302));
                println!("blue stripe difference: source={raw}, frosted={delta}");
                assert_eq!(raw, 248);
                assert!(delta <= 1);
            }
            samples.push(expected.data[at(310, 258)]);
            let scene = canvas.previous.take().unwrap();
            for clip in [
                rect(-268, -60, 3, 328),
                rect(icon.x, -80, 1, 346),
                rect(5, 35, 101, 9),
                rect(-290, -59, 500, 1),
            ] {
                for y in clip.top..clip.bottom {
                    for x in clip.left..clip.right {
                        canvas.dib.pixels()
                            [at((x - area.left) as usize, (y - area.top) as usize)] = 0;
                    }
                }
                canvas.paint(&scene, &images, clip)?;
                assert!(canvas.dib.pixels() == expected.data);
            }
            canvas.previous = Some(scene);
        }
        println!("backdrop reversal, same pane position: {samples:x?}");
        assert_ne!(samples[0], samples[1]);
        assert_eq!(samples[0], samples[3]);
        let mut fallback = Canvas::new(area, Background::Transparent)?;
        fallback.set_preview_light(255);
        fallback.draw(&d, &mut images, true)?;
        assert_eq!(fallback.dib.pixels()[at(220, 224)] >> 24, 214);
        fallback.check_patches(&d, &images, true, &[area])?;
        let high = Contrast {
            window: 0xff000000,
            text: 0xffffffff,
            highlight: 0xff2211cc,
            active_text: 0xffffff00,
        };
        canvas.contrast = Some(high);
        canvas.draw(&d, &mut images, true)?;
        assert_eq!(canvas.dib.pixels()[at(220, 224)], high.window);
        Ok(())
    })
}

#[test]
fn sorted_columns_raster_and_hit_testing_share_slot_ids() -> AppResult<()> {
    crate::check::menus::private(|| {
        let ms = [monitor(rect(0, 0, 820, 480), 144)];
        let names = [
            "项目10",
            "项目2",
            "项目1",
            "笔记",
            "海岸",
            "文档",
            "快捷方式",
            "开发工具",
            "资料",
            "工作",
            "桌面",
        ];
        let mut d = sample(&ms, &names)?;
        let mut ws = Workspace::default();
        let p = ws.create(Layout::Columns, "常用", placement(&ms[0], 10, 10, 520, 285))?;
        let tab = ws.panel(p).unwrap().active;
        ws.move_items(
            d.layout_items(),
            &(0..names.len()).collect::<Vec<_>>(),
            Some(tab),
            0,
        )?;
        ws.panels[0].tabs[0].sort = Some(icon_kernel::command::Sort::Name);
        d.install_board(ws, &ms, false);
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(ms[0].work, Background::Transparent)?;
        canvas.draw(&d, &mut images, true)?;
        for slot in &d.board.frames()[0].slots {
            let pos = center(slot.label.unwrap());
            assert_eq!(
                d.board.hit(pos).unwrap().part,
                crate::model::board::Part::Item(slot.id)
            );
            assert_eq!(d.display_name(slot.id), names[slot.id]);
        }
        let path = crate::fixture::fresh_dir("shelf-columns")?.join("columns.png");
        canvas.dib.image().save(&path)?;
        Ok(())
    })
}

#[test]
fn details_raster_freezes_names_and_scrolls_visible_facts() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("shelf-details")?;
        let names = [
            "开发资料",
            "构建.cmd",
            "设计稿 02.png",
            "项目说明.txt",
            "工作记录.xlsx",
            "调试输出.log",
            "版本归档.zip",
            "本周会议纪要.docx",
            "文件夹",
        ];
        for (width, hidden, file) in [
            (760, false, "wide.png"),
            (320, false, "narrow.png"),
            (320, true, "hidden.png"),
            (420, false, "selected.png"),
            (400, false, "no-name.png"),
        ] {
            let ms = [monitor(rect(0, 0, (width + 24) * 3 / 2, 474), 144)];
            let mut items = sample_items(&names);
            for (i, item) in items.iter_mut().enumerate() {
                item.kind = names[i]
                    .split_once('.')
                    .map_or("1".into(), |(_, e)| format!("2{e}"));
                item.size = (item.kind != "1")
                    .then_some([0, 333, 6_501_950, 0, 35_842, 1551, 7_100_200_334, 100, 0][i]);
                item.modified = Some(134_425_815_000_000_000 - i as u64 * 606_000_000_000);
            }
            let mut d = Desktop::listed(items, View::default());
            d.reflow(vec![sample_screen(&ms[0], &names)])?;
            let mut ws = Workspace::default();
            let p = ws.create(
                Layout::Details,
                "项目文件",
                placement(&ms[0], 12, 12, width, 292),
            )?;
            let tab = ws.panel(p).unwrap().active;
            ws.move_items(
                d.layout_items(),
                &(0..names.len()).collect::<Vec<_>>(),
                Some(tab),
                0,
            )?;
            ws.panels[0].style.hide_heading = hidden;
            if width == 420 || width == 400 {
                use crate::model::Sort;
                let style = &mut ws.panels[0].style;
                for col in [Sort::Type, Sort::Extension] {
                    style.columns = style.columns.toggled(col).unwrap();
                }
                if width == 400 {
                    style.columns = style.columns.toggled(Sort::Name).unwrap();
                }
            }
            ws.panels[0].tabs[0].sort = Some(crate::model::Sort::Modified);
            d.install_board(ws, &ms, false);
            d.select_item(2);
            let mut images = Images::stock()?;
            let mut canvas = Canvas::new(ms[0].work, Background::Transparent)?;
            canvas.draw(&d, &mut images, true)?;
            d.update_folder_sizes(&[(0, Some(14_002_130))]);
            canvas.draw(&d, &mut images, true)?;
            if width == 320 {
                let slot = d.board.frames()[0].slots[1];
                assert!(d.board.pan_details(slot.icon.middle(), -2400));
                d.sync_board();
                assert_eq!(slot.label, d.board.frames()[0].slots[1].label);
                canvas.draw(&d, &mut images, true)?;
            }
            let f = &d.board.frames()[0];
            let table = f.details().unwrap();
            assert_eq!(table.columns[4].1.right, f.content.right);
            assert_eq!(f.content.top == f.grip.bottom, hidden);
            for slot in &f.slots {
                let at = Point {
                    x: f.content.right - 5,
                    y: center(slot.bounds).y,
                };
                if f.content.contains(at) {
                    assert_eq!(d.board.hit(at).unwrap().part, Part::Item(slot.id));
                }
            }
            canvas.dib.image().save(&dir.join(file))?;
        }
        Ok(())
    })
}

#[test]
fn view_cycle_keeps_the_pointed_item_visible_across_layouts() -> AppResult<()> {
    crate::check::menus::private(|| {
        let dir = crate::fixture::fresh_dir("shelf-cycle")?;
        let ms = [monitor(rect(0, 0, 816, 540), 144)];
        let names = [
            "项目文件",
            "构建.cmd",
            "设计稿.png",
            "项目说明.txt",
            "工作记录.xlsx",
            "报告",
            "桌面",
            "下载",
            "笔记",
            "快捷方式",
            "开发工具",
            "资料",
            "归档",
        ];
        let mut d = sample(&ms, &names)?;
        let mut ws = Workspace::default();
        let p = ws.create(Layout::Details, "工作", placement(&ms[0], 12, 12, 520, 336))?;
        let tab = ws.panel(p).unwrap().active;
        ws.move_items(
            d.layout_items(),
            &(0..names.len()).collect::<Vec<_>>(),
            Some(tab),
            0,
        )?;
        d.install_board(ws, &ms, false);
        d.select_item(3);
        let mut images = Images::stock()?;
        let mut canvas = Canvas::new(ms[0].work, Background::Transparent)?;
        for (steps, file) in [
            (-1, "large.png"),
            (1, "details.png"),
            (1, "list.png"),
            (1, "columns.png"),
            (1, "small.png"),
            (5, "grid.png"),
        ] {
            let at = center(d.board.slot(3).unwrap().icon);
            assert!(d.board.step_view(at, steps));
            d.sync_board();
            let icon = d.board.slot(3).unwrap().icon;
            assert_eq!(d.board.hit(center(icon)).unwrap().part, Part::Item(3));
            canvas.draw(&d, &mut images, true)?;
            canvas.dib.image().save(&dir.join(file))?;
        }
        Ok(())
    })
}

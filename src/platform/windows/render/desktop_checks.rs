use super::*;
use crate::domain::{
    catalog::{Availability, Item, ItemKind, ItemTarget},
    desktop_surface::{DesktopPosition, DesktopSurface},
};

#[test]
fn titleless_desktop_uses_grid_without_box_background_or_preview_chrome() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut app = BoxSession::preview("Desktop".into());
        app.desktop_surface = true;
        app.layout.opacity = 100;
        app.layout.pass_blank = false;
        app.layout.rect.width = (640. * scale) as i32;
        app.layout.rect.height = (480. * scale) as i32;
        app.items = (0..2)
            .map(|i| Item {
                target: ItemTarget::Shell(format!("test-{i}")),
                name: format!("中文图标 {i}"),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            })
            .collect();
        app.presentation.desktop = Some(DesktopSurface {
            positions: app
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| DesktopPosition {
                    target: item.target.clone(),
                    x: 96 + 96 * i as i32,
                    y: 100,
                })
                .collect(),
        });
        let view = BoxView { scale };
        assert!(!view.has_title(&app));
        assert!(!view.has_status(&app));
        assert_eq!(
            view.viewport(&app),
            Rect {
                x: 0,
                y: 0,
                width: app.layout.rect.width,
                height: app.layout.rect.height
            }
        );
        assert_eq!(view.hit(&app, 1, 1), crate::ui::box_view::Hit::Blank);
        assert!(view.interactive(&app, 1, 1));
        let bounds = view.item_bounds(&app, 0);
        assert_eq!((bounds.x, bounds.y), (view.px(96), view.px(100)));
        assert_eq!(
            view.hit(&app, bounds.x + 2, bounds.y + 2),
            crate::ui::box_view::Hit::Item(0)
        );
        app.focused = Some(app.items[0].target.clone());
        assert_eq!(
            view.navigate(&app, crate::ui::navigation::Direction::Right),
            Some(1)
        );
        for region_input in [false, true] {
            let (mut back, mut front) = compose(&app, &view, region_input).unwrap();
            assert_eq!(back.pixels()[0], 0);
            assert_eq!(front.pixels()[0], if region_input { 0 } else { 0x01000000 });
        }
        app.layout.pass_blank = true;
        assert!(!view.interactive(&app, 1, 1));
        let (mut back, mut front) = compose(&app, &view, false).unwrap();
        assert_eq!(back.pixels()[0], 0);
        assert_eq!(front.pixels()[0], 0);
        assert!(view.interactive(&app, bounds.x + 2, bounds.y + 2));
    }
}

#[test]
#[ignore = "manual release timing; full offscreen desktop frames, no desktop takeover"]
fn measure_full_desktop_frames() {
    use crate::application::ports::IconImage;
    use std::time::Instant;
    let mut results = Vec::new();
    for (count, scale) in [(54, 1.0), (120, 1.0), (54, 2.0), (120, 2.0)] {
        let mut app = BoxSession::preview(String::new());
        app.desktop_surface = true;
        app.layout.pass_blank = false;
        app.layout.rect.width = (1920. * scale) as i32;
        app.layout.rect.height = (1080. * scale) as i32;
        app.items = (0..count)
            .map(|i| Item {
                target: ItemTarget::Shell(format!("benchmark-{i}")),
                name: format!("中文桌面项目 {i}.txt"),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            })
            .collect();
        app.presentation.desktop = Some(DesktopSurface {
            positions: app
                .items
                .iter()
                .enumerate()
                .map(|(i, item)| DesktopPosition {
                    target: item.target.clone(),
                    x: 8 + i as i32 % 16 * 110,
                    y: 8 + i as i32 / 16 * 115,
                })
                .collect(),
        });
        let size = (48. * scale) as u32;
        for item in &app.items {
            let mut pixels = vec![0; (size * size) as usize];
            for y in 2..size - 2 {
                for x in 2..size - 2 {
                    pixels[(y * size + x) as usize] = 0xc0306090;
                }
            }
            assert!(
                app.icons
                    .insert(item.target.clone(), IconImage { size, pixels })
            );
        }
        let view = BoxView { scale };
        let mut cache = CanvasCache::default();
        let mut surfaces = None;
        let mut samples = Vec::new();
        let mut cold_ms = 0.;
        for frame in 0..25 {
            app.selected = (0..count).filter(|i| i % 3 == frame as usize % 3).collect();
            app.selection_box = if frame % 2 == 0 {
                Some(Rect {
                    x: 20,
                    y: 30,
                    width: view.px(300 + frame),
                    height: view.px(200),
                })
            } else {
                None
            };
            let start = Instant::now();
            let mut pair =
                compose_reusing(&app, &view, false, &mut cache, surfaces.take()).unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            if frame == 0 {
                cold_ms = elapsed;
            }
            if frame >= 5 {
                samples.push(elapsed);
            }
            assert_eq!(pair.0.pixels()[0], 0);
            assert_eq!(pair.1.pixels()[0], 0x01000000);
            surfaces = Some(pair);
        }
        samples.sort_by(f64::total_cmp);
        results.push(serde_json::json!({"items":count,"scale":scale,"width":app.layout.rect.width,"height":app.layout.rect.height,"cold_ms":cold_ms,"p50_ms":samples[10],"p95_ms":samples[18],"max_ms":samples[19],"warm_frames":20,"surface_bytes":app.layout.rect.width as usize*app.layout.rect.height as usize*8}));
    }
    let output = serde_json::json!({"scope":"full offscreen D2D/DWrite composition with cached synthetic premultiplied icons; excludes Shell extraction, HWND uploads, input-region native calls, DWM and mouse latency", "debug_assertions":cfg!(debug_assertions),"results":results});
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test/output/desktop-full-frame");
    std::fs::create_dir_all(&directory).unwrap();
    let json = serde_json::to_string_pretty(&output).unwrap();
    std::fs::write(directory.join("timing.json"), &json).unwrap();
    println!("{json}");
}

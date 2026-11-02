use super::*;

#[test]
fn reused_surfaces_match_fresh_frames_after_selection_clear_and_resize() {
    for scale in [1., 1.25, 1.5, 2.] {
        for region_input in [false, true] {
            let mut app = BoxSession::default();
            app.layout.rect.width = (400. * scale) as i32;
            app.layout.rect.height = (300. * scale) as i32;
            let view = BoxView { scale };
            let mut cache = CanvasCache::default();
            let mut surfaces = None;
            for stage in 0..4 {
                match stage {
                    0 => {
                        app.select(0, false);
                        app.selection_box = Some(Rect {
                            x: 30,
                            y: 60,
                            width: 150,
                            height: 120,
                        });
                    }
                    1 => {
                        app.selected.clear();
                        app.selection_box = None;
                    }
                    2 => {
                        app.items.clear();
                        app.layout.opacity = 0;
                        app.appearance.title_visible = false;
                    }
                    _ => {
                        app.layout.rect.width += 17;
                        app.layout.rect.height += 13;
                    }
                }
                let old_dc = surfaces
                    .as_ref()
                    .map(|pair: &(Surface, Surface)| (pair.0.dc, pair.1.dc));
                let (mut back, mut front) =
                    compose_reusing(&app, &view, region_input, &mut cache, surfaces.take())
                        .unwrap();
                if stage == 1 || stage == 2 {
                    assert_eq!(old_dc, Some((back.dc, front.dc)));
                }
                let (mut expected_back, mut expected_front) =
                    compose(&app, &view, region_input).unwrap();
                assert_eq!(
                    back.pixels(),
                    expected_back.pixels(),
                    "back stage {stage} scale {scale}"
                );
                assert_eq!(
                    front.pixels(),
                    expected_front.pixels(),
                    "front stage {stage} scale {scale}"
                );
                assert_eq!(back.width, app.layout.rect.width);
                assert_eq!(back.height, view.height(&app));
                surfaces = Some((back, front));
            }
        }
    }
}

#[test]
#[ignore = "manual release timing; offscreen D2D composition, not desktop presentation"]
fn measure_reused_frame_composition() {
    use std::time::Instant;
    let mut rows = Vec::new();
    for scale in [1., 1.5, 2.] {
        for reuse in [false, true] {
            let mut app = BoxSession::default();
            app.layout.rect.width = (640. * scale) as i32;
            app.layout.rect.height = (480. * scale) as i32;
            let view = BoxView { scale };
            let mut cache = CanvasCache::default();
            let mut surfaces = None;
            let mut samples = Vec::new();
            for frame in 0..65 {
                app.selection_box = Some(Rect {
                    x: 30,
                    y: 60,
                    width: 40 + frame * 2,
                    height: 100,
                });
                let start = Instant::now();
                let pair = compose_reusing(&app, &view, true, &mut cache, surfaces.take()).unwrap();
                std::hint::black_box(&pair);
                if reuse {
                    surfaces = Some(pair);
                } else {
                    drop(pair);
                }
                if frame >= 5 {
                    samples.push(start.elapsed().as_secs_f64() * 1000.);
                }
            }
            samples.sort_by(f64::total_cmp);
            rows.push(serde_json::json!({
                "scale": scale, "reuse": reuse, "physical_width": app.layout.rect.width,
                "physical_height": view.height(&app), "items": app.items.len(), "samples": samples.len(),
                "p50_ms": samples[samples.len()/2], "p95_ms": samples[(samples.len()*95).div_ceil(100)-1],
                "max_ms": samples.last(), "retained_surface_bytes": if reuse { app.layout.rect.width as usize * view.height(&app) as usize * 8 } else { 0 },
            }));
        }
    }
    let output = serde_json::json!({"scope":"offscreen D2D composition only; no HWND upload, Shell loading, mouse latency or DWM presentation", "debug_assertions": cfg!(debug_assertions), "rows":rows});
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test/output/frame-reuse");
    std::fs::create_dir_all(&root).unwrap();
    let json = serde_json::to_string_pretty(&output).unwrap();
    std::fs::write(root.join("composition.json"), &json).unwrap();
    println!("{json}");
}

use super::*;
use crate::application::ports::IconImage;
#[test]
fn focus_outline_is_local_and_disappears_without_changing_selection() {
    let mut app = BoxSession::default();
    app.items.truncate(1);
    app.select(0, false);
    let view = BoxView { scale: 1.5 };
    let bounds = view.item_bounds(&app, 0).intersection(view.viewport(&app));
    let (mut normal, _) = compose(&app, &view, true).unwrap();
    let baseline = normal.pixels().to_vec();
    app.keyboard_active = true;
    let (mut focused, _) = compose(&app, &view, true).unwrap();
    let mut changed = false;
    for (i, pixel) in focused.pixels().iter().enumerate() {
        if *pixel != baseline[i] {
            changed = true;
            assert!(bounds.contains(
                i as i32 % app.layout.rect.width,
                i as i32 / app.layout.rect.width
            ));
        }
    }
    assert!(changed);
    app.keyboard_active = false;
    let (mut restored, _) = compose(&app, &view, true).unwrap();
    assert_eq!(restored.pixels(), baseline);
    assert_eq!(app.selected, vec![0]);
}
#[test]
fn wrapped_labels_keep_two_lines_and_shadow_inside_shared_bounds_at_each_dpi() {
    for scale in [1., 1.25, 1.5, 2.] {
        let view = BoxView { scale };
        let width = view.px(140);
        let mut surface = Surface::new(width, view.px(90)).unwrap();
        let mut cache = CanvasCache::default();
        let mut canvas = cache.begin(&surface, 12. * scale).unwrap();
        let bounds = Rect {
            x: view.px(10),
            y: view.px(10),
            width: view.px(120),
            height: view.px(60),
        };
        canvas
            .item_label(
                "中文第一行\n中文第二行\n不应显示的第三行",
                bounds,
                0xffffffff,
                true,
            )
            .unwrap();
        canvas.finish().unwrap();
        let pixels = surface.pixels();
        let mut second_line = false;
        let mut shadow = false;
        for (i, pixel) in pixels.iter().copied().enumerate() {
            let (x, y) = (i as i32 % width, i as i32 / width);
            if !bounds.contains(x, y) || y >= bounds.y + view.px(30) {
                assert_eq!(pixel, 0, "outside two-line text at {scale}: {x},{y}");
            }
            second_line |= y >= bounds.y + view.px(15) && pixel >> 24 > 0;
            shadow |= pixel >> 24 > (pixel & 255);
            assert!(((pixel >> 16) & 255) <= pixel >> 24);
            assert!(((pixel >> 8) & 255) <= pixel >> 24);
            assert!((pixel & 255) <= pixel >> 24);
        }
        assert!(
            second_line && shadow,
            "missing second line or shadow at {scale}"
        );
    }
}
#[test]
fn dock_grip_and_names_never_paint_reserved_space_or_rounded_corners_during_zoom() {
    use crate::domain::dock::{DockAnchor, DockOptions, DockPresentation};
    for anchor in DockAnchor::ALL {
        for strength in [0.0, 1.0] {
            let mut app = BoxSession::default();
            app.items.truncate(3);
            app.layout.rect.width = 600;
            app.layout.rect.height = 400;
            app.appearance.corner_radius = 48;
            app.presentation.dock = Some(DockPresentation {
                options: DockOptions {
                    anchor,
                    zoom: true,
                    zoom_percent: 250,
                    show_names: true,
                    name_size: 32,
                    ..Default::default()
                },
                box_layout: Default::default(),
            });
            app.dock_hover = crate::application::box_session::DockHover {
                focus: 1.0,
                strength,
            };
            let view = BoxView { scale: 1.0 };
            let (mut back, mut front) = compose(&app, &view, true).unwrap();
            for y in 0..view.height(&app) {
                let span = view.visible_span(&app, y);
                for x in 0..app.layout.rect.width {
                    if !span.is_some_and(|(a, b)| x >= a && x < b) {
                        let i = (y * app.layout.rect.width + x) as usize;
                        assert_eq!(back.pixels()[i], 0);
                        assert_eq!(front.pixels()[i], 0);
                    }
                }
            }
        }
    }
}
#[test]
fn actual_item_render_grays_missing_shortcut_target_without_changing_source_or_unverified_links() {
    use crate::domain::{
        catalog::{Availability, ItemKind},
        shortcut::ShortcutStatus,
    };
    let mut app = BoxSession::default();
    app.items.truncate(1);
    app.title.clear();
    app.status.clear();
    app.layout.opacity = 0;
    let path = std::env::current_dir()
        .unwrap()
        .join("test/output/model-only.lnk");
    app.items[0].target = path.clone().into();
    app.items[0].kind = ItemKind::Shortcut;
    assert!(app.icons.insert(
        path.clone().into(),
        IconImage {
            size: 1,
            pixels: vec![0xffff0000]
        }
    ));
    let view = BoxView { scale: 1.0 };
    let icon = view.icon_rect(&app, 0);
    let index =
        ((icon.y + icon.height / 2) * app.layout.rect.width + icon.x + icon.width / 2) as usize;
    let (mut normal, _) = compose(&app, &view, true).unwrap();
    assert_eq!(normal.pixels()[index], 0xffff0000);
    app.items[0].metadata.shortcut = Some(ShortcutStatus::Missing(path.with_extension("target")));
    let (mut warning, _) = compose(&app, &view, true).unwrap();
    let pixel = warning.pixels()[index];
    assert_eq!(pixel >> 24, 255);
    assert_eq!((pixel >> 16) & 255, (pixel >> 8) & 255);
    assert_eq!(pixel & 255, (pixel >> 8) & 255);
    assert_ne!(pixel, 0xffff0000);
    assert_eq!(app.items[0].availability, Availability::Available);
    assert_eq!(app.items[0].target.file_path(), Some(path.as_path()));
    app.items[0].metadata.shortcut = Some(ShortcutStatus::Unverified("system target".into()));
    let (mut unverified, _) = compose(&app, &view, true).unwrap();
    assert_eq!(unverified.pixels()[index], 0xffff0000);
}
#[test]
fn bounded_shell_raster_scales_to_the_item_and_keeps_clipped_pixels_untouched() {
    let mut surface = Surface::new(6, 6).unwrap();
    surface.pixels().fill(0);
    let image = IconImage {
        size: 2,
        pixels: vec![0xffff0000, 0xff00ff00, 0, 0xffffffff],
    };
    surface.blend_image(
        &image,
        Rect {
            x: 1,
            y: 1,
            width: 4,
            height: 4,
        },
        Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 6,
        },
        false,
    );
    let pixels = surface.pixels();
    assert_eq!(pixels[7], 0xffff0000);
    assert_eq!(pixels[9], 0xff00ff00);
    assert_eq!(pixels[19], 0);
    assert_eq!(pixels[21], 0xffffffff);
    assert_eq!(pixels[22], 0);
    assert_eq!(pixels[0], 0);
}
#[test]
fn grayscale_scaling_preserves_alpha_and_malformed_sources_leave_the_surface_unchanged() {
    let mut surface = Surface::new(4, 4).unwrap();
    surface.pixels().fill(0);
    let target = Rect {
        x: 0,
        y: 0,
        width: 4,
        height: 4,
    };
    surface.blend_image(
        &IconImage {
            size: 1,
            pixels: vec![0x80400000],
        },
        target,
        target,
        true,
    );
    assert!(surface.pixels().iter().all(|p| *p == 0x80131313));
    surface.blend_image(
        &IconImage {
            size: 2,
            pixels: vec![0; 3],
        },
        target,
        target,
        false,
    );
    assert!(surface.pixels().iter().all(|p| *p == 0x80131313));
}

#[test]
fn title_and_body_fills_use_separate_colors_and_strengths_with_box_opacity() {
    use crate::domain::appearance::Rgb;
    let mut app = BoxSession::default();
    app.items.clear();
    app.title.clear();
    app.status.clear();
    app.layout.rect.width = 160;
    app.layout.rect.height = 100;
    app.layout.opacity = 128;
    app.appearance.title.color = Rgb::new(200, 0, 0);
    app.appearance.title.opacity = 128;
    app.appearance.body.color = Rgb::new(0, 120, 0);
    let (mut surface, _) = compose(&app, &BoxView { scale: 1.0 }, true).unwrap();
    assert_eq!(surface.pixels()[38 * 160 + 80], color(200, 0, 0, 64));
    assert_eq!(surface.pixels()[80 * 160 + 80], color(0, 120, 0, 128));
}
#[test]
fn directwrite_tints_header_and_body_without_losing_antialias_alpha() {
    use crate::domain::appearance::Rgb;
    let mut app = BoxSession::default();
    app.items.clear();
    app.title = "T".into();
    app.status = "T".into();
    app.layout.rect.width = 160;
    app.layout.rect.height = 110;
    app.layout.opacity = 0;
    app.appearance.title_text = Rgb::new(255, 0, 0);
    app.appearance.text = Rgb::new(0, 255, 0);
    let (mut surface, _) = compose(&app, &BoxView { scale: 1.0 }, true).unwrap();
    let pixels = surface.pixels();
    assert!(
        pixels[..40 * 160]
            .iter()
            .any(|p| p >> 24 > 0 && p & 0x00ff0000 > 0 && p & 0x0000ffff == 0)
    );
    assert!(
        pixels[40 * 160..]
            .iter()
            .any(|p| p >> 24 > 0 && p & 0x0000ff00 > 0 && p & 0x00ff00ff == 0)
    );
    assert!(pixels.iter().all(|p| ((p >> 16) & 255) <= p >> 24
        && ((p >> 8) & 255) <= p >> 24
        && (p & 255) <= p >> 24));
}

#[test]
fn cached_target_rebinds_new_dibs_and_releases_before_thread_exit() {
    // Regression for the abandoned TLS cache: joining must not hang while
    // Windows tears down per-thread state. The cache is an ordinary local.
    let worker = std::thread::spawn(|| {
        let mut cache = CanvasCache::default();
        for scale in [1., 1.25, 1.5, 2.] {
            let mut app = BoxSession {
                title: "中文测试：透明边缘".into(),
                ..Default::default()
            };
            app.layout.opacity = 0;
            app.layout.rect.width = 500;
            app.layout.rect.height = 400;
            for _ in 0..4 {
                let (mut back, _) =
                    compose_cached(&app, &BoxView { scale }, true, &mut cache).unwrap();
                assert!(back.pixels().iter().any(|p| *p >> 24 > 0));
                assert!(back.pixels().iter().all(|p| ((p >> 16) & 255) <= p >> 24
                    && ((p >> 8) & 255) <= p >> 24
                    && (p & 255) <= p >> 24));
            }
        }
        cache.reset();
    });
    worker.join().unwrap();
}

#[test]
fn clearing_marquee_restores_identical_pixels_with_reused_target() {
    let mut app = BoxSession::default();
    let view = BoxView { scale: 1.25 };
    let mut cache = CanvasCache::default();
    let (mut first, _) = compose_cached(&app, &view, true, &mut cache).unwrap();
    let original = first.pixels().to_vec();
    app.selection_box = Some(Rect {
        x: 30,
        y: 60,
        width: 130,
        height: 150,
    });
    let (mut marked, _) = compose_cached(&app, &view, true, &mut cache).unwrap();
    assert_ne!(original, marked.pixels());
    app.selection_box = None;
    let (mut restored, _) = compose_cached(&app, &view, true, &mut cache).unwrap();
    assert_eq!(original, restored.pixels());
}

#[test]
fn legacy_input_alpha_survives_direct2d_clear_without_filling_outside_shape() {
    let mut app = BoxSession::default();
    app.items.clear();
    app.layout.pass_blank = false;
    let view = BoxView { scale: 1.0 };
    let (_, mut front) = compose(&app, &view, false).unwrap();
    let w = app.layout.rect.width;
    for y in 0..view.height(&app) {
        for (left, right) in view.interactive_spans(&app, y) {
            assert!(
                front.pixels()[(y * w + left) as usize..(y * w + right) as usize]
                    .iter()
                    .all(|p| *p >> 24 > 0)
            );
        }
    }
    assert_eq!(front.pixels()[0], 0);
}
#[test]
fn titleless_empty_content_has_no_hidden_header_or_status_pixels() {
    let mut app = BoxSession::default();
    app.items.clear();
    app.layout.opacity = 0;
    app.appearance.title_visible = false;
    app.layout.rect.width = 160;
    app.layout.rect.height = 110;
    let (mut surface, _) = compose(&app, &BoxView { scale: 1.0 }, true).unwrap();
    assert!(surface.pixels().iter().all(|p| *p == 0));
}

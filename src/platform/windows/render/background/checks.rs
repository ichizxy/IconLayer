use super::*;
use crate::{
    application::images::RasterImage,
    domain::background::{Background, ImageId},
};
fn app(fit: ImageFit) -> BoxSession {
    let mut app = BoxSession::default();
    app.items.clear();
    app.title.clear();
    app.status.clear();
    app.layout.rect.width = 4;
    app.layout.rect.height = 4;
    app.layout.opacity = 255;
    app.appearance.title_visible = false;
    app.appearance.status_visible = false;
    app.appearance.corner_radius = 0;
    app.appearance.background = Some(Background {
        asset: ImageId::try_from("0".repeat(48)).unwrap(),
        fit,
        opacity: 255,
        auto_theme: false,
    });
    app.background_image = Some(std::sync::Arc::new(RasterImage {
        width: 2,
        height: 1,
        pixels: vec![0xffff0000, 0xff0000ff],
    }));
    app
}
#[test]
fn image_cover_contain_and_stretch_have_different_sampling_without_spill() {
    for fit in [ImageFit::Cover, ImageFit::Contain, ImageFit::Stretch] {
        let app = app(fit);
        let mut surface = Surface::new(4, 4).unwrap();
        surface.pixels().fill(0);
        draw(&mut surface, &app, &BoxView { scale: 1.0 });
        for y in 0..4 {
            for x in 0..4 {
                let expected = if fit == ImageFit::Contain && (y == 0 || y == 3) {
                    0
                } else if x < 2 {
                    0xffff0000
                } else {
                    0xff0000ff
                };
                assert_eq!(surface.pixels()[y * 4 + x], expected, "{fit:?} ({x},{y})");
            }
        }
    }
}
#[test]
fn background_alpha_round_corners_and_caption_obey_the_box_without_capturing_blank() {
    let mut app = app(ImageFit::Stretch);
    app.layout.rect.width = 160;
    app.layout.rect.height = 100;
    app.layout.opacity = 128;
    app.layout.pass_blank = true;
    app.appearance.title_visible = true;
    app.appearance.status_visible = true;
    app.appearance.corner_radius = 12;
    app.appearance.background.as_mut().unwrap().opacity = 128;
    app.background_image = Some(std::sync::Arc::new(RasterImage {
        width: 1,
        height: 1,
        pixels: vec![0x80400000],
    }));
    let view = BoxView { scale: 1.0 };
    let before = view.interactive(&app, 80, 55);
    let mut surface = Surface::new(160, 100).unwrap();
    surface.pixels().fill(0);
    draw(&mut surface, &app, &view);
    assert_eq!(surface.pixels()[55 * 160 + 80], 0x20100000);
    assert_eq!(surface.pixels()[20 * 160 + 80], 0);
    assert_eq!(surface.pixels()[85 * 160 + 80], 0);
    assert_eq!(surface.pixels()[0], 0);
    assert_eq!(view.interactive(&app, 80, 55), before);
    assert!(!before);
    app.layout.collapsed = true;
    surface.pixels().fill(0);
    draw(&mut surface, &app, &view);
    assert!(surface.pixels().iter().all(|p| *p == 0));
}

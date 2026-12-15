use super::*;

#[test]
fn crop_covers_corners_without_losing_small_sources() {
    assert!(Crop::centered(0, 1).is_none());
    assert!(Crop::centered(1, -1).is_none());
    for (w, h) in [
        (1, 1),
        (1, 12),
        (16, 16),
        (451, 1267),
        (16384, 800),
        (16384, 16384),
    ] {
        let crop = Crop::centered(w, h).unwrap();
        assert_eq!(crop.slider(), 0);
        assert_eq!(crop.at_slider(Crop::SLIDER_MAX).square().side, 1);
        let mut previous = crop.square().side;
        for tick in 0..=Crop::SLIDER_MAX {
            let c = crop.at_slider(tick);
            assert!((1..=previous).contains(&c.square().side));
            previous = c.square().side;
            let a = c.shifted(-w, -h);
            let b = a.shifted(w, h);
            assert_eq!((a.square().left, a.square().top), (0, 0));
            assert_eq!(
                (b.square().bounds().right, b.square().bounds().bottom),
                (w, h)
            );
            assert_eq!(b.reset(), crop);
        }
    }
}

#[test]
fn logarithmic_slider_tracks_actual_pixels_not_the_requested_tick() {
    let full = Crop::centered(16384, 16384).unwrap();
    let middle = full.at_slider(Crop::SLIDER_MAX / 2);
    assert_eq!(middle.square().side, 128);
    assert_eq!(middle.percent(), 12800);
    assert_eq!(middle.slider(), Crop::SLIDER_MAX / 2);
    assert_eq!(full.at_slider(-1), full);
    assert_eq!(full.at_slider(i32::MAX).slider(), Crop::SLIDER_MAX);
    let tiny = Crop::centered(1, 12).unwrap();
    assert_eq!(tiny.at_slider(Crop::SLIDER_MAX), tiny);
    assert_eq!(tiny.zoom(1).slider(), 0);
    assert_eq!(tiny.zoom(-1).percent(), 100);
}

#[test]
fn steps_preserve_integer_center_and_advance_even_on_tiny_sources() {
    let crop = Crop::centered(768, 512).unwrap();
    assert_eq!(crop.zoom(0), crop);
    assert_eq!(crop.zoom(6).percent(), 200);
    assert_eq!(crop.zoom(6).zoom(-6), crop);
    let small = Crop::centered(4, 4).unwrap();
    let odd = small.zoom(1);
    assert_eq!(
        odd.square(),
        Square {
            left: 1,
            top: 1,
            side: 3
        }
    );
    assert_eq!(odd.zoom(-1), small);
    assert_eq!(odd.zoom(1).zoom(1).square().side, 1);
    assert_eq!(small.zoom(i32::MAX).zoom(i32::MIN), small);
}

#[test]
fn arrows_and_drag_move_the_image_beneath_the_same_frame() {
    let frame = Square::stage(500, 444);
    assert_eq!(
        frame,
        Square {
            left: 72,
            top: 44,
            side: 355
        }
    );
    let crop = Crop::centered(768, 512).unwrap().zoom(2);
    assert_eq!(
        crop.square(),
        Square {
            left: 181,
            top: 53,
            side: 406
        }
    );
    let start = crop.nudge(Direction::Left, false);
    assert_eq!(start.nudge(Direction::Right, false), crop);
    assert_eq!(start.nudge(Direction::Up, true).square().top, 63);
    assert_eq!(start.nudge(Direction::Down, true).square().top, 43);
    let origin = Point { x: 250, y: 180 };
    let drag = start.drag(origin, frame);
    let moved = drag.to(Point { x: 205, y: 220 });
    assert_eq!(
        moved.square(),
        Square {
            left: 233,
            top: 7,
            side: 406
        }
    );
    assert_eq!(moved.slider(), start.slider());
    let edge = drag.to(Point {
        x: i32::MIN,
        y: i32::MAX,
    });
    assert_eq!(edge.square().bounds().right, 768);
    assert_eq!(edge.square().top, 0);
    assert_eq!(drag.to(origin), start);
}

#[test]
fn preview_centers_the_requested_side_or_fits_a_narrow_swatch() {
    assert_eq!(
        Square::preview(197, 195, 84),
        Square {
            left: 56,
            top: 55,
            side: 84
        }
    );
    assert_eq!(
        Square::preview(80, 64, 84),
        Square {
            left: 16,
            top: 8,
            side: 48
        }
    );
}

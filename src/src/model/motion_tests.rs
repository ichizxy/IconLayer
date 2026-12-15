use super::*;

fn shadows(d: &Desktop) -> Vec<Frame> {
    d.frames().into_iter().filter(|f| f.ghost).collect()
}

fn mid(r: Rect) -> Point {
    point(
        r.left + (r.right - r.left) / 2,
        r.top + (r.bottom - r.top) / 2,
    )
}

#[test]
fn batch_conflicts_prefer_the_target_screen_then_distance_and_slot_order() {
    let mut d = import(
        native(vec![None; 225], true, false),
        vec![
            screen("main", 0, 0, 1150, 2250, 144, 225),
            screen("left", -575, 0, 575, 2250, 96, 225),
        ],
    );
    let at = d.center(d.cells[0]);
    let mut expected = d.grid_centers().collect::<Vec<_>>();
    expected.sort_by_key(|p| (p.x < 0, (p.x - at.x).pow(2) + (p.y - at.y).pow(2)));
    let created = (1..225).map(|id| (id, at)).collect::<Vec<_>>();
    let start = std::time::Instant::now();
    d.place_created(&created);
    println!("224 conflicts: {:?}", start.elapsed());
    let landed = d.cells.iter().map(|&c| d.center(c)).collect::<Vec<_>>();
    assert_eq!(landed, expected);
}

#[test]
fn batch_free_hit_blocks_two_slots_or_rolls_back_the_whole_batch() {
    for columns in [4, 5] {
        let mut d = import(
            native(vec![None; 4], false, false),
            vec![screen("main", 0, 0, columns * 115, 150, 144, 4)],
        );
        let before = d.cells.clone();
        let slots = d.grid_centers().collect::<Vec<_>>();
        let between = point((slots[1].x + slots[2].x) / 2, slots[1].y);
        d.place_created(&[(1, slots[0]), (2, slots[0]), (3, between)]);
        if columns == 4 {
            assert_eq!(d.cells, before);
        } else {
            let landed = d.cells.iter().map(|&c| d.center(c)).collect::<Vec<_>>();
            assert_eq!(landed, [slots[0], slots[3], slots[4], between]);
        }
    }
}

#[test]
fn seam_round_trip_keeps_grip_and_group_for_each_pixel() {
    for grid in [true, false] {
        for count in [1, 2] {
            let panels = [0, 2560].map(|x| screen(&x.to_string(), x, 0, 2560, 1394, 144, count));
            let points = [point(20, 7), point(135, 7)];
            let mut d = import(
                native(
                    points[..count].iter().copied().map(Some).collect(),
                    grid,
                    false,
                ),
                panels.into(),
            );
            d.key(Key::All, CTRL);
            let before = d.cells.clone();
            let grip = point(69, 50);
            d.down(grip, PLAIN);
            let path = 2360..=2680;
            for x in path.clone().chain(path.rev()) {
                d.move_to(point(x, 350));
                let ghosts = shadows(&d);
                assert_eq!(ghosts.len(), count);
                for (f, from) in ghosts.iter().zip(points) {
                    assert_eq!(
                        f.icon.left,
                        x - grip.x + from.x,
                        "cursor={x} member={}",
                        f.id
                    );
                    assert_eq!(f.icon.top, 307);
                }
                assert_eq!(d.cells, before);
            }
            d.key(Key::Escape, PLAIN);
            assert!(shadows(&d).is_empty() && d.cells == before);

            // The pointer is on the right panel; the image center is still
            // on the left. Do not move the whole group to the pointer's side.
            let end = point(2560, 350);
            d.down(grip, PLAIN);
            d.move_to(end);
            let ghosts = shadows(&d);
            assert!(ghosts[0].icon.left < 2560 && ghosts[0].icon.right > 2560);
            d.up(end);
            let landed: Vec<_> = (0..count).map(|i| d.icon_frame(i).icon).collect();
            println!(
                "grid={grid} n={count} @2560 before={:?} after={landed:?}",
                ghosts.iter().map(|g| g.icon).collect::<Vec<_>>()
            );
            exact(&d, 0, point(if grid { 2435 } else { 2486 }, 307));
            if count == 2 {
                exact(&d, 1, point(if grid { 2580 } else { 2626 }, 307));
            }
            d.apply(Undo).unwrap();
            assert_eq!(d.cells, before);
        }
    }
}

#[test]
fn vertical_seam_mixed_sources_and_negative_coordinates() {
    let panels = vec![
        screen("lower", -900, 0, 1600, 800, 144, 2),
        screen("upper", -780, -1000, 1600, 1000, 96, 2),
    ];
    let points = [point(-535, 157), point(-300, -293)];
    let mut d = import(native(points.map(Some).into(), true, false), panels);
    d.key(Key::All, CTRL);
    let grip = point(-488, 200);
    d.down(grip, PLAIN);
    for y in (-80..=85).rev().chain(-80..=530) {
        d.move_to(point(-253, y));
        let ghosts = shadows(&d);
        assert_eq!(ghosts.len(), 2);
        for (f, from) in ghosts.iter().zip(points) {
            assert_eq!(
                (f.icon.left, f.icon.top),
                (from.x + 235, from.y + y - grip.y)
            );
            assert_eq!(f.icon.right - f.icon.left, 74);
            assert!((2..=3).contains(&(f.label.top - f.icon.bottom)));
            assert!(mid(f.label).x.abs_diff(mid(f.icon).x) <= 1);
        }
    }
    d.up(point(-253, -80));
    for id in 0..2 {
        assert_eq!(d.screen(id).id, "upper");
        assert_eq!((d.cells[id].dx, d.cells[id].dy), (0, 0));
        assert_eq!(d.hit(d.center(d.cells[id])), Some(id));
    }
}

#[test]
fn exposed_edge_releases_gradually_where_the_second_panel_begins() {
    let panels = vec![
        screen("left", -640, 0, 640, 900, 144, 1),
        screen("right", 0, 300, 860, 850, 144, 1),
    ];
    let mut d = import(native(vec![Some(point(-620, 7))], false, false), panels);
    d.down(point(-583, 44), PLAIN);
    let mut previous = -74;
    for y in 100..=300 {
        d.move_to(point(-1, y));
        let f = &shadows(&d)[0];
        assert_eq!(mid(f.icon).y, y);
        assert!((0..=1).contains(&(f.icon.left - previous)));
        previous = f.icon.left;
    }
    assert_eq!(previous, -38);
    d.move_to(point(0, 300));
    assert_eq!(mid(shadows(&d)[0].icon), point(0, 300));
    d.up(point(0, 300));
    exact(&d, 0, point(0, 300));
}

#[test]
fn non_native_mixed_dpi_changes_scale_without_a_step_in_the_group_motion() {
    let mut d = Desktop::new(vec![
        screen("right", 0, 0, 920, 690, 144, 2),
        screen("left", -820, 0, 820, 690, 96, 2),
    ])
    .unwrap();
    d.key(Key::All, CTRL);
    d.down(point(69, 44), PLAIN);
    let mut last: Option<Vec<Frame>> = None;
    for x in (-339..=90).rev() {
        d.move_to(point(x, 208));
        let frames = shadows(&d);
        assert_eq!(frames.len(), 2);
        if let Some(previous) = &last {
            for (a, b) in previous.iter().zip(&frames) {
                let a = mid(a.icon);
                let b = mid(b.icon);
                assert!(
                    a.x.abs_diff(b.x) <= 2 && a.y.abs_diff(b.y) <= 1,
                    "cursor={x}: {a:?} -> {b:?}"
                );
            }
        }
        last = Some(frames);
    }
    for f in last.unwrap() {
        assert_eq!(f.dpi, 96);
        assert_eq!(f.icon.right - f.icon.left, 48);
        assert_eq!(mid(f.icon), point(-347, 204 + 100 * f.id as i32));
    }
}

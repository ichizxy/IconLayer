use super::*;

#[path = "motion_tests.rs"]
mod motion_tests;
#[path = "spacing_tests.rs"]
mod spacing_tests;

fn point(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn native(points: Vec<Option<Point>>, grid: bool, auto: bool) -> NativeLayout {
    NativeLayout {
        points,
        icon: 74,
        step: point(115, 150),
        grid,
        auto,
    }
}

fn import(layout: NativeLayout, screens: Vec<Screen>) -> Desktop {
    let mut d = Desktop::listed_native(items(layout.points.len() as u8), layout).unwrap();
    d.reflow(screens).unwrap();
    d
}

fn exact(d: &Desktop, id: usize, p: Point) {
    let f = d.icon_frame(id);
    assert_eq!(
        f.icon,
        Rect {
            left: p.x,
            top: p.y,
            right: p.x + 74,
            bottom: p.y + 74
        }
    );
    assert_eq!(d.hit(point(p.x + 37, p.y + 37)), Some(id));
}

fn projected(d: &Desktop, id: usize, center: Point, size: i32) {
    let f = d.icon_frame(id);
    assert_eq!(f.image_size, size);
    assert_eq!(f.icon.right - f.icon.left, size);
    assert_eq!(f.icon.bottom - f.icon.top, size);
    assert_eq!(f.icon.middle(), center);
    assert_eq!(d.hit(center), Some(id));
    assert!(f.label.middle().x.abs_diff(center.x) <= 1);
    assert_eq!(f.label.top, f.icon.bottom + px(f.dpi, 3));
}

#[test]
fn native_dpi_tracks_each_display_from_its_own_capture_across_reorder_and_replug()
-> Result<(), String> {
    let panels = |right, left, n| {
        vec![
            screen("main", 0, 0, 920, 650, right, n),
            screen("left", -800, -150, 780, 720, left, n),
        ]
    };
    let points = [point(632, 385), point(-536, 118)];
    let mut d = import(
        native(points.map(Some).into(), false, false),
        panels(144, 96, 2),
    );
    let original = d.frames();
    let record = d.record();
    let right = point(669, 422);
    let left = point(-499, 155);
    projected(&d, 0, right, 74);
    projected(&d, 1, left, 74);
    let mut equal = panels(96, 96, 2);
    equal.reverse();
    d.reflow(equal)?;
    projected(&d, 0, right, 49);
    projected(&d, 1, left, 74);
    d.reflow(vec![panel(2)])?;
    d.reflow(panels(120, 144, 2))?;
    projected(&d, 0, right, 62);
    projected(&d, 1, left, 111);
    assert_eq!(d.record(), record);
    d.reflow(panels(144, 96, 2))?;
    assert_eq!(d.frames(), original);
    Ok(())
}

#[test]
fn native_dpi_preserves_zoom_follow_drag_and_new_item_centres() -> Result<(), String> {
    let right = |dpi, n| screen("main", 0, 0, 920, 650, dpi, n);
    let mut d = import(
        native(vec![Some(point(406, 275))], false, false),
        vec![right(144, 1), second(1)],
    );
    d.set_icon_size(Some(IconSize::Large))?;
    let zoomed = d.icon_frame(0).icon.middle();
    d.reflow(vec![right(96, 1), second(1)])?;
    projected(&d, 0, zoomed, 64);
    d.apply(Undo)?;
    assert_eq!(d.icon_size(), None);
    projected(&d, 0, point(443, 312), 49);
    d.apply(Redo)?;
    projected(&d, 0, zoomed, 64);
    d.set_icon_size(None)?;
    drag(&mut d, 0, point(-340, 200));
    projected(&d, 0, point(-340, 200), 74);
    drag(&mut d, 0, point(367, 201));
    let map = [None, Some(0)];
    let mut next = d.relisted(vec![row(1, "new"), row(0, "old")], &map)?;
    next.reflow(vec![right(96, 2), second(2)])?;
    d.replace(next, &map)?;
    let new = d.icon_frame(0).icon.middle();
    for (dpi, size) in [(96, 49), (144, 74), (96, 49)] {
        d.reflow(vec![right(dpi, 2), second(2)])?;
        projected(&d, 0, new, size);
        projected(&d, 1, point(367, 201), size);
    }
    Ok(())
}

#[test]
fn scaling_up_can_keep_more_native_homes_than_complete_grid_slots() -> Result<(), String> {
    let screen = |dpi| screen("main", 0, 0, 235, 160, dpi, 4);
    for size in [None, Some(IconSize::Medium)] {
        let mut d = import(
            NativeLayout {
                points: vec![None; 4],
                icon: 48,
                step: point(77, 100),
                grid: true,
                auto: false,
            },
            vec![screen(96)],
        );
        d.set_icon_size(size)?;
        let before = d.frames();
        d.reflow(vec![screen(144)])?;
        assert_eq!(d.grid_centers().count(), 3);
        check_images(&d, 72, std::iter::repeat_n(screen(144).work, 4));
        let enlarged = d.frames();
        let mut restored = d.clone();
        restored.restore_archive(&d.archive_layout()?, size)?;
        assert_eq!(restored.frames(), enlarged);
        assert!(restored.set_icon_size(Some(IconSize::Large)).is_err());
        let mapping = [Some(0), Some(1), Some(2), Some(3)];
        let mut next = restored.relisted(items(4), &mapping)?;
        next.reflow(vec![screen(144)])?;
        restored.replace(next, &mapping)?;
        assert_eq!(restored.frames(), enlarged);
        if size.is_some() {
            let mut tiny = screen(144);
            tiny.work.bottom = 90;
            assert!(matches!(
                restored.reflow(vec![tiny]),
                Err(ReflowError::Capacity { .. })
            ));
            assert_eq!(restored.frames(), enlarged);
        }
        d.reflow(vec![screen(96)])?;
        assert_eq!(d.frames(), before);
    }
    Ok(())
}

#[test]
fn free_dpi_growth_uses_the_gap_below_an_exhausted_grid() -> Result<(), String> {
    let panel = |dpi| screen("main", 0, 0, 235, 160, dpi, 4);
    let positions = [point(14, 0), point(91, 0), point(168, 0), point(168, 48)];
    let mut d = import(
        NativeLayout {
            points: positions.map(Some).into(),
            icon: 48,
            step: point(77, 100),
            grid: false,
            auto: false,
        },
        vec![panel(96)],
    );
    let before = d.frames();
    d.reflow(vec![panel(144)])?;
    assert_eq!(d.grid_centers().count(), 3);
    let images = check_images(&d, 72, std::iter::repeat_n(panel(144).work, 4));
    assert_eq!((images[3].left, images[3].top), (156, 72));
    d.reflow(vec![panel(96)])?;
    assert_eq!(d.frames(), before);
    Ok(())
}

#[test]
fn growing_free_drag_preserves_the_grip_and_only_opens_conflicting_offsets() -> Result<(), String> {
    let panels = |dpi| {
        vec![
            screen("main", 0, 0, 920, 650, 96, 2),
            screen("target", 920, 0, 920, 650, dpi, 2),
        ]
    };
    for gap in [50, 136] {
        let mut d = import(
            NativeLayout {
                points: vec![Some(point(80, 100)), Some(point(80 + gap, 100))],
                icon: 48,
                step: point(77, 100),
                grid: false,
                auto: false,
            },
            panels(96),
        );
        d.reflow(panels(216))?;
        d.key(Key::All, CTRL);
        let origin = d.icon_frame(0).icon.middle();
        let end = point(1270, 330);
        d.down(origin, PLAIN);
        d.move_to(end);
        let ghosts: Vec<_> = d
            .frames()
            .into_iter()
            .filter(|f| f.ghost)
            .map(|f| {
                assert_eq!(f.image_size, 108);
                f.icon
            })
            .collect();
        assert_eq!(ghosts.len(), 2);
        assert_eq!(ghosts[0].middle(), end);
        assert_eq!(ghosts[1].middle(), point(end.x + gap.max(108), end.y));
        d.up(end);
        let landed = check_images(&d, 108, std::iter::repeat_n(panels(216)[1].work, 2));
        assert_eq!(ghosts, landed);
        d.reflow(panels(216))?;
        assert_eq!(
            landed,
            check_images(&d, 108, std::iter::repeat_n(panels(216)[1].work, 2))
        );
    }
    Ok(())
}

#[test]
fn larger_native_images_resolve_local_collisions_without_moving_unrelated_homes()
-> Result<(), String> {
    let panels = |dpi| vec![screen("main", 0, 0, 920, 650, dpi, 4), second(4)];
    let points = [
        point(20, 7),
        point(99, 7),
        point(321, 324),
        point(-805, -155),
    ];
    let mut d = import(native(points.map(Some).into(), false, false), panels(96));
    let before = d.frames();
    d.reflow(panels(144))?;
    let a = d.icon_frame(0).icon;
    let b = d.icon_frame(1).icon;
    assert!(!a.overlaps(b));
    assert_eq!(d.hit(a.middle()), Some(0));
    assert_eq!(d.hit(b.middle()), Some(1));
    projected(&d, 2, point(358, 361), 111);
    exact(&d, 3, points[3]);
    let enlarged = d.frames();
    d.reflow(panels(144))?;
    assert_eq!(d.frames(), enlarged);
    d.reflow(panels(96))?;
    assert_eq!(d.frames(), before);
    Ok(())
}

#[test]
fn archive_recalibrates_origin_and_only_reserves_matching_identities() -> Result<(), String> {
    let p = point(379, 229);
    let q = point(721, 377);
    let mut d = import(native(vec![Some(p), Some(q)], true, true), vec![panel(2)]);
    d.select_item(0);
    let bytes = codec::encode(&d.archive_layout()?, 1)?;
    assert!(codec::decode(&bytes).is_err());
    let record = codec::decode_archive(&bytes)?;
    let mut next = Desktop::listed_native(
        vec![row(8, "item-1"), row(9, "new"), row(0, "renamed")],
        native(
            vec![
                Some(point(62, 50)),
                Some(point(62, 200)),
                Some(point(62, 350)),
            ],
            true,
            false,
        ),
    )?;
    next.reflow(vec![panel(3)])?;
    next.restore_archive(&record, None)?;
    exact(&next, 2, p);
    assert_eq!(next.focus(), Some(2));
    assert_eq!(next.icon_size(), None);
    assert_eq!(next.view(), d.view());
    assert_ne!(next.icon_frame(0).icon, d.icon_frame(1).icon);
    assert_eq!(next.archive_layout()?.count(), 3);
    nonoverlap(&next);
    Ok(())
}

#[test]
fn compact_gap_tracks_move_history_arrangement_and_title_metrics() -> Result<(), String> {
    let panels = || {
        vec![
            screen("main", 0, 0, 230, 280, 144, 2),
            screen("second", 230, 0, 460, 280, 96, 2),
        ]
    };
    let a = point(20, 98);
    let b = point(20, 206);
    let mut d = import(native(vec![Some(b), Some(a)], false, false), panels());
    let gap = point(57, 190);
    let raised = d.icon_frame(1).label;
    assert_eq!(raised.bottom, a.y);
    assert_eq!(d.hit(gap), Some(0));
    drag(&mut d, 0, point(350, 80));
    assert_eq!(d.icon_frame(0).dpi, 96);
    assert_eq!(d.hit(gap), Some(1));
    d.apply(Undo)?;
    exact(&d, 0, b);
    assert_eq!(d.icon_frame(1).label, raised);
    assert_eq!(d.hit(gap), Some(0));
    d.apply(Redo)?;
    assert_eq!(d.hit(gap), Some(1));
    d.apply(Undo)?;
    let labels = |dpi| {
        Ok(MeasuredLabels {
            line_px: px(dpi, 12),
            labels: vec![vec!["a".into()], vec!["b".into()]],
            titles: Vec::new(),
        })
    };
    d.refresh_labels(labels)?;
    assert!(d.icon_frame(1).label.top >= a.y + 74);
    assert_eq!(d.hit(point(57, 180)), Some(1));
    assert_eq!(d.hit(point(57, 200)), Some(0));
    d.arrange(&[1, 0])?;
    for id in 0..2 {
        let center = d.center(d.cells[id]);
        assert!(d.icon_frame(id).icon.contains(center));
        assert_eq!(d.hit(center), Some(id));
    }
    println!("PASS compact gap: 144→96 DPI drag, undo/redo, remeasure, arrange");
    Ok(())
}

#[test]
fn compact_gap_never_moves_text_onto_another_image() {
    let points = [point(20, 7), point(20, 98), point(20, 206)];
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![screen("main", 0, 0, 230, 280, 144, 3)],
    );
    let gap = point(57, 190);
    assert!(d.icon_frame(1).lines.is_empty());
    assert_eq!(d.hit(gap), Some(2));
    d.move_to(point(57, 135));
    assert_eq!(d.hit(gap), Some(1));
    assert!(d.icon_frame(2).lines.is_empty());
    d.key(Key::End, PLAIN);
    assert_eq!(d.hit(gap), Some(2));
    d.key(Key::Up, CTRL);
    assert_eq!(d.hit(gap), Some(1));
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
    }
}

#[test]
fn settings_follow_measured_pixels_through_zoom_relist_and_undo() -> Result<(), String> {
    let positions = [point(20, 7), point(20, 307), point(-771, -139)];
    let panels = || vec![panel(3), second(3)];
    let mut d = import(native(positions.map(Some).into(), true, false), panels());
    assert_eq!(d.icon_size(), None);
    for size in [IconSize::Small, IconSize::Medium, IconSize::Large] {
        let px = match size {
            IconSize::Small => 48,
            IconSize::Medium => 72,
            IconSize::Large => 96,
        };
        d.set_icon_size(Some(size))?;
        let map = [Some(0), Some(1), Some(2)];
        let mut next = d.relisted(items(3), &map)?;
        next.reflow(panels())?;
        d.replace(next, &map)?;
        assert_eq!(d.icon_size(), Some(size));
        for frame in d.frames() {
            assert_eq!(frame.image_size, px);
        }
    }
    d.set_icon_size(None)?;
    d.apply(Undo)?;
    assert_eq!(d.icon_size(), Some(IconSize::Large));
    d.apply(Redo)?;
    d.reflow(panels())?;
    assert_eq!(d.icon_size(), None);
    for (i, p) in positions.into_iter().enumerate() {
        exact(&d, i, p);
    }
    println!(
        "two monitors, F5 identity remap: 74 -> 48 -> 72 -> 96 -> 74 (positions and hit boxes exact)"
    );
    Ok(())
}

fn check_images(d: &Desktop, px: i32, expected: impl Iterator<Item = Rect>) -> Vec<Rect> {
    let mut images = vec![];
    for (id, work) in expected.enumerate() {
        let image = d.icon_frame(id).icon;
        assert_eq!(d.screen(id).work, work, "id={id}");
        assert_eq!(
            (image.right - image.left, image.bottom - image.top),
            (px, px)
        );
        assert!(
            work.left <= image.left
                && image.right <= work.right
                && work.top <= image.top
                && image.bottom <= work.bottom,
            "id={id}, image={image:?}, work={work:?}"
        );
        assert!(
            !images.iter().any(|&r| image.overlaps(r)),
            "id={id}, image={image:?}"
        );
        assert_eq!(
            d.hit(point(image.left + px / 2, image.top + px / 2)),
            Some(id)
        );
        images.push(image);
    }
    assert_eq!(images.len(), d.frames().len());
    images
}

#[test]
fn zoom_rehomes_clipped_and_colliding_residuals_but_preserves_manual_positions()
-> Result<(), String> {
    let points = [
        point(20, 7),
        point(20, 157),
        point(-780, -143),
        point(-665, -143),
        point(-94, -143),
        point(-585, -143),
        point(-780, 496),
    ];
    let panels = || vec![panel(7), second(7)];
    let mut d = import(native(points.map(Some).into(), false, false), panels());
    drag(&mut d, 0, point(310, 155));
    let expected = |i| panels()[usize::from(i >= 2)].work;
    let moved = check_images(&d, 74, (0..7).map(expected));
    assert_eq!(moved[0].left, 273);
    d.set_icon_size(Some(IconSize::Large))?;
    let zoom = check_images(&d, 96, (0..7).map(expected));
    let mapping: Vec<_> = (0..7).rev().map(Some).collect();
    let mut next = d.relisted(items(7), &mapping)?;
    next.reflow(panels())?;
    d.replace(next, &mapping)?;
    assert!(
        check_images(&d, 96, (0..7).rev().map(expected))
            .into_iter()
            .eq(zoom.into_iter().rev())
    );
    d.set_icon_size(None)?;
    assert!(
        check_images(&d, 74, (0..7).rev().map(expected))
            .into_iter()
            .eq(moved.into_iter().rev())
    );
    Ok(())
}

#[test]
fn zoom_keeps_local_capacity_before_spilling_to_the_other_display() -> Result<(), String> {
    for extra in [false, true] {
        // At 96 px the first free image would consume both available slots.
        // The old second row must move, but can stay local with two residents.
        let mut points = vec![point(64, 7), point(135, 157), point(320, 7)];
        if extra {
            points.push(point(20, 157));
        }
        let panels = [0, 300].map(|x| screen(&x.to_string(), x, 0, 230, 235, 144, points.len()));
        let mut d = import(
            native(points.iter().copied().map(Some).collect(), false, false),
            panels.to_vec(),
        );
        d.set_icon_size(Some(IconSize::Large))?;
        let areas: Vec<_> = (0..points.len()).map(|i| d.screen(i).work).collect();
        assert_eq!(areas.iter().filter(|&&a| a == panels[0].work).count(), 2);
        assert_eq!(areas[2], panels[1].work);
        check_images(&d, 96, areas.into_iter());
        d.set_icon_size(None)?;
        for (id, p) in points.into_iter().enumerate() {
            exact(&d, id, p);
        }
    }
    Ok(())
}

#[test]
fn native_sort_direction_survives_undo_redo_and_auto_relist() -> Result<(), String> {
    let mut d = import(native(vec![None; 3], true, true), vec![panel(3)]);
    let mut rows = items(3);
    for (id, row) in rows.iter_mut().enumerate() {
        row.kind = row.name.clone();
        Arc::make_mut(&mut d.items)[id].kind = row.kind.clone();
    }
    let order = |d: &Desktop| {
        let mut ids = [0, 1, 2];
        ids.sort_by_key(|&id| d.cells[id]);
        ids
    };
    for (asc, desc) in [
        (Sort::Name, Sort::NameDescending),
        (Sort::Type, Sort::TypeDescending),
        (Sort::Size, Sort::SizeDescending),
        (Sort::ModifiedAscending, Sort::Modified),
    ] {
        assert!(d.apply(LayoutAction::Sort(asc))?);
        assert_eq!(order(&d), [0, 1, 2]);
        assert!(d.apply(LayoutAction::Sort(desc))?);
        assert_eq!(order(&d), [2, 1, 0]);
        assert!(!d.apply(LayoutAction::Sort(desc))?);
        d.apply(Undo)?;
        assert_eq!(d.view().sort, Some(asc));
        assert_eq!(order(&d), [0, 1, 2]);
        d.apply(Redo)?;
        assert_eq!(d.view().sort, Some(desc));
        assert_eq!(order(&d), [2, 1, 0]);
    }
    d.apply(LayoutAction::Sort(Sort::ModifiedAscending))?;
    rows[0].modified = Some(9);
    let mapping = [Some(0), Some(1), Some(2)];
    let mut next = d.relisted(rows, &mapping)?;
    next.reflow(vec![panel(3)])?;
    d.replace(next, &mapping)?;
    assert_eq!(order(&d), [1, 2, 0]);
    Ok(())
}

#[test]
fn native_gaps_preserve_auto_order_even_across_relisting() {
    let z = point(250, 457);
    let a = point(20, 7);
    let b = point(20, 307);
    let mut d = import(
        native(vec![Some(z), None, Some(a), Some(b)], true, true),
        vec![panel(4)],
    );
    assert!(d.view().auto && d.view().grid && d.view().sort.is_none());
    for (id, p) in [z, point(20, 157), a, b].into_iter().enumerate() {
        exact(&d, id, p);
    }
    let before = d.cells.clone();
    d.down(d.center(d.cells[0]), PLAIN);
    d.up(point(760, 95));
    assert_eq!(d.cells, before);
    let mapping = [Some(2), None, Some(0), Some(3)];
    let mut next = d.relisted(items(4), &mapping).unwrap();
    next.reflow(vec![panel(4)]).unwrap();
    d.replace(next, &mapping).unwrap();
    for (id, p) in [a, point(20, 157), z, b].into_iter().enumerate() {
        exact(&d, id, p);
    }
    assert_eq!(d.focus(), Some(2));
}

#[test]
fn grid_residuals_survive_multi_dpi_drag_reorder_replug_and_resize_undo() {
    let left = point(-771, -139);
    let off_grid = point(273, 376);
    let points = [point(20, 7), point(20, 307), off_grid, left];
    let panels = |n| vec![panel(n), second(n)];
    let mut d = import(native(points.map(Some).into(), true, false), panels(4));
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
    }
    let start = d.center(d.cells[0]);
    d.down(start, PLAIN);
    for x in -341..=-338 {
        d.move_to(point(x, 200));
        let ghost = d.frames().into_iter().find(|f| f.ghost).unwrap();
        assert_eq!(
            (ghost.icon.left, ghost.icon.top, ghost.dpi),
            (x - 37, 163, 96)
        );
    }
    d.up(point(-338, 200));
    let snapped = point(left.x + 3 * 115, left.y + 2 * 150);
    exact(&d, 0, snapped);
    d.apply(Undo).unwrap();
    assert_eq!(d.icon_frame(0).icon.left, 20);
    d.apply(Redo).unwrap();
    d.apply(Size(IconSize::Large)).unwrap();
    assert_eq!(d.icon_frame(0).icon.right - d.icon_frame(0).icon.left, 96);
    let zoomed = d.frames();
    d.reflow(panels(4)).unwrap();
    assert_eq!(d.frames(), zoomed);
    d.apply(Undo).unwrap();
    let mapping = [Some(3), Some(0), None, Some(2), Some(1)];
    let mut next = d.relisted(items(5), &mapping).unwrap();
    next.reflow(panels(5)).unwrap();
    d.replace(next, &mapping).unwrap();
    d.reflow(vec![panel(5)]).unwrap();
    d.reflow(vec![second(5), panel(5)]).unwrap();
    for (id, p) in [(0, left), (1, snapped), (3, off_grid), (4, points[1])] {
        exact(&d, id, p);
    }
}

#[test]
fn occupied_grid_drop_moves_only_the_conflicting_image() {
    let start = point(20, 7);
    let target = point(250, 157);
    let untouched = point(421, 322);
    let points = [start, point(293, 157), untouched, point(20, 457)];
    let mut d = import(native(points.map(Some).into(), true, false), vec![panel(4)]);
    drag(&mut d, 0, point(291, 191));
    for _ in 0..2 {
        exact(&d, 0, target);
        exact(&d, 1, start);
        exact(&d, 2, untouched);
        exact(&d, 3, points[3]);
        d.reflow(vec![panel(4)]).unwrap();
    }
}

#[test]
fn staged_zoom_shares_measurements_and_bounded_history_until_edited() -> Result<(), String> {
    let mut live = import(native(vec![None; 3], true, false), vec![panel(3)]);
    let homes = live.homes.clone();
    let sizes = [IconSize::Medium, IconSize::Small];
    for size in sizes.into_iter().cycle().take(20) {
        let mut staged = live.clone();
        assert!(staged.apply(Size(size))?);
        assert!(std::ptr::eq(live.layout_items(), staged.layout_items()));
        assert!(std::ptr::eq(live.screen(0), staged.screen(0)));
        assert!(Arc::ptr_eq(&homes, &staged.homes));
        live = staged;
    }
    let frames = live.frames();
    let revision = live.revision();
    // A failed settings write discards the staged projection and stack.
    let mut staged = live.clone();
    for _ in 0..16 {
        assert!(staged.apply(Undo)?);
        assert!(Arc::ptr_eq(&homes, &staged.homes));
    }
    assert!(!staged.can_apply(Undo));
    assert!(staged.apply(Redo)?);
    assert!(staged.apply(Redo)?);
    assert_eq!(staged.icon_size(), Some(IconSize::Small));
    assert!(staged.apply(Reset)?);
    staged.set_checkboxes(false);
    assert!(!staged.can_apply(Redo));
    assert!(!Arc::ptr_eq(&homes, &staged.homes));
    assert!(live.screen(0).checkboxes);
    assert_eq!(live.frames(), frames);
    assert_eq!(live.revision(), revision);
    assert!(!live.can_apply(Redo));
    assert!(live.apply(Undo)?);
    assert_eq!(live.icon_size(), Some(IconSize::Medium));
    Ok(())
}

#[test]
fn dense_free_zoom_undo_requires_the_original_projection() {
    let points = [point(0, 7), point(77, 7), point(154, 7)];
    let panel = screen("main", 0, 0, 230, 205, 144, 3);
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![panel.clone()],
    );
    assert_eq!(d.grid_centers().count(), 2);
    d.apply(Size(IconSize::Small)).unwrap();
    let small = d.frames();
    assert_eq!(d.grid_centers().count(), 4);
    assert!(small.iter().all(|f| f.icon.right - f.icon.left == 48));
    d.reflow(vec![panel.clone()]).unwrap();
    assert!(!d.can_apply(Size(IconSize::Medium)));
    assert!(d.can_apply(Undo));
    d.apply(Undo).unwrap();
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
    }
    println!(
        "dense free zoom: 3 images in 2 slots, 74 -> 48 -> 74 px, all positions and hits restored"
    );
    d.apply(Redo).unwrap();
    assert_eq!(d.frames(), small);
    let mut original = d.clone();
    let mut narrower = panel;
    narrower.work.right -= 1;
    d.reflow(vec![narrower]).unwrap();
    assert!(!d.can_apply(Undo));
    assert!(d.apply(Undo).is_err());
    assert_eq!(d.frames(), small);
    original.apply(Undo).unwrap();
    for (id, p) in points.into_iter().enumerate() {
        exact(&original, id, p);
    }
}

#[test]
fn free_group_right_edge_keeps_preview_spacing_and_both_hits() {
    let points = [point(20, 7), point(135, 7)];
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![screen("main", 0, 0, 2560, 1394, 144, 2)],
    );
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    d.down(point(57, 44), PLAIN);
    let end = point(2559, 44);
    d.move_to(end);
    let ghost: Vec<_> = d
        .frames()
        .into_iter()
        .filter(|f| f.ghost)
        .map(|f| f.icon)
        .collect();
    d.up(end);
    let landed = [0, 1].map(|id| d.icon_frame(id).icon);
    println!("free group right edge: preview={ghost:?}, landed={landed:?}");
    assert_eq!(ghost, landed);
    exact(&d, 0, point(2371, 7));
    exact(&d, 1, point(2486, 7));
}

#[test]
fn free_edge_unsnapped_dense_positions_ignore_label_overlap_and_preserve_motion() {
    // Three images in a screen where only two standard grid slots would fit.
    let points = [point(-5, -3), point(73, 9), point(151, 1)];
    let mut small = screen("transient:0", 0, 0, 230, 143, 144, 3);
    small
        .labels
        .iter_mut()
        .for_each(|l| l.push("second".into()));
    let mut d = import(
        native(points.map(Some).into(), false, false),
        vec![small.clone()],
    );
    assert!(!d.view().grid && !d.view().auto && !d.can_apply(Auto));
    assert!(d.icon_frame(0).bounds.overlaps(d.icon_frame(1).bounds));
    for (id, p) in points.into_iter().enumerate() {
        exact(&d, id, p);
    }
    drag(&mut d, 1, point(110, 91));
    d.apply(Undo).unwrap();
    exact(&d, 1, points[1]);
    d.apply(Redo).unwrap();
    d.reflow(vec![small]).unwrap();
    exact(&d, 1, point(73, 54));
    exact(&d, 0, points[0]);
    exact(&d, 2, points[2]);
}

#[test]
fn unavailable_gap_and_invalid_snapshot_are_atomic() {
    assert!(Desktop::listed_native(items(1), native(vec![], true, false)).is_err());
    let mut bad = native(vec![None], true, false);
    bad.step.x = 0;
    assert!(Desktop::listed_native(items(1), bad).is_err());
    let mut layout = native(vec![Some(point(20, 7)), None], true, false);
    let mut d = Desktop::listed_native(items(2), layout.clone()).unwrap();
    assert!(matches!(
        d.reflow(vec![screen("main", 0, 0, 110, 100, 144, 2)]),
        Err(ReflowError::Capacity {
            needed: 2,
            available: 1
        })
    ));
    d.reflow(vec![panel(2)]).unwrap();
    exact(&d, 0, point(20, 7));
    layout.points[1] = Some(point(i32::MAX, 10));
    let mut d = Desktop::listed_native(items(2), layout).unwrap();
    assert!(matches!(
        d.reflow(vec![panel(2)]),
        Err(ReflowError::Invalid(_))
    ));
}

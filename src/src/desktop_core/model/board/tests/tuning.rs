use super::*;

const LAYOUTS: [(Layout, Edge); 4] = [
    (Layout::Grid, Edge::Free),
    (Layout::List, Edge::Free),
    (Layout::Dock, Edge::Bottom),
    (Layout::Dock, Edge::Right),
];

#[test]
fn explicit_hover_and_scroll_run_even_with_instant_structure() {
    for (layout, edge) in LAYOUTS {
        let (mut b, id, rows) = populated(layout, edge, 80, true);
        let mut ws = b.workspace().clone();
        let s = &mut ws.panel_mut(id).unwrap().style;
        s.duration_ms = 0;
        s.hover_ms = 2000;
        s.scroll_ms = 2000;
        s.wheel_distance = 400;
        s.zoom = 50;
        b.replace(ws, &rows);
        assert!(!b.animating());
        let rest = b.slot(0).unwrap().icon;
        let p = center(rest);
        b.move_to(p);
        assert_eq!(b.slot(0).unwrap().icon, rest);
        b.tick(Duration::from_secs(1));
        let partial = w(b.slot(0).unwrap().icon);
        assert!((w(rest) + 1..w(rest) * 3 / 2).contains(&partial));
        b.tick(Duration::from_secs(1));
        assert_eq!(w(b.slot(0).unwrap().icon), w(rest) * 3 / 2);
        assert!(!b.animating());
        assert!(b.wheel(p, -1));
        b.tick(Duration::from_secs(1));
        // A 400 DIP detent at 150%, halfway through the cubic ease-out.
        assert_eq!(frame(&b, id).track.position, 600 * 120 * 7 / 8);
        b.tick(Duration::from_secs(1));
        assert_eq!(frame(&b, id).track.position, 600 * 120);
        assert!(!b.animating());
    }
}

#[test]
fn zero_overrides_do_not_poll_and_edge_speed_is_rows_per_second() {
    let (mut b, id, rows) = populated(Layout::Dock, Edge::Bottom, 80, false);
    let mut ws = b.workspace().clone();
    let s = &mut ws.panel_mut(id).unwrap().style;
    s.duration_ms = 3000;
    s.hover_ms = 0;
    s.scroll_ms = 0;
    s.edge_speed = 0;
    s.wheel_distance = 1;
    b.replace(ws.clone(), &rows);
    b.set_motion(true);
    let rest = b.slot(1).unwrap().icon;
    let p = center(rest);
    b.move_to(p);
    assert!(w(b.slot(1).unwrap().icon) > w(rest));
    assert!(!b.animating());
    assert!(b.wheel(p, 1)); // already at the start
    assert!(!b.animating());
    assert!(b.wheel(p, -1));
    assert_eq!(frame(&b, id).track.position, 2 * 120);
    assert_eq!(b.frame_delay(), Some(Duration::from_millis(130)));
    b.tick(Duration::from_secs(1));
    assert!(!b.animating());

    let r = frame(&b, id).content;
    let point = Point {
        x: r.right - 5,
        y: center(r).y,
    };
    b.set_motion(false);
    b.drop_feedback(Some(point));
    assert!(!b.animating());
    ws.panel_mut(id).unwrap().style.edge_speed = 40;
    b.replace(ws, &rows);
    b.drop_feedback(Some(point));
    b.tick(Duration::from_millis(100));
    let track = frame(&b, id).track;
    assert_eq!(track.position, i64::from(2 + track.step * 4) * 120);
    b.cancel();
    assert!(!b.animating());
}

#[test]
fn dock_spread_and_lift_override_the_theme_in_dips() {
    let (mut b, id, rows) = populated(Layout::Dock, Edge::Bottom, 8, false);
    let mut ws = b.workspace().clone();
    let rest = b.slot(1).unwrap().icon;
    let neighbour = b.slot(2).unwrap().icon;
    for (radius, lift) in [(1, 0), (400, 120)] {
        b.leave();
        let s = &mut ws.panel_mut(id).unwrap().style;
        s.lens_radius = radius;
        s.lens_lift = lift;
        b.replace(ws.clone(), &rows);
        let p = center(rest);
        b.move_to(p);
        assert_eq!(b.hit(p).unwrap().part, Part::Item(1));
        assert_eq!(rest.bottom - b.slot(1).unwrap().icon.bottom, lift * 3 / 2);
        assert_eq!(b.slot(2).unwrap().icon == neighbour, radius == 1);
        let target = b.target(1).unwrap();
        assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(1));
    }
}

#[test]
fn equal_rounded_lenses_follow_the_nearest_resting_icon() {
    for (edge, hover_ms) in [(Edge::Bottom, 0), (Edge::Bottom, 180), (Edge::Left, 180)] {
        let (mut b, id, rows) = populated(Layout::Dock, edge, 2, false);
        b.reflow(&screens()[1..]);
        let mut ws = b.workspace().clone();
        let s = &mut ws.panel_mut(id).unwrap().style;
        s.zoom = 200;
        s.gap = 0;
        s.icon_size = 16;
        s.lens_radius = 400;
        s.lens_lift = 0;
        s.hover_ms = hover_ms;
        b.replace(ws, &rows);
        b.set_motion(true);
        let rest = [0, 1].map(|i| center(b.slot(i).unwrap().icon));
        for index in [0, 1, 0] {
            let p = rest[index];
            b.move_to(p);
            b.tick(Duration::from_millis(45));
            assert_eq!(b.hit(p).unwrap().part, Part::Item(index));
            b.tick(Duration::from_millis(135));
            assert_eq!(b.hit(p).unwrap().part, Part::Item(index));
            for i in [0, 1] {
                assert_eq!(w(b.slot(i).unwrap().icon), 48);
                let target = b.target(i).unwrap();
                assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(i));
            }
        }
    }
}

#[test]
fn oversized_gaps_keep_real_drop_positions_throughout_a_scroll() {
    for (layout, edge) in LAYOUTS {
        let (mut b, id, rows) = populated(layout, edge, 5, false);
        b.reflow(&screens()[1..]);
        let mut ws = b.workspace().clone();
        let panel = ws.panel_mut(id).unwrap();
        panel.placement.width = 150;
        panel.placement.height = 108;
        let s = &mut panel.style;
        s.labels = false;
        s.zoom = 0;
        s.gap = 128;
        s.icon_size = 16;
        s.scroll_ms = 0;
        b.replace(ws, &rows);
        let p = center(frame(&b, id).content);
        for _ in 0..24 {
            b.wheel_delta(p, -30);
            let f = frame(&b, id);
            assert!(
                f.slots.iter().any(|slot| b.target(slot.id).is_some()),
                "{layout:?} {edge:?}"
            );
            assert_ne!(b.drop_target(p).unwrap().at, usize::MAX);
        }
    }
}

#[test]
fn vertical_lens_respects_a_monitor_clipped_caption_lane() {
    let (mut b, id, rows) = populated(Layout::Dock, Edge::Left, 2, false);
    let mut m = screens()[0].clone();
    m.dpi = 96;
    m.work = rect(0, 0, 960, 384);
    b.reflow(&[m]);
    let mut ws = b.workspace().clone();
    let s = &mut ws.panel_mut(id).unwrap().style;
    s.icon_size = 192;
    s.zoom = 200;
    s.labels = true;
    s.hover_labels = false;
    s.gap = 0;
    s.lens_radius = 400;
    s.lens_lift = 0;
    s.wheel_distance = 344;
    s.scroll_ms = 0;
    b.replace(ws, &rows);
    b.wheel(center(frame(&b, id).content), -1);
    b.leave();
    let name = b.slot(0).unwrap().label.unwrap();
    b.move_to(center(name));
    assert!(!b.slot(1).unwrap().icon.overlaps(name));
    assert_eq!(b.hit(center(name)).unwrap().part, Part::Item(0));
}

#[test]
fn maximum_size_on_a_small_monitor_keeps_first_and_last_items_reachable() {
    for (layout, edge) in LAYOUTS {
        let (mut b, id, rows) = populated(layout, edge, 20, false);
        let mut ws = b.workspace().clone();
        let s = &mut ws.panel_mut(id).unwrap().style;
        s.icon_size = 192;
        s.font_size = 48;
        s.zoom = 200;
        s.labels = true;
        s.hover_labels = false;
        s.gap = 128;
        s.header = Header::Classic;
        s.header_height = 128;
        s.radius = 128;
        s.border = 12;
        b.replace(ws, &rows);
        let mut m = screens()[0].clone();
        m.dpi = 192;
        b.reflow(&[m]);
        for index in [0, 19] {
            if index > 0 {
                let p = center(frame(&b, id).content);
                assert!(b.wheel(p, i32::MIN));
                b.leave();
            }
            let slot = *b.slot(index).unwrap();
            assert_eq!(slot.image_size, 1024);
            assert_eq!(
                slot.bounds.intersection(frame(&b, id).content),
                Some(slot.bounds)
            );
            b.move_to(center(slot.icon));
            let hot = b.slot(index).unwrap();
            assert!(!hot.icon.overlaps(hot.label.unwrap()));
            assert_eq!(slot.image_size, hot.image_size);
            let target = b.target(index).unwrap();
            assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(index));
        }
    }
}

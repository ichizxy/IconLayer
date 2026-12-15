use super::*;

#[test]
fn page_reversal_keeps_pixels_but_not_old_hit_targets() {
    let (mut b, id, rows) = populated(Layout::Grid, Edge::Free, 6, false);
    let mut ws = b.workspace().clone();
    let first = ws.panel(id).unwrap().active;
    let next = ws.add_tab(id, "第二页").unwrap();
    ws.move_items(&rows, &[3, 4, 5], Some(next), 0).unwrap();
    ws.activate(first).unwrap();
    b.replace(ws, &rows);
    b.set_motion(true);
    let old = frame(&b, id).clone();
    let point = center(old.slots[0].icon);
    b.cycle(id, 1);
    let switched = frame(&b, id);
    assert_eq!(switched.paint.slots, old.slots);
    assert!(switched.slots.iter().all(|s| s.alpha == 0));
    assert!(!b.visible(0) && !b.visible(3));
    assert_eq!(b.hit(point).unwrap().part, Part::Body);
    assert_eq!(b.drop_target(point).unwrap().tab, next);
    b.tick(Duration::from_millis(38));
    let midway = frame(&b, id).clone();
    assert!(midway.slots[0].alpha > 0 && midway.paint.slots[0].alpha > 0);
    b.cycle(id, -1);
    let back = frame(&b, id);
    assert_eq!(back.paint.slots, midway.slots);
    assert_eq!(back.slots, midway.paint.slots);
    assert_eq!(back.indicator, midway.indicator);
    for _ in 0..20 {
        b.tick(Duration::from_millis(7));
        b.cycle(id, 1);
        let f = frame(&b, id);
        assert!(f.paint.slots.len() <= old.slots.len());
        assert!(f.paint.slots.iter().all(|s| b.slot(s.id).is_none()));
        assert!(f.slots[0].alpha.max(f.paint.slots[0].alpha) >= 128);
    }
    b.tick(Duration::from_millis(200));
    assert_eq!(frame(&b, id), &old);
    assert!(!b.animating());
}

#[test]
fn folding_projects_only_the_live_rail_and_complete_labels() {
    for layout in [Layout::Grid, Layout::List] {
        for dpi in [96, 120, 144, 192] {
            let (mut board, id, rows) = populated(layout, Edge::Free, 12, false);
            let mut monitor = screens()[0].clone();
            monitor.dpi = dpi;
            board.reflow(&[monitor]);
            let mut ws = board.workspace().clone();
            let active = ws.panel(id).unwrap().active;
            ws.add_tab(id, "第二页").unwrap();
            ws.activate(active).unwrap();
            board.replace(ws.clone(), &rows);
            board.set_motion(true);
            let full = frame(&board, id).clone();
            let held = center(full.tabs[0].bounds);
            ws.panel_mut(id).unwrap().collapsed = true;
            board.replace(ws.clone(), &rows);
            let first = frame(&board, id);
            assert!(first.slots.is_empty() && first.tabs.is_empty());
            assert_eq!(first.paint.slots, full.slots);
            assert_eq!(first.paint.indicator, full.indicator);
            assert_eq!(board.hit(held).unwrap().part, Part::Grip);
            board.tick(Duration::from_millis(44));
            let closing = frame(&board, id).clone();
            assert!(closing.paint.slots[0].alpha > 0);
            assert_eq!(center(closing.title.unwrap()).y, center(closing.grip).y);
            ws.panel_mut(id).unwrap().collapsed = false;
            board.replace(ws.clone(), &rows);
            let opening = frame(&board, id);
            assert_eq!(opening.bounds, closing.bounds);
            assert_eq!(opening.slots, closing.paint.slots);
            board.tick(Duration::from_millis(200));
            assert_eq!(frame(&board, id), &full);
            ws.panel_mut(id).unwrap().collapsed = true;
            board.replace(ws.clone(), &rows);
            board.tick(Duration::from_millis(200));
            ws.panel_mut(id).unwrap().collapsed = false;
            board.replace(ws, &rows);
            for _ in 0..50 {
                board.tick(Duration::from_millis(4));
                let f = frame(&board, id);
                let pill = f.indicator.or(f.paint.indicator).unwrap();
                let tab = f.tabs.first().or(f.paint.tabs.first()).unwrap();
                assert_eq!(pill, tab.bounds);
                assert_eq!(center(pill).y, center(f.grip).y);
                for s in &f.slots {
                    assert_eq!(board.visible(s.id), s.alpha >= 128);
                    if s.alpha < 128 {
                        assert!(s.label.is_none());
                        continue;
                    }
                    let label = s.label.unwrap();
                    assert!(geometry::h(label) >= geometry::px(dpi, f.style.font_size + 6));
                    assert!(label.top >= f.content.top && label.bottom <= f.content.bottom);
                    assert!(!s.icon.overlaps(label));
                }
            }
            assert_eq!(frame(&board, id), &full);
            assert!(!board.animating());
        }
    }
}

#[test]
fn lens_follows_rapid_reversals_and_finishes_on_the_configured_clock() {
    for edge in [Edge::Bottom, Edge::Right] {
        let (mut b, id, rows) = populated(Layout::Dock, edge, 14, true);
        let original = frame(&b, id).clone();
        let left = center(original.slots[0].icon);
        let right = center(original.slots[3].icon);
        b.move_to(left);
        b.tick(Duration::from_millis(90));
        let peak = w(b.slot(0).unwrap().icon);
        b.move_to(right);
        b.tick(Duration::from_millis(38));
        let midway = *b.slot(0).unwrap();
        b.move_to(left);
        assert_eq!(b.slot(0), Some(&midway));
        let mut split = b.clone();
        for _ in 0..4 {
            split.tick(Duration::from_millis(4));
        }
        b.tick(Duration::from_millis(16));
        assert_eq!(split.frames(), b.frames());
        assert!(w(b.slot(0).unwrap().icon) > w(midway.icon));
        for point in [right, left].into_iter().cycle().take(40) {
            b.move_to(point);
            b.tick(Duration::from_millis(8));
            let f = frame(&b, id);
            assert!(
                f.slots
                    .windows(2)
                    .all(|s| !s[0].bounds.overlaps(s[1].bounds))
            );
            assert!(
                f.slots
                    .iter()
                    .all(|s| w(s.icon) <= peak && w(s.icon) >= w(original.slots[0].icon))
            );
        }
        b.leave();
        b.tick(Duration::from_millis(70));
        assert_eq!(frame(&b, id), &original);
        assert!(!b.animating());
        let mut ws = b.workspace().clone();
        ws.panel_mut(id).unwrap().style.duration_ms = 0;
        b.replace(ws, &rows);
        b.move_to(left);
        assert_eq!(w(b.slot(0).unwrap().icon), peak);
        assert!(!b.animating());
    }
}

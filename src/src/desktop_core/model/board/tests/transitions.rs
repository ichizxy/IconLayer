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
                    let source = full.slots.iter().find(|a| a.id == s.id).unwrap();
                    assert!(label.top >= f.content.top);
                    if source.bounds.bottom <= full.content.bottom {
                        assert!(label.bottom <= f.content.bottom);
                    } else {
                        assert!(s.icon.overlaps(f.content));
                        let target = board.target(s.id).unwrap();
                        assert!(target.bounds.bottom <= f.content.bottom);
                    }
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

#[test]
fn targets_follow_the_painted_viewport_not_the_unclipped_cell() {
    let (mut b, _, _) = populated(Layout::Grid, Edge::Free, 1, false);
    let slot = b.frames[0].slots[0];
    let centre = slot.icon.middle();
    let original = b.frames[0].content;
    b.frames[0].content.left = centre.x + 1;
    let target = b.target(slot.id).unwrap();
    assert_eq!(target.bounds.left, centre.x + 1);
    assert!(target.bounds.contains(target.anchor));
    assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(slot.id));
    assert_eq!(b.hit(centre).unwrap().part, Part::Body);
    b.frames[0].content.left = slot.bounds.right.max(slot.icon.right);
    assert!(b.target(slot.id).is_none() && !b.visible(slot.id));
    b.frames[0].content = original;
    b.frames[0].slots[0].alpha = 127;
    assert!(b.target(slot.id).is_none());
    assert_eq!(b.hit(centre).unwrap().part, Part::Body);
    b.frames[0].slots[0].alpha = 128;
    assert_eq!(b.target(slot.id).unwrap().anchor, centre);
    assert_eq!(b.hit(centre).unwrap().part, Part::Item(slot.id));
}

#[test]
fn anchors_and_envelopes_exclude_covering_faces_and_resize_bands() {
    let (mut b, _, _) = populated(Layout::Grid, Edge::Free, 1, false);
    let slot = b.frames[0].slots[0];
    let mut cover = b.frames[0].clone();
    cover.radius = 0;
    cover.bounds.left = slot.icon.middle().x;
    b.frames.push(cover);
    let target = b.target(slot.id).unwrap();
    assert_eq!(target.bounds.right, slot.icon.middle().x);
    assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(slot.id));
    let fold = b.frames[0].fold.unwrap();
    b.frames[1].bounds.left = fold.middle().x;
    let button = b.frames[0]
        .control_target(Part::Fold, &b.frames[1..])
        .unwrap();
    assert_eq!(button.bounds.right, fold.middle().x);
    assert_eq!(b.hit(button.anchor).unwrap().part, Part::Fold);
    b.frames[1].bounds.left = fold.left;
    assert!(
        b.frames[0]
            .control_target(Part::Fold, &b.frames[1..])
            .is_none()
    );
    b.frames.pop();

    let f = &mut b.frames[0];
    f.content.left = f.bounds.left;
    let sliver = rect(f.bounds.left, slot.icon.top, 1, 4);
    let s = &mut f.slots[0];
    s.icon = sliver;
    s.label = None;
    assert!(matches!(
        b.hit(sliver.middle()).unwrap().part,
        Part::Resize { .. }
    ));
    assert!(b.target(slot.id).is_none());
    b.frames[0].locked = true;
    assert_eq!(b.target(slot.id).unwrap().anchor, sliver.middle());
}

#[test]
fn overlapping_scroll_uses_art_then_opacity_then_paint_order() {
    let (mut b, _, _) = populated(Layout::Grid, Edge::Free, 30, true);
    let point = b.frames[0].content.middle();
    assert!(b.wheel(point, -1));
    assert!(b.animating());
    let f = &mut b.frames[0];
    let a = f.slots[0];
    let other = f.slots[1];
    f.slots.truncate(2);
    f.slots[0].alpha = 255;
    f.slots[1] = Slot {
        icon: a.icon,
        bounds: a.bounds,
        label: a.label,
        alpha: 255,
        ..other
    };
    let check = |b: &Board, winner, loser| {
        assert!(b.target(loser).is_none());
        let t = b.target(winner).unwrap();
        assert_eq!(b.hit(t.anchor).unwrap().part, Part::Item(winner));
    };
    check(&b, other.id, a.id);
    b.frames[0].slots[1].alpha = INTERACTIVE_ALPHA;
    check(&b, a.id, other.id);
    b.frames[0].slots[0].label = None;
    let caption = b.target(other.id).unwrap();
    assert_eq!(caption.bounds, a.label.unwrap());
    assert_eq!(b.hit(caption.anchor).unwrap().part, Part::Item(other.id));
}

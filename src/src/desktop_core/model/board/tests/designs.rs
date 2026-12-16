use super::*;
use geometry::h;

const SETTLE: Duration = Duration::from_secs(1);

#[test]
fn registered_motion_drives_the_actual_dock_trajectory() {
    for design in Design::ALL {
        let (mut b, id, _) = populated(Layout::Dock, Edge::Bottom, 8, true);
        b.set_design(design);
        let before = frame(&b, id);
        let duration = (before.style.duration_ms / 3) as u64;
        let time = duration / 3;
        let at = center(before.slots[0].icon);
        let motion = design.definition().panel_motion;
        b.move_to(at);
        b.tick(Duration::from_millis(time));
        let sample = frame(&b, id);
        // The heat channel follows the same spring as the moving geometry.
        let t = time as f64 / duration as f64;
        let omega = motion.lens;
        let response = |u: f64| 1. - (1. + omega * u) * (-omega * u).exp();
        let expected = response(t)
            + (1. - response(1.)) * t * t * (3. - 2. * t)
            + omega.powi(2) * (-omega).exp() * t * t * (1. - t);
        assert_eq!(sample.heat, (255. * expected).round() as u8, "{design:?}");
        assert_eq!(sample.paint.lens.is_some(), motion.magnetic, "{design:?}");
        b.tick(Duration::from_millis(duration - time));
        assert!(!b.animating());
        assert_eq!(frame(&b, id).heat, 255);
    }
}

fn folded(edge: Edge, animate: bool) -> (Board, PanelId, Vec<LayoutItem>) {
    let (mut b, id, rows) = populated(Layout::Dock, edge, 12, false);
    let mut ws = b.workspace().clone();
    ws.panel_mut(id).unwrap().collapsed = true;
    b.replace(ws, &rows);
    b.set_motion(animate);
    (b, id, rows)
}

#[test]
fn peek_reverses_into_the_same_capsule_or_live_page() {
    for edge in [Edge::Free, Edge::Left, Edge::Right, Edge::Bottom, Edge::Top] {
        let (mut b, id, _) = folded(edge, true);
        let compact = frame(&b, id).clone();
        let ws = b.workspace().clone();
        let rev = b.revision();
        let at = center(compact.grip);
        b.move_to(at);
        b.tick(Duration::from_millis(45));
        let mid = frame(&b, id).clone();
        assert!(h(mid.bounds) > h(compact.bounds));
        let leaf = mid.paint.peek[0];
        assert!((1..255).contains(&leaf.alpha));
        b.leave();
        assert_eq!(frame(&b, id).bounds, mid.bounds);
        assert_eq!(frame(&b, id).paint.slots[0], leaf);
        b.tick(Duration::from_millis(56));
        let closing = frame(&b, id).clone();
        assert!(h(closing.bounds) < h(mid.bounds));
        b.move_to(at);
        assert_eq!(frame(&b, id).bounds, closing.bounds);
        assert_eq!(frame(&b, id).paint.peek, closing.paint.slots);
        b.tick(SETTLE);
        let open = frame(&b, id).clone();
        assert!(h(open.bounds) > h(mid.bounds) && open.collapsed && open.slots.is_empty());
        assert_eq!(
            (open.grip, open.fold, open.more),
            (compact.grip, compact.fold, compact.more)
        );
        assert!(!open.content.overlaps(compact.grip));
        assert!(open.bounds.top >= 0 && open.bounds.bottom <= screens()[0].work.bottom);
        assert_eq!(open.content.bottom <= open.grip.top, edge == Edge::Bottom);
        assert!(b.frame_delay().is_none());
        for s in &open.paint.peek {
            assert!(b.slot(s.id).is_none() && !b.visible(s.id));
            assert_eq!(b.hit(center(s.icon)).unwrap().part, Part::Grip);
        }
        b.leave();
        b.tick(SETTLE);
        assert_eq!(frame(&b, id), &compact);
        b.drop_feedback(Some(at));
        b.tick(SETTLE);
        let mini = open.paint.peek[0];
        let pt = center(mini.icon);
        assert_eq!(b.hint().unwrap().bounds, open.bounds);
        assert_eq!(
            b.drop_target(pt),
            Some(Insertion {
                panel: id,
                tab: open.active,
                at: usize::MAX
            })
        );
        b.drop_feedback(None);
        b.tick(SETTLE);
        assert_eq!(frame(&b, id), &compact);
        assert_eq!(b.workspace(), &ws);
        assert_eq!(b.revision(), rev);
        b.move_to(at);
        b.tick(SETTLE);
        b.move_to(pt);
        assert!(b.down(pt));
        b.up(pt).unwrap();
        assert_eq!(b.slot(mini.id).unwrap().icon, mini.icon);
        for _ in 0..25 {
            b.tick(Duration::from_millis(9));
            let f = frame(&b, id);
            assert!(!f.content.overlaps(f.grip));
            for s in &f.slots {
                if s.interactive() {
                    assert!(f.content.contains(center(s.icon)));
                }
            }
        }
        assert!(b.visible(mini.id));
        assert_eq!(b.slot(mini.id).unwrap().image_size, mini.image_size);
        assert!(!b.animating());
    }
}

#[test]
fn design_swap_is_not_a_workspace_edit_or_a_file_hit() {
    let (mut b, id, rows) = folded(Edge::Bottom, false);
    let mut ws = b.workspace().clone();
    let old = ws.panel(id).unwrap().active;
    let other = ws.add_tab(id, "下一页").unwrap();
    ws.move_items(&rows, &[8, 9, 10, 11], Some(other), 0)
        .unwrap();
    ws.activate(old).unwrap();
    let p = ws.panel_mut(id).unwrap();
    p.locked = true;
    p.collapsed = true;
    b.replace(ws.clone(), &rows);
    let at = center(frame(&b, id).grip);
    let rev = b.revision();
    assert_eq!(b.design(), Design::Day);
    b.move_to(at);
    for design in Design::ALL.into_iter().skip(1).chain([Design::Day]) {
        b.set_design(design);
        let f = frame(&b, id);
        assert_eq!((b.design(), f.design), (design, design));
        assert_eq!(!f.paint.peek.is_empty(), design.panel_motion().preview);
        assert!(f.slots.is_empty() && f.locked && f.collapsed);
        assert!(!b.animating());
        assert_eq!(b.revision(), rev);
        assert_eq!(b.workspace(), &ws);
    }
    let at = center(frame(&b, id).content);
    assert!(b.wheel(at, -1));
    assert_eq!(frame(&b, id).paint.peek[0].id, 8);
    assert!(b.down(at));
    b.move_to(Point { x: at.x + 40, ..at });
    b.cancel();
    assert_eq!(
        b.workspace().panel(id).unwrap().placement,
        ws.panel(id).unwrap().placement
    );
    ws.panel_mut(id).unwrap().style.duration_ms = 0;
    b.replace(ws, &rows);
    b.set_motion(true);
    b.move_to(center(frame(&b, id).grip));
    assert!(frame(&b, id).paint.peek.len() >= 2);
    assert!(!b.animating());
}

#[test]
fn upward_peek_anchors_a_drag_to_the_rail_and_accepts_the_real_append() {
    let rows = items(8);
    let mut ws = Workspace::default();
    let id = add(&mut ws, 100);
    let p = ws.panel_mut(id).unwrap();
    p.collapsed = true;
    p.placement.y = 550;
    let tab = p.active;
    ws.move_items(&rows, &[0, 1, 2, 3], Some(tab), 0).unwrap();
    let mut b = Board::new(ws, &rows, &screens(), false);
    b.move_to(center(frame(&b, id).grip));
    let preview = frame(&b, id);
    assert!(preview.content.bottom <= preview.grip.top);
    let hand = center(preview.paint.peek[0].icon);
    let to = Point {
        x: hand.x + 60,
        ..hand
    };
    assert!(b.down(hand));
    b.move_to(to);
    b.up(to).unwrap();
    let p = b.workspace().panel(id).unwrap();
    assert_eq!((p.placement.x, p.placement.y), (140, 550));
    assert!(p.collapsed);
    b.drop_feedback(Some(to));
    assert_eq!(b.drop_target(to).unwrap().at, usize::MAX);
    b.drop_items(&rows, &[7], to).unwrap();
    assert_eq!(b.bindings.indices(tab), [0, 1, 2, 3, 7]);
    assert!(!frame(&b, id).collapsed && b.visible(7));
    let (mut tiny, id, _) = folded(Edge::Bottom, false);
    let mut m = screens()[0].clone();
    m.work = rect(-350, -80, 300, 70);
    tiny.reflow(&[m]);
    let compact = frame(&tiny, id).bounds;
    tiny.move_to(center(compact));
    assert_eq!(frame(&tiny, id).bounds, compact);
    assert!(frame(&tiny, id).paint.peek.is_empty());
}

#[test]
fn all_designs_keep_active_viewports_hits_and_pending_folds() {
    for layout in [Layout::Dock, Layout::List, Layout::Grid] {
        let (mut b, id, rows) = populated(layout, Edge::Free, 15, true);
        let mut ws = b.workspace().clone();
        let p = ws.panel_mut(id).unwrap();
        p.style.header = Header::None;
        p.style.auto_collapse = true;
        b.replace(ws, &rows);
        b.tick(Duration::from_millis(300));
        let original = frame(&b, id).clone();
        let delay = b.frame_delay();
        let revision = b.revision();
        for design in Design::ALL.into_iter().skip(1).chain([Design::Day]) {
            b.set_design(design);
            let f = frame(&b, id);
            assert_eq!(f.style, original.style);
            assert_eq!(f.slots, original.slots);
            assert!(f.title.is_none() && f.fold.is_none() && f.more.is_none());
            for s in &f.slots {
                let target = b.target(s.id).unwrap();
                assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(s.id));
            }
            assert_eq!(b.frame_delay(), delay);
            assert_eq!(b.revision(), revision);
        }
        b.tick(SETTLE);
        b.tick(SETTLE);
        b.move_to(center(frame(&b, id).grip));
        b.tick(SETTLE);
        assert!(!frame(&b, id).collapsed);
        assert!(frame(&b, id).paint.peek.is_empty());
    }
}

#[test]
fn frost_magnet_stops_at_outer_cells_but_blends_across_gaps() {
    for edge in [Edge::Bottom, Edge::Left] {
        for count in [1, 2] {
            let (mut b, id, rows) = populated(Layout::Dock, edge, count, false);
            let mut workspace = b.workspace().clone();
            workspace.panel_mut(id).unwrap().style.fit_content = false;
            b.replace(workspace, &rows);
            b.set_motion(true);
            b.set_design(Design::Day);
            let idle = frame(&b, id).clone();
            assert_eq!(idle.slots.len(), count);
            let r = idle.content;
            let mid = center(r);
            let ends = if edge.vertical() {
                [r.top, r.bottom - 1].map(|y| Point { y, ..mid })
            } else {
                [r.left, r.right - 1].map(|x| Point { x, ..mid })
            };
            let first = idle.slots[0];
            let last = idle.slots[count - 1];
            for (blank, slot) in ends.into_iter().zip([first, last]) {
                b.set_motion(false);
                b.move_to(blank);
                assert_eq!(b.hit(blank).unwrap().part, Part::Body);
                assert!(frame(&b, id).paint.lens.is_none());
                b.set_motion(true);
                let icon = center(slot.icon);
                b.move_to(icon);
                b.tick(SETTLE);
                assert_eq!(frame(&b, id).paint.lens.unwrap().1, 255);
                b.move_to(blank);
                b.tick(Duration::from_millis(16));
                let fading = frame(&b, id).paint.lens.unwrap();
                assert!((1..255).contains(&fading.1));
                b.move_to(icon);
                assert_eq!(frame(&b, id).paint.lens, Some(fading));
                b.tick(Duration::from_millis(16));
                let live = center(frame(&b, id).slots[slot.index].icon);
                assert_eq!(b.hit(live).unwrap().part, Part::Item(slot.id));
                assert!(!b.down(live));
                b.move_to(blank);
                b.tick(SETTLE);
                assert_eq!(b.hit(blank).unwrap().part, Part::Body);
                assert!(frame(&b, id).paint.lens.is_none());
            }
            if count == 2 {
                b.set_motion(false);
                b.move_to(mid);
                let f = frame(&b, id);
                let winner = f
                    .slots
                    .iter()
                    .filter(|s| s.icon.contains(mid))
                    .max_by_key(|s| s.priority())
                    .map_or(Part::Body, |s| Part::Item(s.id));
                assert_eq!(b.hit(mid).unwrap().part, winner);
                let (lens, alpha) = f.paint.lens.unwrap();
                assert_eq!(alpha, 255);
                assert!(!f.slots.iter().any(|s| s.bounds.contains(center(lens))));
            }
        }
    }
}

#[test]
fn frost_magnet_reverses_on_the_live_slots_and_never_becomes_a_target() {
    for design in [Design::Day, Design::Night] {
        magnetic_reversals(design);
    }
}

fn magnetic_reversals(design: Design) {
    for edge in [Edge::Bottom, Edge::Left, Edge::Top, Edge::Right, Edge::Free] {
        let (mut b, id, _) = populated(Layout::Dock, edge, 18, true);
        b.set_design(design);
        let idle = frame(&b, id).clone();
        let left = center(idle.slots.first().unwrap().icon);
        let right = b.target(idle.slots.last().unwrap().id).unwrap().anchor;
        let sample = Duration::from_micros(6944);
        b.move_to(left);
        b.tick(SETTLE);
        for point in [right, left, right, left, right] {
            let before = frame(&b, id).clone();
            b.move_to(point);
            let f = frame(&b, id);
            assert_eq!(f.paint.lens, before.paint.lens);
            assert_eq!(f.slots, before.slots);
            for _ in 0..3 {
                b.tick(sample);
                let f = frame(&b, id);
                for slot in &f.slots {
                    let target = b.target(slot.id).unwrap();
                    assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(slot.id));
                }
            }
        }
        b.leave();
        b.tick(sample);
        let fading = frame(&b, id).paint.lens.unwrap();
        assert!(fading.1 < 255);
        b.move_to(left);
        assert_eq!(frame(&b, id).paint.lens, Some(fading));
        b.set_motion(false);
        assert_eq!(frame(&b, id).paint.lens.unwrap().1, 255);
        assert!(b.wheel(left, -2));
        let f = frame(&b, id);
        let slot = f.slots[0];
        let travel = geometry::px(f.dpi, 88);
        assert_eq!(slot.index, (travel / f.track.step) as usize);
        let target = b.target(slot.id).unwrap();
        assert_eq!(b.hit(target.anchor).unwrap().part, Part::Item(slot.id));
        b.leave();
        assert!(frame(&b, id).paint.lens.is_none());
        assert!(!b.animating());
    }
}

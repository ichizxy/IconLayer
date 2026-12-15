use super::*;
use std::time::Instant;

#[test]
fn same_time_samples_are_bounded_and_a_pause_decays_the_impulse() {
    use super::super::liquid::{Release, Velocity};
    let mut ws = Workspace::default();
    let id = add(&mut ws, 0);
    let start = Instant::now();
    let from = Point::default();
    let mut velocity = Velocity::new(start);
    velocity.track(from, Point { x: 300, y: 400 }, start);
    assert!(matches!(
        velocity.release(id, 96, start),
        Some(Release::Coast(_, Point { x: 5, y: 6 }))
    ));

    let mut velocity = Velocity::new(start);
    let moved = start + Duration::from_millis(20);
    velocity.track(from, Point { x: 20, y: -10 }, moved);
    assert!(matches!(
        velocity.release(id, 96, moved),
        Some(Release::Coast(_, Point { x: 5, y: -3 }))
    ));
    assert!(matches!(
        velocity.release(id, 96, moved + Duration::from_micros(42_500)),
        Some(Release::Coast(_, Point { x: 3, y: -1 }))
    ));
    assert!(
        velocity
            .release(id, 96, moved + Duration::from_millis(85))
            .is_none()
    );
}

#[test]
fn button_up_replays_the_final_sample_but_stationary_reports_do_not_refresh_it() {
    let (mut board, id, _) = populated(Layout::Grid, Edge::Free, 5, true);
    let at = center(frame(&board, id).title.unwrap());
    let to = Point {
        x: at.x + 120,
        ..at
    };
    let down = Instant::now();
    let moved = down + Duration::from_millis(16);
    assert!(board.down_at(at, down));
    let mut coalesced = board.clone();
    coalesced.up_at(to, moved).unwrap();
    board.move_to_at(to, moved);
    let mut paused = board.clone();
    paused.move_to_at(to, moved + Duration::from_millis(80));
    paused.up_at(to, moved + Duration::from_millis(85)).unwrap();
    board.up_at(to, moved).unwrap();
    assert_eq!(board.workspace(), coalesced.workspace());
    assert_eq!(board.workspace(), paused.workspace());
    for b in [&mut board, &mut coalesced, &mut paused] {
        b.tick(Duration::from_millis(30));
    }
    assert_eq!(board.frames(), coalesced.frames());
    assert_eq!(center(frame(&paused, id).title.unwrap()), to);
    assert!(center(frame(&board, id).title.unwrap()).x > to.x);
}

#[test]
fn a_captured_page_tears_and_joins_without_second_hit_targets() {
    let mut ws = Workspace::default();
    let a = add(&mut ws, 50);
    let b = add(&mut ws, 500);
    let page = ws.add_tab(a, "影像").unwrap();
    let mut board = Board::new(ws, &[], &screens(), true);
    let start = center(frame(&board, a).tabs[1].bounds);
    assert!(board.down(start));
    let stretch = Point {
        x: start.x,
        y: start.y - 70,
    };
    board.move_to(stretch);
    let bond = board.contact().unwrap();
    assert!(bond.departing);
    assert_eq!(bond.tip, stretch);
    let far = Point {
        x: start.x,
        y: start.y + 300,
    };
    board.move_to(far);
    assert!(board.contact().is_none());
    board.move_to(stretch);
    assert!(board.contact() == Some(bond));
    board.move_to(far);
    let (_, pill) = board.hint().unwrap().ghost.unwrap();
    board.up(far).unwrap();
    let seed = board.frames().last().unwrap();
    assert_eq!(seed.bounds, pill);
    assert_eq!(seed.active, page);
    let id = seed.id;
    board.tick(Duration::from_millis(45));
    let mid = frame(&board, id).bounds;
    board.tick(Duration::from_millis(300));
    let expanded = frame(&board, id);
    assert!(w(pill) < w(mid) && w(mid) < w(expanded.bounds));
    let grip = center(expanded.title.unwrap());
    assert!(board.down(grip));
    let end = center(frame(&board, b).grip);
    board.move_to(end);
    assert!(!board.contact().unwrap().departing);
    let held = frame(&board, id).bounds;
    board.up(end).unwrap();
    let target = frame(&board, b);
    assert_eq!(target.active, page);
    assert_eq!(target.paint.transfer.unwrap().bounds, held);
    assert!(board.workspace().panel(id).is_none());
    assert_eq!(board.hit(end).unwrap().panel, b);
    board.tick(Duration::from_millis(44));
    let t = frame(&board, b).paint.transfer.unwrap();
    assert!(w(t.bounds) < w(held) && t.alpha < 255);
    // Interrupt the contraction. The retired tab must not follow a new page.
    assert!(board.cycle(b, 1));
    assert!(frame(&board, b).paint.transfer.is_none());
    board.tick(Duration::from_secs(2));
    assert!(!board.animating());
}

#[test]
fn disable_motion_or_lock_is_an_immediate_boundary_for_surface_tension() {
    for (animate, duration, locked) in [(false, 200, false), (true, 0, false), (true, 200, true)] {
        let mut ws = Workspace::default();
        let a = add(&mut ws, 25);
        let b = add(&mut ws, 520);
        for p in &mut ws.panels {
            p.style.duration_ms = duration;
        }
        ws.panel_mut(b).unwrap().locked = locked;
        let mut board = Board::new(ws, &[], &screens(), animate);
        let at = center(frame(&board, a).title.unwrap());
        let to = center(frame(&board, b).grip);
        assert!(board.down(at));
        board.move_to(to);
        assert!(board.contact().is_none());
        if locked {
            assert!(board.hint().is_none());
            board.cancel();
            assert_eq!(board.revision(), 0);
        } else {
            assert_eq!(board.hint().unwrap().kind, HintKind::Merge);
            board.up(to).unwrap();
            assert_eq!(board.frames().len(), 1);
            assert!(frame(&board, b).paint.transfer.is_none());
        }
        assert!(!board.animating());
    }
}

#[test]
fn landing_impulse_moves_grip_and_content_together_until_recaptured() {
    let (mut board, id, _) = populated(Layout::Grid, Edge::Free, 5, true);
    let at = center(frame(&board, id).title.unwrap());
    let down = Instant::now();
    let moved = down + Duration::from_millis(16);
    assert!(board.down_at(at, down));
    let to = Point {
        x: at.x + 120,
        y: at.y + 30,
    };
    board.move_to_at(to, moved);
    let lifted = frame(&board, id).clone();
    assert_eq!(center(lifted.title.unwrap()), to);
    board.up_at(to, moved).unwrap();
    let committed = board.workspace().clone();
    let mut stopped = board.clone();
    stopped.set_motion(false);
    let at_rest = frame(&stopped, id);
    assert!(!stopped.animating());
    board.tick(Duration::from_millis(30));
    let moved = frame(&board, id);
    let dx = moved.bounds.left - at_rest.bounds.left;
    assert!(dx > 0 && dx <= geometry::px(moved.dpi, 8));
    assert_eq!(moved.slots[0].icon.left - at_rest.slots[0].icon.left, dx);
    let mut recapture = board.clone();
    let p = center(moved.title.unwrap());
    assert!(recapture.down(p));
    let q = Point { x: p.x - 21, ..p };
    recapture.move_to(q);
    assert_eq!(center(frame(&recapture, id).title.unwrap()), q);
    recapture.cancel();
    assert_eq!(recapture.workspace(), &committed);
    board.tick(Duration::from_millis(78));
    assert!(frame(&board, id).bounds.left < at_rest.bounds.left);
    board.tick(Duration::from_secs(1));
    assert_eq!(frame(&board, id), at_rest);
    assert_eq!(board.workspace(), &committed);
    assert!(!board.animating());
}

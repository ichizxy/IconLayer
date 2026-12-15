use super::*;
use crate::model::ObjectKey;
use geometry::{center, rect, w};

mod designs;
mod liquid;
mod transitions;

fn items(n: usize) -> Vec<LayoutItem> {
    (0..n)
        .map(|id| LayoutItem {
            name: format!("example-{id}"),
            key: Some(ObjectKey {
                identity: id.to_le_bytes().to_vec(),
                leaf: format!("{id}").into_bytes(),
            }),
            unresolved_leaf: None,
            kind: String::new(),
            modified: None,
            size: None,
        })
        .collect()
}

fn screens() -> [Monitor; 2] {
    [
        Monitor {
            id: "main".into(),
            work: rect(0, 0, 1440, 900),
            dpi: 144,
        },
        Monitor {
            id: "left".into(),
            work: rect(-1280, -80, 1280, 1024),
            dpi: 96,
        },
    ]
}

fn placement(x: i32, y: i32) -> Placement {
    Placement {
        screen: "main".into(),
        x,
        y,
        width: 300,
        height: 240,
    }
}

fn add(workspace: &mut Workspace, x: i32) -> PanelId {
    workspace
        .create(Layout::Grid, "页", placement(x, 50))
        .unwrap()
}

fn frame(board: &Board, id: PanelId) -> &PanelFrame {
    board.frames().iter().find(|f| f.id == id).unwrap()
}

fn drag(board: &mut Board, from: Point, to: Point, kind: HintKind) {
    assert!(board.down(from));
    assert!(board.capturing());
    board.move_to(to);
    assert_eq!(board.hint().unwrap().kind, kind);
    assert_eq!(board.up(to).unwrap(), None);
    assert!(board.hint().is_none() && !board.capturing());
}

#[test]
fn drag_to_stack_then_reorder_transfer_and_detach() {
    let mut ws = Workspace::default();
    let a = add(&mut ws, 10);
    let b = add(&mut ws, 328);
    let c = add(&mut ws, 648);
    let a_tab = ws.panel(a).unwrap().active;
    let b_tab = ws.panel(b).unwrap().active;
    let mut board = Board::new(ws, &[], &screens(), false);
    let from = center(frame(&board, a).title.unwrap());
    let to = center(frame(&board, b).grip);
    drag(&mut board, from, to, HintKind::Merge);
    assert_eq!(board.frames().len(), 2);
    let f = frame(&board, b);
    assert_eq!(f.active, a_tab);
    assert_eq!(f.tabs[0].id, b_tab);
    let from = center(f.tabs[1].bounds);
    let end = f.tabs[0].bounds;
    let to = Point {
        x: end.left + 5,
        y: center(end).y,
    };
    drag(&mut board, from, to, HintKind::Reorder);
    assert_eq!(frame(&board, b).tabs[0].id, a_tab);
    let from = center(frame(&board, b).tabs[1].bounds);
    let to = center(frame(&board, c).grip);
    drag(&mut board, from, to, HintKind::Merge);
    assert_eq!(frame(&board, c).active, b_tab);
    assert_eq!(frame(&board, b).active, a_tab);
    let from = center(frame(&board, c).tabs[1].bounds);
    drag(
        &mut board,
        from,
        Point { x: -512, y: 244 },
        HintKind::Detach,
    );
    assert_eq!(board.frames().len(), 3);
    let detached = board.frames().last().unwrap();
    assert_eq!((detached.active, detached.dpi), (b_tab, 96));
    assert_eq!(
        board
            .workspace()
            .panel(detached.id)
            .unwrap()
            .placement
            .screen,
        "left"
    );
}

#[test]
fn bound_ids_tab_targets_reorder_uncollect_rebind() {
    let mut ws = Workspace::default();
    let a = add(&mut ws, 50);
    let tab1 = ws.panel(a).unwrap().active;
    let tab2 = ws.add_tab(a, "二").unwrap();
    let mut items = items(6);
    let mut board = Board::new(ws, &items, &screens(), false);
    let first = center(frame(&board, a).tabs[0].bounds);
    board.drop_feedback(Some(first));
    assert_eq!(board.drop_target(first).unwrap().tab, tab1);
    assert_eq!(board.hint().unwrap().kind, HintKind::Insert);
    board.drop_items(&items, &[3, 5, 0], first).unwrap();
    let p = board.slot(3).unwrap().icon;
    let before = Point {
        x: p.left,
        y: center(p).y,
    };
    assert_eq!(board.hit(before).unwrap().part, Part::Item(3));
    assert!(!board.down(before));
    board.drop_items(&items, &[0], before).unwrap();
    assert_eq!(board.bindings.indices(tab1), [0, 3, 5]);
    let second = center(frame(&board, a).tabs[1].bounds);
    board.drop_items(&items, &[5], second).unwrap();
    assert_eq!(board.owner(3), Some(tab1));
    assert!(board.slot(3).is_none() && !board.visible(3));
    assert_eq!(board.owner(5), Some(tab2));
    assert!(board.visible(5));
    board
        .drop_items(&items, &[5], Point { x: -40, y: 63 })
        .unwrap();
    assert_eq!(board.owner(5), None);
    assert!(board.cycle(a, -1));
    items.swap(3, 4);
    board.rebind(&items);
    assert_eq!(board.owner(4), Some(tab1));
    assert_eq!(board.owner(3), None);
    assert_eq!(
        board.hit(center(board.slot(4).unwrap().icon)).unwrap().part,
        Part::Item(4)
    );
}
#[test]
fn uninterrupted_physical_grip_and_cancel_at_mixed_dpi() {
    let mut ws = Workspace::default();
    let id = add(&mut ws, 14);
    ws.panel_mut(id).unwrap().style.header = Header::None;
    assert!(!Board::default().enabled());
    let mut board = Board::new(ws, &[], &screens(), false);
    assert!(board.enabled());
    let original = frame(&board, id).clone();
    assert_eq!(original.title, None);
    let start = center(original.grip);
    assert_eq!(board.hit(start).unwrap().part, Part::Grip);
    assert!(board.down(start));
    for x in [2, 1, 0, -1, -2, -3, -4] {
        board.move_to(Point { x, y: 121 });
        let r = frame(&board, id).bounds;
        assert_eq!(
            (r.left, r.top),
            (
                original.bounds.left + x - start.x,
                original.bounds.top + 121 - start.y
            )
        );
    }
    board.cancel();
    assert_eq!(frame(&board, id), &original);
    assert_eq!(board.revision(), 0);
    assert!(board.down(start));
    let end = Point { x: -544, y: 360 };
    board.up(end).unwrap();
    let landed = frame(&board, id);
    assert_eq!(landed.dpi, 96);
    assert!(center(landed.grip).x.abs_diff(end.x) <= 1);
    assert_eq!(
        board.workspace().panel(id).unwrap().placement.screen,
        "left"
    );
    let here = landed.bounds;
    board.reflow(&screens()[..1]);
    assert_eq!(frame(&board, id).dpi, 144);
    assert_eq!(board.revision(), 1);
    board.reflow(&screens());
    assert_eq!(frame(&board, id).bounds, here);
}

#[test]
fn resize_lock_fold_and_rounded_hit() {
    let mut ws = Workspace::default();
    let id = add(&mut ws, 50);
    let mut board = Board::new(ws, &[], &screens(), false);
    let f = frame(&board, id);
    let r = f.bounds;
    assert!(
        board
            .hit(Point {
                x: r.left,
                y: r.top
            })
            .is_none()
    );
    assert!(
        board
            .hit(Point {
                x: r.right,
                y: center(r).y
            })
            .is_none()
    );
    let corner = Point {
        x: r.right - 10,
        y: r.bottom - 10,
    };
    assert_eq!(board.hit(corner).unwrap().part, Part::Resize { x: 1, y: 1 });
    board.down(corner);
    let end = Point {
        x: corner.x + 60,
        y: corner.y + 30,
    };
    board.move_to(end);
    assert_eq!(frame(&board, id).bounds.right, r.right + 60);
    board.up(end).unwrap();
    let mut edit = board.workspace().clone();
    let panel = edit.panel_mut(id).unwrap();
    assert_eq!((panel.placement.width, panel.placement.height), (340, 260));
    panel.locked = true;
    board.replace(edit, &[]);
    let locked = frame(&board, id);
    let fixed = locked.bounds;
    let grip = center(locked.grip);
    board.down(grip);
    board.up(end).unwrap();
    assert_eq!(frame(&board, id).bounds, fixed);
    let more = center(frame(&board, id).more.unwrap());
    board.down(more);
    assert_eq!(board.up(more).unwrap(), Some(Intent::More(id)));
    for folded in [true, false] {
        let p = center(frame(&board, id).fold.unwrap());
        board.down(p);
        board.up(p).unwrap();
        assert_eq!(frame(&board, id).collapsed, folded);
    }
}

fn populated(
    layout: Layout,
    edge: Edge,
    n: usize,
    animate: bool,
) -> (Board, PanelId, Vec<LayoutItem>) {
    let items = items(n);
    let mut ws = Workspace::default();
    let id = add(&mut ws, 96);
    ws.convert(id, layout).unwrap();
    let panel = ws.panel_mut(id).unwrap();
    panel.style.edge = edge;
    if edge.vertical() {
        let p = &mut panel.placement;
        std::mem::swap(&mut p.width, &mut p.height);
    }
    let tab = panel.active;
    ws.move_items(&items, &(0..n).collect::<Vec<_>>(), Some(tab), 0)
        .unwrap();
    (Board::new(ws, &items, &screens(), animate), id, items)
}

#[test]
fn box_zoom_uses_the_full_range_without_reflowing_or_moving_text() {
    for (layout, capacity) in [(Layout::Grid, 6), (Layout::List, 3)] {
        let (mut board, panel, rows) = populated(layout, Edge::Free, 17, false);
        board.reflow(&screens()[1..]); // 96 dpi, negative screen coordinates
        let mut ws = board.workspace().clone();
        for zoom in 0..=80 {
            board.leave();
            ws.panel_mut(panel).unwrap().style.zoom = zoom;
            board.replace(ws.clone(), &rows);
            let rest = frame(&board, panel).clone();
            if zoom <= 8 {
                assert_eq!(rest.slots.len(), capacity);
            }
            for target in &rest.slots {
                let p = center(target.icon);
                board.move_to(p);
                assert_eq!(board.hit(p).unwrap().part, Part::Item(target.id));
                assert!(!board.down(p));
                let f = frame(&board, panel);
                assert_eq!((f.bounds, f.scroll), (rest.bounds, rest.scroll));
                assert_eq!(f.slots.len(), rest.slots.len());
                for (a, b) in rest.slots.iter().zip(&f.slots) {
                    assert_eq!((a.id, a.bounds, a.label), (b.id, b.bounds, b.label));
                    if a.id != target.id {
                        assert_eq!(a, b);
                        continue;
                    }
                    assert_eq!(
                        w(b.icon),
                        (40.0 * (1.0 + f64::from(zoom) / 100.)).round() as i32
                    );
                    assert_eq!(center(b.icon), p);
                    assert!(!b.icon.overlaps(b.label.unwrap()));
                    assert!(
                        !f.slots
                            .iter()
                            .any(|s| s.id != b.id && s.bounds.overlaps(b.icon))
                    );
                }
            }
        }
    }
}

#[test]
fn maximum_zoom_survives_minimum_resize_and_last_row_at_high_dpi() {
    for layout in [Layout::Grid, Layout::List] {
        let (mut board, panel, rows) = populated(layout, Edge::Free, 17, false);
        let mut ws = board.workspace().clone();
        for (size, labels, font, gap) in [(16, true, 24, 0), (96, true, 24, 32), (96, false, 9, 0)]
        {
            let p = ws.panel_mut(panel).unwrap();
            p.style.icon_size = size;
            p.style.font_size = font;
            p.style.labels = labels;
            p.style.gap = gap;
            p.style.zoom = 80;
            p.style.header = Header::None;
            p.style.radius = 48;
            board.replace(ws.clone(), &rows);
            let r = frame(&board, panel).bounds;
            let handle = Point {
                x: r.right - 22,
                y: r.bottom - 22,
            };
            assert_eq!(board.hit(handle).unwrap().part, Part::Resize { x: 1, y: 1 });
            assert!(board.down(handle));
            board
                .up(Point {
                    x: r.left,
                    y: r.top,
                })
                .unwrap();
            let p = center(frame(&board, panel).content);
            assert!(board.wheel(p, i32::MIN));
            board.leave();
            let end = *board.slot(16).unwrap();
            board.move_to(center(end.icon));
            let hot = board.slot(16).unwrap();
            assert_eq!(w(hot.icon), (w(end.icon) * 180 + 50) / 100);
            assert_eq!(hot.label.is_some(), labels);
            assert!(!hot.label.is_some_and(|r| r.overlaps(hot.icon)));
            for x in [hot.icon.left, hot.icon.right - 1] {
                for y in [hot.icon.top, hot.icon.bottom - 1] {
                    assert_eq!(board.hit(Point { x, y }).unwrap().part, Part::Item(16));
                }
            }
            assert!(board.wheel(p, i32::MAX));
            assert!(board.visible(0));
            board.reflow(&screens()[1..]);
            let pos = center(board.slot(0).unwrap().icon);
            board.move_to(pos);
            assert_eq!(w(board.slot(0).unwrap().icon), (size * 180 + 50) / 100);
            assert_eq!(board.hit(pos).unwrap().part, Part::Item(0));
            board.reflow(&screens());
        }
    }
}

#[test]
fn box_zoom_reverses_from_current_pixels_and_keeps_the_drag_target() {
    for layout in [Layout::Grid, Layout::List] {
        let (mut board, panel, rows) = populated(layout, Edge::Free, 12, false);
        let mut ws = board.workspace().clone();
        ws.panel_mut(panel).unwrap().style.zoom = 80;
        board.replace(ws, &rows);
        board.set_motion(true);
        let start = *board.slot(0).unwrap();
        let p = center(start.icon);
        let insert = board.drop_target(p);
        board.move_to(p);
        assert_eq!(board.slot(0), Some(&start));
        board.tick(Duration::from_millis(24));
        let halfway = *board.slot(0).unwrap();
        assert!((61..108).contains(&w(halfway.icon)));
        board.leave();
        assert_eq!(board.slot(0), Some(&halfway));
        board.tick(Duration::from_millis(20));
        assert!(w(board.slot(0).unwrap().icon) < w(halfway.icon));
        board.move_to(p);
        board.tick(Duration::from_millis(120));
        assert_eq!(w(board.slot(0).unwrap().icon), 108);
        assert_eq!(board.drop_target(p), insert);
        board.drop_feedback(Some(p));
        board.tick(Duration::from_millis(120));
        assert_eq!(board.slot(0), Some(&start));
        assert_eq!(board.drop_target(p), insert);
        assert!(!board.animating());
    }
}

#[test]
fn saturated_wheel_and_last_partial_row_never_lose_an_item() {
    for (layout, edge) in [
        (Layout::Grid, Edge::Free),
        (Layout::List, Edge::Free),
        (Layout::Dock, Edge::Bottom),
        (Layout::Dock, Edge::Left),
        (Layout::Dock, Edge::Right),
        (Layout::Dock, Edge::Top),
    ] {
        let (mut board, id, _) = populated(layout, edge, 137, false);
        let p = center(frame(&board, id).content);
        let mut seen = [false; 137];
        for _ in 0..140 {
            let f = frame(&board, id);
            assert!(f.scroll.is_some());
            for s in &f.slots {
                seen[s.id] = true;
                assert_eq!(board.hit(center(s.icon)).unwrap().part, Part::Item(s.id));
                assert!(board.visible(s.id));
                assert!(f.bounds.contains(center(s.icon)));
            }
            if seen[136] {
                break;
            }
            assert!(board.wheel(p, -1));
        }
        assert!(seen.into_iter().all(|v| v));
        assert!(!board.visible(0));
        assert!(board.wheel(p, i32::MAX));
        assert!(board.visible(0));
        assert!(board.wheel(p, i32::MIN));
        assert!(board.visible(136));
        assert_eq!(board.revision(), 0);
    }
}

#[test]
fn dock_lens_uses_rest_centers_and_real_time() {
    for edge in [Edge::Bottom, Edge::Left] {
        let (mut a, id, _) = populated(Layout::Dock, edge, 10, true);
        let start = *a.slot(2).unwrap();
        let p = center(start.icon);
        a.move_to(p);
        assert!(a.animating());
        let mut b = a.clone();
        for _ in 0..5 {
            a.tick(Duration::from_millis(16));
        }
        b.tick(Duration::from_millis(80));
        assert_eq!(a.frames(), b.frames());
        assert!(w(a.slot(2).unwrap().icon) > w(a.slot(1).unwrap().icon));
        assert!(w(a.slot(1).unwrap().icon) > w(start.icon));
        let before = a.slot(2).unwrap().icon;
        a.leave();
        assert_eq!(a.slot(2).unwrap().icon, before);
        a.tick(Duration::from_secs(1));
        assert!(!a.animating());
        assert_eq!(a.slot(2).unwrap(), &start);
        assert!(!a.tick(Duration::MAX));
        let base = frame(&a, id).bounds;
        a.set_motion(false);
        a.move_to(p);
        assert!(!a.animating());
        let settled = frame(&a, id).clone();
        assert_ne!(base, settled.bounds);
        assert!(
            settled
                .slots
                .windows(2)
                .all(|pair| !pair[0].bounds.overlaps(pair[1].bounds))
        );
        for _ in 0..5 {
            a.move_to(Point { x: p.x + 1, y: p.y });
            a.move_to(p);
        }
        assert_eq!(&settled, frame(&a, id));
    }
}

#[test]
fn automatic_fold_and_occlusion_are_not_workspace_mutations() {
    let (mut board, id, items) = populated(Layout::Grid, Edge::Free, 3, true);
    let mut ws = board.workspace().clone();
    let panel = ws.panel_mut(id).unwrap();
    panel.style.auto_collapse = true;
    board.replace(ws, &items);
    let revision = board.revision();
    board.tick(Duration::from_millis(600));
    assert!(!frame(&board, id).collapsed);
    board.tick(Duration::from_millis(50));
    assert!(frame(&board, id).collapsed);
    assert!(!board.visible(0));
    board.tick(Duration::from_millis(220));
    let folded = frame(&board, id).bounds;
    assert!(!board.animating());
    board.move_to(center(folded));
    board.tick(Duration::from_millis(35));
    assert!(w(frame(&board, id).bounds) > w(folded));
    board.tick(Duration::from_secs(1));
    assert!(board.visible(0));
    assert_eq!(board.revision(), revision);
    let mut ws = board.workspace().clone();
    let other = add(&mut ws, 96);
    board.replace(ws, &items);
    board.tick(Duration::from_millis(240));
    let p = center(board.slot(0).unwrap().icon);
    assert!(!board.visible(0));
    assert_eq!(board.hit(p).unwrap().panel, other);
}

#[test]
fn dock_edge_nudge_undock_and_interrupted_conversion() {
    for edge in [Edge::Bottom, Edge::Right] {
        let (mut board, id, _) = populated(Layout::Dock, edge, 10, false);
        let grip = center(frame(&board, id).grip);
        assert!(board.down(grip));
        board
            .up(Point {
                x: grip.x + 8,
                y: grip.y + 7,
            })
            .unwrap();
        assert_eq!(board.workspace().panel(id).unwrap().style.edge, edge);
        let grip = center(frame(&board, id).grip);
        assert!(board.down(grip));
        board
            .up(Point {
                x: grip.x - 232,
                y: grip.y - 220,
            })
            .unwrap();
        let moved = frame(&board, id);
        assert_eq!(moved.style.edge, Edge::Free);
        assert!(moved.horizontal());
    }

    let (mut board, id, items) = populated(Layout::Grid, Edge::Free, 36, true);
    let original = board.workspace().clone();
    let original_bounds = frame(&board, id).bounds;
    let mut converted = original.clone();
    converted.convert(id, Layout::Dock).unwrap();
    board.replace(converted, &items);
    board.tick(Duration::from_millis(60));
    let midway = frame(&board, id).bounds;
    assert_ne!(midway, original_bounds);
    board.replace(original, &items);
    assert_eq!(midway, frame(&board, id).bounds);
    for _ in 0..12 {
        board.tick(Duration::from_millis(17));
        let f = frame(&board, id);
        assert!(f.slots.iter().all(|s| f.bounds.contains(center(s.icon))));
    }
    assert_eq!(frame(&board, id).bounds, original_bounds);
    assert!(!board.animating());
}

#[test]
fn overflow_tabs_accessible_and_failed_drop_is_atomic() {
    let (mut board, id, items) = populated(Layout::List, Edge::Free, 12, false);
    let mut ws = board.workspace().clone();
    for i in 0..24 {
        ws.add_tab(id, &format!("第{i}组")).unwrap();
    }
    let first = ws.panel(id).unwrap().tabs[0].id;
    board.replace(ws, &items);
    let p = center(frame(&board, id).grip);
    assert!(board.wheel(p, -1));
    assert_eq!(frame(&board, id).active, first);
    assert!(board.visible(0));
    let old = board.workspace().clone();
    let old_revision = board.revision();
    board.drop_feedback(Some(p));
    assert!(board.drop_items(&items, &[2, usize::MAX], p).is_err());
    assert_eq!(&old, board.workspace());
    assert_eq!(old_revision, board.revision());
    assert!(board.hint().is_none());
}

#[test]
fn only_visible_rows_are_projected_during_capture() {
    use std::time::Instant;
    for n in [12, 2048] {
        let (mut board, id, _) = populated(Layout::Grid, Edge::Free, n, true);
        let p = center(frame(&board, id).grip);
        let count = frame(&board, id).slots.len();
        assert!(board.down(p));
        let mut times = Vec::with_capacity(2000);
        for i in 0..2000 {
            let now = Instant::now();
            board.move_to(Point {
                x: p.x + 20 + i % 500,
                y: p.y + 16,
            });
            board.tick(Duration::from_millis(8));
            times.push(now.elapsed().as_nanos());
            assert_eq!(frame(&board, id).slots.len(), count);
        }
        times.sort_unstable();
        println!(
            "projection only, drag + tick: members={n}, slots={count}, median={}ns p95={}ns",
            times[1000], times[1900]
        );
        board.cancel();
        assert!(!board.animating());
    }
}

#[test]
fn guard_scroll_hits_the_visible_row_throughout_entry() {
    let (mut board, panel, _) = populated(Layout::List, Edge::Free, 4, true);
    let p = center(board.slot(2).unwrap().icon);
    assert_eq!(p, Point { x: 192, y: 331 });
    assert!(board.wheel(p, -1));
    let incoming = *board.slot(3).unwrap();
    assert!(incoming.icon.contains(p));
    assert_eq!(incoming.alpha, 0);
    assert_eq!(board.hit(p).unwrap().part, Part::Item(2));
    assert!(!board.visible(3));
    let mut crossed = false;
    while board.animating() {
        board.tick(Duration::from_millis(2));
        let old = board.slot(2).unwrap();
        let new = board.slot(3).unwrap();
        if old.icon.overlaps(new.icon) {
            crossed = true;
            // Both rows are drawn here; the faint entrant cannot own the
            // opaque row. Test the shared text column as well as the image.
            let y = new.icon.top.max(old.icon.top);
            for x in [center(old.icon).x, center(old.label.unwrap()).x] {
                assert_eq!(board.hit(Point { x, y }).unwrap().part, Part::Item(2));
            }
        }
    }
    assert!(crossed);
    assert!(board.visible(3));
    assert_eq!(board.hit(p).unwrap().part, Part::Item(3));
    assert_eq!(frame(&board, panel).hot, Some(Part::Item(3)));
}

#[test]
fn guard_reopen_anchors_only_confirmed_hard_link_renames() {
    let link = |leaf: u8| {
        let mut row = items(1).remove(0);
        row.key.as_mut().unwrap().leaf = vec![leaf];
        row
    };
    let mut stored = Workspace::default();
    let panel = add(&mut stored, 10);
    let tab = stored.panel(panel).unwrap().active;
    stored
        .move_items(&[link(b'A'), link(b'B')], &[0], Some(tab), 0)
        .unwrap();
    let open = [link(b'B'), link(b'C')];
    let rescan = [link(b'D'), link(b'C')];
    assert_eq!(stored.bind(&open).owner(1), Some(tab));
    assert_eq!(stored.bind(&rescan).owner(1), None);
    for replace in [false, true] {
        let mut board = if replace {
            let mut board = Board::new(Workspace::default(), &open, &screens(), false);
            board.replace(stored.clone(), &open);
            board
        } else {
            Board::new(stored.clone(), &open, &screens(), false)
        };
        assert_eq!(board.owner(1), Some(tab));
        assert_eq!(board.owner(0), None);
        board.rebind(&rescan);
        assert_eq!(board.owner(1), Some(tab));
        assert_eq!(board.owner(0), None);
    }
    let ambiguous = Board::new(stored.clone(), &rescan, &screens(), false);
    assert_eq!(ambiguous.owner(0), None);
    assert_eq!(ambiguous.owner(1), None);
    assert_eq!(ambiguous.workspace(), &stored);
}

#[test]
fn guard_more_is_an_intent_not_a_reorder() {
    let mut ws = Workspace::default();
    let lower = add(&mut ws, 8);
    let top = add(&mut ws, 400);
    let mut board = Board::new(ws.clone(), &[], &screens(), true);
    let p = center(frame(&board, lower).more.unwrap());
    let rev = board.revision();
    assert!(board.down(p));
    assert_eq!(board.up(p).unwrap(), Some(Intent::More(lower)));
    assert!(!board.capturing());
    assert_eq!(board.workspace(), &ws);
    assert_eq!(board.revision(), rev);
    assert_eq!(board.frames().last().unwrap().id, top);
}

#[test]
fn guard_reveal_scrolls_full_dock_and_restarts_only_the_idle_timer() {
    let rows = items(7);
    for delay in [0, 340] {
        let mut ws = Workspace::default();
        let panel = ws
            .create(
                Layout::Dock,
                "Dock",
                Placement {
                    width: 395,
                    height: 108,
                    ..placement(80, 40)
                },
            )
            .unwrap();
        let dock = ws.panel_mut(panel).unwrap();
        dock.style.auto_collapse = true;
        dock.style.delay_ms = delay;
        let tab = dock.active;
        ws.move_items(&rows, &[0, 1, 2, 3, 4, 5], Some(tab), 0)
            .unwrap();
        let mut board = Board::new(ws.clone(), &rows, &screens(), true);
        board.tick(Duration::from_secs(1));
        assert!(frame(&board, panel).collapsed);
        ws.move_items(&rows, &[6], Some(tab), usize::MAX).unwrap();
        board.replace(ws.clone(), &rows);
        let rev = board.revision();
        board.reveal(panel, Some(6));
        assert!(!frame(&board, panel).collapsed);
        board.tick(Duration::from_millis(230));
        assert_eq!(frame(&board, panel).slots.len(), 6);
        assert!(board.visible(6) && !board.visible(0));
        assert_eq!(
            board.hit(center(board.slot(6).unwrap().icon)).unwrap().part,
            Part::Item(6)
        );
        board.reveal(panel, None);
        board.tick(Duration::from_millis(230));
        assert!(board.visible(6));
        board.tick(Duration::from_millis(420));
        assert!(frame(&board, panel).collapsed);
        board.tick(Duration::from_millis(220));
        assert!(!board.animating());
        assert_eq!(board.workspace(), &ws);
        assert_eq!(board.revision(), rev);
    }
}

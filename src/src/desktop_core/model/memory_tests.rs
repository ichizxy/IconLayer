use super::*;
use LayoutAction::{Auto, Grid, Redo, Reset, Size, Undo, Visible};

#[path = "native_tests.rs"]
mod native_tests;

fn row(id: u8, leaf: &str) -> LayoutItem {
    LayoutItem {
        unresolved_leaf: None,
        key: Some(ObjectKey {
            identity: vec![id],
            leaf: leaf.as_bytes().to_vec(),
        }),
        name: leaf.into(),
        kind: String::new(),
        size: Some(id.into()),
        modified: Some(id.into()),
    }
}
fn items(n: u8) -> Vec<LayoutItem> {
    (0..n).map(|id| row(id, &format!("item-{id}"))).collect()
}
fn panel(n: usize) -> Screen {
    screen("main", 0, 0, 920, 650, 144, n)
}
fn second(n: usize) -> Screen {
    screen("left", -800, -150, 780, 720, 96, n)
}
fn listed(items: Vec<LayoutItem>, screens: Vec<Screen>, record: Option<&LayoutRecord>) -> Desktop {
    let mut d = Desktop::listed(items, record.map(LayoutRecord::view).unwrap_or_default());
    d.reflow(screens).unwrap();
    if let Some(r) = record {
        d.restore(r).unwrap();
    }
    d
}
fn drag(d: &mut Desktop, id: usize, p: Point) {
    d.down(d.center(d.cells[id]), PLAIN);
    d.move_to(p);
    let preview = d
        .frames()
        .into_iter()
        .find(|f| f.ghost && f.id == id)
        .unwrap();
    assert_eq!(
        preview.icon.left + (preview.icon.right - preview.icon.left) / 2,
        p.x
    );
    assert_eq!(
        preview.icon.top + (preview.icon.bottom - preview.icon.top) / 2,
        p.y
    );
    d.up(p);
    if d.view.grid {
        assert_eq!((d.cells[id].dx, d.cells[id].dy), (0, 0));
    } else {
        assert_eq!(d.icon_frame(id).icon, preview.icon);
    }
}
fn nonoverlap(d: &Desktop) {
    let frames = d.frames();
    assert_eq!(frames.len(), d.cells.len());
    for (i, f) in frames.iter().enumerate() {
        assert!(!f.ghost);
        assert_eq!(d.hit(d.center(d.cells[f.id])), Some(f.id));
        assert!(!frames[..i].iter().any(|g| g.bounds.overlaps(f.bounds)));
        let work = d.grids[d.cells[f.id].screen].screen.work;
        assert!(
            f.bounds.left >= work.left
                && f.bounds.top >= work.top
                && f.bounds.right <= work.right
                && f.bounds.bottom <= work.bottom
        );
    }
}

#[test]
fn unplug_resize_restart_and_move_only_one_guest() {
    let mut d = listed(items(8), vec![panel(8), second(8)], None);
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    drag(&mut d, 0, Point { x: -365, y: 135 });
    let before = d.record();
    let old = [d.center(d.cells[0]), d.center(d.cells[1])];
    assert!(old.iter().all(|p| p.x < 0));
    let mut dense = screen("main", 30, 0, 300, 230, 72, 8);
    dense.physical_dpi = 192;
    d.reflow(vec![dense.clone()]).unwrap();
    nonoverlap(&d);
    assert_eq!(d.record(), before);
    assert_eq!(d.selection().collect::<Vec<_>>(), [0, 1]);
    let mut d = listed(items(8), vec![dense], Some(&before));
    assert_eq!(d.focus(), Some(0));
    assert_eq!(d.selection().count(), 0);
    assert!(!d.can_apply(Undo));
    d.reflow(vec![second(8), panel(8)]).unwrap();
    assert_eq!([d.center(d.cells[0]), d.center(d.cells[1])], old);
    d.reflow(vec![panel(8)]).unwrap();
    drag(&mut d, 1, Point { x: 747, y: 338 });
    let new_position = d.center(d.cells[1]);
    assert_eq!(new_position, Point { x: 747, y: 338 });
    let record = d.record();
    let mut back = listed(items(8), vec![second(8), panel(8)], Some(&record));
    assert_eq!(back.center(back.cells[0]), old[0]);
    assert_eq!(back.center(back.cells[1]), new_position);
    assert_eq!(back.focus(), Some(1));
    nonoverlap(&back);
    let changed = screen("left", 0, 0, 1300, 960, 144, 8);
    let right = screen("main", 1300, 50, 920, 650, 144, 8);
    back.reflow(vec![changed, right]).unwrap();
    assert_eq!(back.cells[0].screen, 0);
    assert_eq!(back.cells[1].screen, 1);
    assert_eq!(back.record(), record);
    nonoverlap(&back);
}

#[test]
fn restart_matches_exact_links_then_only_unique_renames() {
    let mut d = listed(
        vec![row(3, "left"), row(3, "right"), row(9, "same")],
        vec![panel(3)],
        None,
    );
    drag(&mut d, 0, Point { x: 518, y: 338 });
    drag(&mut d, 2, Point { x: 747, y: 38 });
    click(&mut d, 0, PLAIN);
    let r = d.record();
    let next = listed(
        vec![row(9, "renamed"), row(3, "right"), row(3, "new")],
        vec![panel(3)],
        Some(&r),
    );
    assert_eq!(next.cells, [d.cells[2], d.cells[1], d.cells[0]]);
    assert_eq!(next.focus(), Some(2));
    let next = listed(
        vec![row(3, "other"), row(3, "new"), row(10, "same")],
        vec![panel(3)],
        Some(&r),
    );
    assert_eq!(next.focus(), None);
    assert!(!next.cells.contains(&d.cells[2]));
    assert!(!next.cells.contains(&d.cells[0]));
    let single = listed(vec![row(3, "left")], vec![panel(1)], None);
    let mut renamed = single.record();
    renamed.rows[0].1.col = 6;
    let conflict = listed(
        vec![row(3, "one"), row(3, "two")],
        vec![panel(2)],
        Some(&renamed),
    );
    assert!(conflict.cells.iter().all(|c| c.col != 6));
}

#[test]
fn unreadable_leaf_holds_only_the_verified_home_never_focus_or_selection() {
    let mut original = listed(items(3), vec![panel(3)], None);
    drag(&mut original, 1, Point { x: 518, y: 338 });
    let home = original.cells[1];
    let record = original.record();
    let mut partial = items(3);
    partial[1].unresolved_leaf = Some(UnresolvedLeaf {
        parent_prefix: None,
        leaf: partial[1].key.take().unwrap().leaf,
    });
    let mut d = listed(partial.clone(), vec![panel(3)], Some(&record));
    assert_ne!(d.cells[1], home);
    assert_eq!(d.focus(), None);
    assert_eq!(d.record().rows, record.rows);
    d.reflow(vec![panel(3)]).unwrap();
    d.apply(Reset).unwrap();
    assert_eq!(d.record().rows.len(), 2);
    d.apply(Undo).unwrap();
    assert_eq!(d.record().rows, record.rows);
    drag(&mut d, 0, Point { x: 747, y: 38 });
    let moved = d.cells[0];
    click(&mut d, 1, PLAIN);
    let saved = d.record();
    assert!(saved.focus.is_none());
    for replaced in [true, false] {
        let mut rows = items(3);
        if replaced {
            rows[1] = row(55, "item-1");
        }
        let reboot = listed(rows.clone(), vec![panel(3)], Some(&saved));
        assert_eq!(reboot.cells[0], moved);
        assert_eq!(reboot.cells[1] == home, !replaced);
        assert_eq!(reboot.focus(), None);
        let mut live = listed(partial.clone(), vec![panel(3)], Some(&saved));
        click(&mut live, 1, PLAIN);
        live.replace(
            listed(rows, vec![panel(3)], None),
            &[Some(0), None, Some(2)],
        )
        .unwrap();
        assert_eq!(live.cells, reboot.cells);
        assert!(live.pending.is_empty());
        assert_eq!(live.focus(), None);
        assert!(live.selected.is_empty() && live.anchor.is_none());
        nonoverlap(&live);
    }
}

#[test]
fn generated_slots_follow_only_confirmed_survivors() {
    let mut rows = items(2);
    for (i, row) in rows.iter_mut().enumerate() {
        row.key.as_mut().unwrap().identity = format!("sample:{i}").into_bytes();
    }
    let mut d = listed(rows, vec![panel(2)], None);
    drag(&mut d, 0, Point { x: 517, y: 38 });
    let mut next = items(3);
    for item in &mut next {
        item.key = None;
    }
    d.replace(listed(next, vec![panel(3)], None), &[None, Some(0), None])
        .unwrap();
    assert_eq!(d.record().rows.len(), 1);
    assert_eq!(d.record().rows[0].0.identity, b"sample:0");
    assert_eq!(d.record().rows[0].1.col, 4);
    assert_eq!(d.focus(), Some(1));
    assert!(!d.can_apply(Undo));
}

#[test]
fn free_drag_snap_visibility_and_history_are_layout_only() {
    let mut d = listed(items(6), vec![panel(6)], None);
    let original = d.cells.clone();
    d.apply(Grid).unwrap();
    let p = Point { x: 393, y: 205 };
    drag(&mut d, 0, p);
    assert_eq!(d.center(d.cells[0]), p);
    assert_eq!(d.cells[1..], original[1..]);
    let r = d.record();
    let restored = listed(items(6), vec![panel(6)], Some(&r));
    assert_eq!(restored.cells, d.cells);
    d.apply(Grid).unwrap();
    assert_ne!(d.center(d.cells[0]), p);
    let snapped = d.cells.clone();
    d.apply(Undo).unwrap();
    assert_eq!(d.center(d.cells[0]), p);
    d.apply(Redo).unwrap();
    assert_eq!(d.cells, snapped);
    d.apply(Size(IconSize::Large)).unwrap();
    assert!(
        d.frames()
            .iter()
            .all(|f| f.icon.right - f.icon.left == 96 && f.line_px == 24)
    );
    d.apply(Visible).unwrap();
    assert!(d.frames().is_empty() && d.selection().next().is_none() && d.context_point().is_none());
    d.key(Key::All, CTRL);
    d.down(p, PLAIN);
    d.up(p);
    assert!(d.hit(p).is_none() && d.pressed().is_none() && d.in_work_area(p));
    d.apply(Visible).unwrap();
    assert_eq!(d.selection().collect::<Vec<_>>(), [0]);
    assert_eq!(d.selection_anchor(), Some(0));
    d.apply(Reset).unwrap();
    assert_eq!(d.view(), View::default());
    assert_eq!(d.cells, original);
    d.clear_history();
    assert!(d.apply(Undo).is_err() && d.apply(Redo).is_err());
}

#[test]
fn sort_and_auto_stay_on_each_monitor() {
    let mut rows = items(8);
    for (i, r) in rows.iter_mut().enumerate() {
        r.name = ["z", "a", "y", "b"][i % 4].into();
        r.kind = ["c", "b", "a", "d"][i % 4].into();
        r.size = [Some(3), None, Some(5), Some(2)][i % 4];
        r.modified = [Some(2), None, Some(3), Some(8)][i % 4];
    }
    let panels = || vec![screen("main", 0, 0, 230, 300, 144, 8), second(8)];
    let mut d = listed(rows.clone(), panels(), None);
    click(&mut d, 0, PLAIN);
    click(&mut d, 6, CTRL);
    let ordered = |d: &Desktop| {
        let mut ids: Vec<_> = (0..d.cells.len()).collect();
        ids.sort_by_key(|&id| d.cells[id]);
        ids
    };
    for (sort, expected) in [
        (Sort::Name, [1, 3, 2, 0]),
        (Sort::Type, [2, 1, 0, 3]),
        (Sort::Size, [3, 0, 2, 1]),
        (Sort::Modified, [3, 2, 0, 1]),
    ] {
        d.apply(LayoutAction::Sort(sort)).unwrap();
        assert_eq!(
            ordered(&d),
            expected
                .into_iter()
                .chain(expected.map(|v| v + 4))
                .collect::<Vec<_>>()
        );
        assert!(d.cells.iter().enumerate().all(|(i, c)| c.screen == i / 4));
        assert_eq!(d.focus(), Some(6));
        check_layout(&d, &[0, 6]).unwrap();
    }
    d.apply(Auto).unwrap();
    assert!(!d.can_apply(Grid));
    let prior = d.cells.clone();
    let rev = d.revision();
    d.down(d.center(d.cells[0]), PLAIN);
    d.up(Point { x: -520, y: 300 });
    assert_eq!(d.cells, prior);
    assert_eq!(d.revision(), rev);
    rows[0].modified = Some(10);
    let next = listed(rows, panels(), Some(&d.record()));
    d.replace(next, &(0..8).map(Some).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(ordered(&d)[0], 0);
    d.apply(Auto).unwrap();
    assert!(!d.view().auto);
    nonoverlap(&d);
}

#[test]
fn dense_manual_sort_survives_reflow_restore_and_return_to_fewer_rows() {
    let mut rows = items(8);
    rows.reverse();
    let mut dense = screen("main", 30, 0, 300, 330, 72, 8);
    dense.physical_dpi = 192;
    let sorted = |d: &Desktop| {
        assert!(!d.view().auto);
        assert_eq!(d.view().sort, Some(Sort::Name));
        let mut order = (0..8).collect::<Vec<_>>();
        order.sort_by_key(|&id| d.cells[id]);
        assert_eq!(order, [7, 6, 5, 4, 3, 2, 1, 0]);
        nonoverlap(d);
    };
    for height in [330, 480] {
        dense.work.bottom = height;
        let mut d = listed(rows.clone(), vec![panel(8)], None);
        d.reflow(vec![dense.clone()]).unwrap();
        let before = d.cells.clone();
        assert!(d.apply(LayoutAction::Sort(Sort::Name)).unwrap());
        sorted(&d);
        let packed = d.cells.clone();
        let record = d.record();
        d.reflow(vec![dense.clone()]).unwrap();
        sorted(&d);
        assert_eq!(d.cells, packed);
        d.apply(Undo).unwrap();
        assert_eq!(d.cells, before);
        d.apply(Redo).unwrap();
        assert_eq!(d.cells, packed);
        let mut restored = listed(rows.clone(), vec![dense.clone()], Some(&record));
        sorted(&restored);
        assert_eq!(restored.cells, packed);
        restored.reflow(vec![panel(8)]).unwrap();
        sorted(&restored);
        assert_eq!(restored.record(), record);
    }
}

#[test]
fn dense_manual_sort_survives_a_relist_but_does_not_follow_a_rename() {
    let mut rows = items(8);
    rows.reverse();
    let mut dense = screen("main", 30, 0, 300, 330, 72, 8);
    dense.physical_dpi = 192;
    let mut d = listed(rows.clone(), vec![dense.clone()], None);
    d.apply(LayoutAction::Sort(Sort::Name)).unwrap();
    let packed = d.cells.clone();
    let mapping = (0..rows.len()).map(Some).collect::<Vec<_>>();
    for renamed in [false, true] {
        if renamed {
            rows[0].name = "first".into();
            rows[0].key.as_mut().unwrap().leaf = b"first".to_vec();
        }
        let mut next = d.relisted(rows.clone(), &mapping).unwrap();
        next.reflow(vec![dense.clone()]).unwrap();
        d.replace(next, &mapping).unwrap();
        assert_eq!(d.cells, packed);
        assert_eq!(d.view().sort, (!renamed).then_some(Sort::Name));
    }
}

#[test]
fn dense_sort_orders_two_returning_guests_without_auto_arranging_later_changes() {
    let mut rows = items(8);
    rows.reverse();
    let dual = |n| vec![panel(n), second(n)];
    let mut d = listed(rows.clone(), dual(8), None);
    click(&mut d, 0, PLAIN);
    click(&mut d, 1, CTRL);
    drag(&mut d, 0, Point { x: -365, y: 135 });
    let original = d.cells.clone();
    assert!(original[0] < original[1] && original[0].screen == 1 && original[1].screen == 1);
    let mut dense = screen("main", 30, 0, 300, 230, 72, 8);
    dense.physical_dpi = 192;
    d.reflow(vec![dense.clone()]).unwrap();
    let unsorted = d.record();
    assert_eq!(
        listed(rows.clone(), dual(8), Some(&unsorted)).cells,
        original
    );
    d.apply(LayoutAction::Sort(Sort::Name)).unwrap();
    assert!(d.cells[1] < d.cells[0]);
    let sorted = d.record();
    let check = |d: &Desktop| {
        assert_eq!([d.cells[1], d.cells[0]], [original[0], original[1]]);
        assert!(d.cells[2..].iter().all(|cell| cell.screen == 0));
        assert_eq!(d.view().sort, Some(Sort::Name));
        nonoverlap(d);
    };
    d.reflow(dual(8)).unwrap();
    check(&d);
    let ordered = d.cells.clone();
    d.apply(Undo).unwrap();
    assert_eq!(d.cells, original);
    d.apply(Redo).unwrap();
    check(&d);
    check(&listed(rows.clone(), dual(8), Some(&sorted)));
    let mut restored = listed(rows.clone(), vec![dense], Some(&sorted));
    restored.reflow(dual(8)).unwrap();
    check(&restored);
    for rename in [true, false] {
        let mut changed = rows.clone();
        if rename {
            changed[0] = row(7, "first");
        } else {
            changed.push(row(8, "first"));
        }
        let panels = dual(changed.len());
        let next = listed(changed, panels, Some(&sorted));
        assert_eq!(next.cells[..8], ordered);
        assert_eq!(next.view().sort, None);
    }
}

#[test]
fn dense_sort_keeps_guests_and_an_explicit_drag_still_wins() {
    let mut rows = items(8);
    rows.reverse();
    let mut d = listed(rows.clone(), vec![panel(8), second(8)], None);
    drag(&mut d, 1, Point { x: -365, y: 135 });
    let guest = d.homes[1].clone();
    let mut dense = screen("main", 30, 0, 300, 330, 72, 8);
    dense.physical_dpi = 192;
    d.reflow(vec![dense.clone()]).unwrap();
    d.apply(LayoutAction::Sort(Sort::Name)).unwrap();
    assert_eq!(d.homes[1], guest);
    let record = d.record();
    let mut restored = listed(items(8), vec![dense.clone()], Some(&record));
    assert_eq!(
        restored.cells,
        d.cells.iter().rev().copied().collect::<Vec<_>>()
    );
    assert_eq!(restored.view().sort, Some(Sort::Name));
    restored.reflow(vec![second(8), panel(8)]).unwrap();
    assert_eq!(restored.homes[6], guest);
    assert_eq!(restored.cells[6].screen, 0);
    assert!(
        restored
            .cells
            .iter()
            .enumerate()
            .all(|(i, c)| i == 6 || c.screen == 1)
    );
    nonoverlap(&restored);

    let packed = d.cells.clone();
    let destination = d.center(packed[7]);
    drag(&mut d, 3, destination);
    assert_eq!(d.view().sort, None);
    assert_eq!(d.homes[1], guest);
    d.reflow(vec![dense]).unwrap();
    assert_eq!(d.cells[3], packed[7]);
    d.apply(Undo).unwrap();
    assert_eq!(d.cells, packed);
    assert_eq!(d.view().sort, Some(Sort::Name));
}

#[test]
fn dense_free_collisions_never_overlap_and_unfit_changes_are_atomic() {
    let panels = vec![
        screen("main", 0, 0, 345, 415, 144, 16),
        screen("left", -460, -50, 460, 415, 144, 16),
    ];
    let mut d = listed(items(16), panels, None);
    d.apply(Grid).unwrap();
    for n in 0..120 {
        let p = Point {
            x: (n * 127) % 796 - 456,
            y: (n * 19) % 381 - 15,
        };
        let id = n as usize % 16;
        click(&mut d, id, PLAIN);
        d.down(d.center(d.cells[id]), PLAIN);
        d.up(p);
        nonoverlap(&d);
    }
    let before = d.record();
    let old = d.frames();
    assert!(
        d.reflow(vec![screen("main", 0, 0, 130, 80, 96, 16)])
            .is_err()
    );
    assert!(!d.can_apply(Size(IconSize::Large)));
    assert!(d.apply(Size(IconSize::Large)).is_err());
    assert_eq!(d.record(), before);
    assert_eq!(d.frames(), old);
    d.apply(LayoutAction::Sort(Sort::Type)).unwrap();
    nonoverlap(&d);
}

#[test]
fn ambiguous_panel_supports_session_history_but_never_replaces_the_saved_home() {
    let mut d = listed(items(3), vec![panel(3)], None);
    click(&mut d, 0, PLAIN);
    let durable = d.record();
    let mut transient = panel(3);
    transient.id = "transient:unknown".into();
    d.reflow(vec![transient]).unwrap();
    let old = d.cells.clone();
    drag(&mut d, 0, Point { x: 691, y: 77 });
    let moved = d.cells.clone();
    assert_ne!(moved, old);
    assert_eq!(d.record(), durable);
    d.apply(Undo).unwrap();
    assert_eq!(d.cells, old);
    d.apply(Redo).unwrap();
    assert_eq!(d.cells, moved);
    d.reflow(vec![panel(3)]).unwrap();
    assert_eq!(d.cells, old);
    assert_eq!(d.record(), durable);
}

#[test]
fn manual_sort_does_not_move_other_entries_when_a_file_appears() {
    let mut d = listed(items(3), vec![panel(3)], None);
    d.apply(LayoutAction::Sort(Sort::Name)).unwrap();
    assert_eq!(d.view().sort, Some(Sort::Name));
    let old = d.cells.clone();
    let mut rows = items(3);
    rows.push(row(5, "a"));
    let mut next = Desktop::listed(rows, d.view());
    next.reflow(vec![panel(4)]).unwrap();
    d.replace(next, &[Some(0), Some(1), Some(2), None]).unwrap();
    assert_eq!(d.cells[..3], old);
    assert_eq!(d.view().sort, None);
    d.apply(Auto).unwrap();
    assert_eq!(d.cells[3], old[0]);
    let restored = listed(d.layout_items().to_vec(), vec![panel(4)], Some(&d.record()));
    assert_eq!(restored.cells, d.cells);
    assert!(!restored.can_apply(Undo));
}

#[test]
fn explicit_move_wins_an_occupied_dense_cell_across_reboot_replug_and_history() {
    for guest in [true, false] {
        let normal = vec![panel(8), second(8)];
        let mut d = listed(items(8), normal.clone(), None);
        if guest {
            drag(&mut d, 1, Point { x: -365, y: 135 });
        }
        let original = d.cells.clone();
        let mut dense = screen("main", 30, 0, 300, 230, 72, 8);
        dense.physical_dpi = 192;
        d.reflow(vec![dense.clone()]).unwrap();
        let target = d.cells[0];
        let at = Point { x: 58, y: 54 };
        assert_eq!(d.hit(at), None);
        let before = d.homes.clone();
        drag(&mut d, 1, at);
        assert_eq!(d.cells[1], target);
        assert_eq!(
            d.homes[0], before[0],
            "do not persist the emergency displacement"
        );
        assert_eq!(d.homes[2..], before[2..]);
        let saved = d.record();
        let restored = listed(items(8), vec![dense], Some(&saved));
        assert_eq!(
            restored.cells[1], target,
            "last user move beats the old owner's ID"
        );
        assert_eq!(restored.cells, d.cells);
        nonoverlap(&restored);
        d.reflow(normal.clone()).unwrap();
        assert_eq!(d.cells[1], original[0]);
        assert_eq!(d.cells[2..], original[2..]);
        nonoverlap(&d);
        d.apply(Undo).unwrap();
        assert_eq!(d.cells, original);
        d.apply(Redo).unwrap();
        assert_eq!(d.cells[1], original[0]);
        let mut reversed = items(8);
        reversed.reverse();
        let restart = listed(reversed, normal, Some(&saved));
        assert_eq!(restart.cells[6], original[0]);
        assert_eq!(restart.focus(), Some(6));
        nonoverlap(&restart);
    }
}

#[test]
fn free_positions_sharing_only_a_grid_boundary_survive_any_enumeration() {
    let mut d = listed(items(2), vec![panel(2)], None);
    d.apply(Grid).unwrap();
    let points = [Point { x: 402, y: 168 }, Point { x: 402, y: 38 }];
    for (id, p) in points.into_iter().enumerate() {
        drag(&mut d, id, p);
    }
    assert_eq!(
        d.cells.iter().map(|&c| d.center(c)).collect::<Vec<_>>(),
        points
    );
    nonoverlap(&d);
    let mut record = d.record();
    for _ in 0..2 {
        let restored = listed(items(2), vec![panel(2)], Some(&record));
        assert_eq!(restored.cells, d.cells);
        nonoverlap(&restored);
        let mut reversed = items(2);
        reversed.reverse();
        let restored = listed(reversed, vec![panel(2)], Some(&record));
        assert_eq!(restored.cells, [d.cells[1], d.cells[0]]);
        record.rows.reverse();
    }
}

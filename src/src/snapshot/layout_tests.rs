//! Real parent/file identities and on-disk records. Only the failed stamp
//! and the viewport are simulated; never read either user's desktop.
use super::*;
use crate::model::{Desktop, LayoutItem, LayoutRecord, LayoutStore, Mods, Point, Rect, Screen};
use std::path::PathBuf;

fn roots() -> (PathBuf, PathBuf, PathBuf, Source) {
    crate::check::isolate();
    let root = fixture::fresh_dir("sync-layout").unwrap();
    let a = root.join("primary");
    let b = root.join("public");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let source = Source::isolated(&a, &b, vec![]).unwrap();
    println!(
        "layout_identity_fixture=target/{}",
        root.file_name().unwrap().to_string_lossy()
    );
    (root, a, b, source)
}

fn row(source: &Source, path: &Path, readable: bool) -> LayoutItem {
    let item = Item {
        source: path.into(),
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
    };
    let stamp = stamp(&item.source).unwrap();
    source
        .bind(&item, readable.then_some(stamp))
        .layout_item(&item.name, &item.source)
}

fn listed(rows: [LayoutItem; 2]) -> Desktop {
    let mut d = Desktop::listed(rows.into(), Default::default());
    d.reflow(vec![Screen {
        id: "fixture".into(),
        work: Rect {
            left: 0,
            top: 0,
            right: 920,
            bottom: 650,
        },
        physical_dpi: 144,
        dpi: 144,
        line_px: 24,
        labels: vec![vec!["test".into()]; 2],
        checkboxes: false,
    }])
    .unwrap();
    d
}

fn placed(rows: [LayoutItem; 2]) -> Desktop {
    let mut d = listed(rows);
    for (id, dst) in HOMES.into_iter().enumerate() {
        d.down(point(&d, id), Mods::default());
        d.move_to(dst);
        d.up(dst);
        assert_eq!(point(&d, id), dst);
    }
    assert_eq!(d.focus(), Some(1));
    d
}

fn restored(rows: [LayoutItem; 2], record: &LayoutRecord) -> Desktop {
    let mut d = listed(rows);
    d.restore(record).unwrap();
    d
}

const HOMES: [Point; 2] = [Point { x: 517, y: 338 }, Point { x: 747, y: 38 }];

fn point(d: &Desktop, id: usize) -> Point {
    let r = d.frames().into_iter().find(|f| f.id == id).unwrap().icon;
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn save(root: &Path, d: &Desktop) -> LayoutRecord {
    LayoutStore::open(root)
        .unwrap()
        .0
        .save(&d.record())
        .unwrap();
    LayoutStore::open(root).unwrap().1.unwrap()
}

#[test]
fn retained_live_link_is_not_proof_of_its_siblings_rename() {
    let (root, a, _, source) = roots();
    let (x, y, z) = (a.join("x"), a.join("y"), a.join("z"));
    fs::write(&x, b"old").unwrap();
    fs::hard_link(&x, &y).unwrap();
    let item = |path: &Path| Item {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        source: path.into(),
    };
    let old = [item(&x), item(&y)];
    let before = old.each_ref().map(|i| stamp(&i.source));
    let mut desktop = placed([row(&source, &x, true), row(&source, &y, true)]);
    assert_eq!(desktop.selection().collect::<Vec<_>>(), [1]);
    fs::rename(&x, &z).unwrap();
    fs::rename(&y, root.join("withdrawn")).unwrap();
    fs::write(&x, b"replacement").unwrap();
    let items = [item(&x), item(&z)];
    let partial = Source::layout_fixture(&items, Some(0)).unwrap();
    // The live merge retains the previous x stamp while x is unreadable.
    let now = [before[0], stamp(z.as_os_str())];
    let previous = mapping_with_retained(&old, &before, &items, &now, |p| partial.disconnected(p));
    assert_eq!(previous, [Some(0), None]);
    let next = [0, 1].map(|id| {
        let i = &items[id];
        partial.bind(i, now[id]).layout_item(&i.name, &i.source)
    });
    desktop.replace(listed(next), &previous).unwrap();
    assert_eq!(desktop.focus(), None);
    assert_eq!(desktop.selection_anchor(), None);
    assert!(desktop.selection().next().is_none());
    assert_eq!(point(&desktop, 0), HOMES[0]);
    assert_ne!(point(&desktop, 1), HOMES[1]);
}

#[test]
fn pending_link_cannot_make_the_other_old_link_unique() {
    let (root, a, _, source) = roots();
    let (x, y, z) = (a.join("x"), a.join("y"), a.join("z"));
    fs::write(&x, b"old").unwrap();
    fs::hard_link(&x, &y).unwrap();
    let rows = [row(&source, &x, true), row(&source, &y, true)];
    assert_eq!(
        rows[0].key.as_ref().unwrap().identity,
        rows[1].key.as_ref().unwrap().identity
    );
    let saved = save(&root, &placed(rows));
    fs::rename(&x, &z).unwrap();
    fs::rename(&y, root.join("withdrawn")).unwrap();
    fs::write(&x, b"replacement").unwrap();
    for readable in [false, true] {
        let d = restored([row(&source, &x, readable), row(&source, &z, true)], &saved);
        println!(
            "unmatched_links readable={readable} z={:?} focus={:?}",
            point(&d, 1),
            d.focus()
        );
        assert_eq!(d.focus(), None);
        assert_eq!(d.selection_anchor(), None);
        assert!(d.selection().next().is_none());
        assert!(!HOMES.contains(&point(&d, 1)) && !HOMES.contains(&point(&d, 0)));
    }
}

#[test]
fn unreadable_leaf_does_not_block_a_unique_rename_in_another_root() {
    let (root, a, b, source) = roots();
    let (x, other, y) = (a.join("x"), b.join("x"), b.join("y"));
    fs::write(&x, b"primary").unwrap();
    fs::write(&other, b"public").unwrap();
    let saved = save(
        &root,
        &placed([row(&source, &x, true), row(&source, &other, true)]),
    );
    fs::rename(&other, &y).unwrap();
    // Without a verified parent the old leaf could belong to either root.
    let mut unknown = row(&source, &x, false);
    unknown.unresolved_leaf.as_mut().unwrap().parent_prefix = None;
    let conservative = restored([unknown, row(&source, &y, true)], &saved);
    assert_eq!(conservative.focus(), None);
    assert!(!HOMES.contains(&point(&conservative, 1)));
    let mut d = restored([row(&source, &x, false), row(&source, &y, true)], &saved);
    println!(
        "distinct_parents public_y={:?} focus={:?}",
        point(&d, 1),
        d.focus()
    );
    assert_eq!(point(&d, 1), HOMES[1]);
    assert_ne!(point(&d, 0), HOMES[0]);
    assert_eq!(d.focus(), Some(1));
    assert_eq!(d.selection_anchor(), Some(1));
    assert!(d.selection().next().is_none());
    let partial = save(&root, &d);
    let rows = [row(&source, &x, true), row(&source, &y, true)];
    let reboot = restored(rows.clone(), &partial);
    d.replace(listed(rows), &[None, Some(1)]).unwrap();
    for state in [&d, &reboot] {
        assert_eq!([point(state, 0), point(state, 1)], HOMES);
        assert_eq!(state.focus(), Some(1));
        assert!(state.selection().next().is_none());
    }
}

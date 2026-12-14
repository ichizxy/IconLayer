//! Deterministic snapshots plus real hard links made only in a new fixture.
use super::*;
use crate::{
    fixture,
    model::{LayoutItem, UnresolvedLeaf},
    snapshot::Bound,
};
use std::fs;

fn pos(screen: &str, x: i32) -> Placement {
    Placement {
        screen: screen.into(),
        x,
        y: 12,
        width: 380,
        height: 240,
    }
}

fn start() -> (Workspace, PanelId, TabId) {
    let mut ws = Workspace::default();
    let p = ws.create(Layout::Grid, "资料", pos("left", 8)).unwrap();
    let t = ws.panel(p).unwrap().active;
    (ws, p, t)
}

fn row(identity: u8, name: &str) -> LayoutItem {
    LayoutItem {
        key: Some(ObjectKey {
            identity: vec![identity],
            leaf: name.as_bytes().to_vec(),
        }),
        unresolved_leaf: None,
        name: name.into(),
        kind: String::new(),
        size: None,
        modified: None,
    }
}

#[test]
fn merge_sort_detach_transfer_and_close_keep_one_active_tab() -> AppResult<()> {
    let (mut ws, p, a) = start();
    let b = ws.add_tab(p, "笔记")?;
    ws.rename(b, "  阅读 📖  ")?;
    assert_eq!(ws.panel(p).unwrap().active_tab().name, "阅读 📖");
    let q = ws.create(Layout::List, "图片", pos("right", 70))?;
    let c = ws.panel(q).unwrap().active;
    let d = ws.add_tab(q, "素材")?;
    ws.raise(p)?;
    assert_eq!(ws.panels[1].id, p);
    ws.activate(c)?;
    ws.merge(q, p, 1)?;
    let order = |ws: &Workspace| {
        ws.panel(p)
            .unwrap()
            .tabs
            .iter()
            .map(|t| t.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&ws), [a, c, d, b]);
    assert_eq!(ws.panel(p).unwrap().active, c);
    ws.move_tab(a, p, 3)?;
    assert_eq!(order(&ws), [c, d, a, b]);
    let r = ws.detach(a, pos("middle", 45))?;
    assert_eq!(order(&ws), [c, d, b]);
    assert_eq!(ws.panel(p).unwrap().active, b);
    assert_eq!(ws.panel(r).unwrap().active, a);
    assert_eq!(ws.detach(a, pos("left", 23))?, r);
    ws.move_tab(a, p, usize::MAX)?;
    assert!(ws.panel(r).is_none());
    assert_eq!(order(&ws), [c, d, b, a]);
    ws.remove_tab(a)?;
    assert_eq!(ws.panel(p).unwrap().active, b);
    ws.remove_tab(c)?;
    ws.remove_tab(d)?;
    ws.remove_tab(b)?;
    assert!(ws.panels.is_empty());
    assert!(ws.create(Layout::Grid, "新建", pos("left", 8))? > r);
    Ok(())
}

#[test]
fn locked_and_invalid_commands_leave_the_workspace_unchanged() -> AppResult<()> {
    let (mut ws, p, a) = start();
    let q = ws.create(Layout::Dock, "应用", pos("right", 3))?;
    ws.panel_mut(p).unwrap().locked = true;
    let before = ws.clone();
    assert!(ws.place(p, pos("right", 9)).is_err());
    assert!(ws.convert(p, Layout::Dock).is_err());
    assert!(ws.move_tab(a, q, 0).is_err());
    assert!(ws.merge(q, p, 0).is_err());
    assert!(ws.merge(p, q, 0).is_err());
    assert!(ws.detach(a, pos("left", 80)).is_err());
    assert!(ws.add_tab(q, " ").is_err());
    assert!(ws.rename(a, &"字".repeat(65)).is_err());
    assert!(ws.place(q, pos("", 0)).is_err());
    assert!(ws.move_tab(a, 0, 0).is_err());
    assert_eq!(ws, before);
    let b = ws.add_tab(p, "笔记")?;
    ws.move_tab(b, p, 0)?;
    ws.activate(a)?;
    assert_eq!(ws.panel(p).unwrap().tabs[0].id, b);
    Ok(())
}

#[test]
fn switching_dock_preserves_both_presentations_across_reopen() -> AppResult<()> {
    let (mut ws, p, tab) = start();
    let q = ws.panel_mut(p).unwrap();
    q.style = Style {
        layout: Layout::List,
        material: Material::Mist,
        header: Header::Minimal,
        dark: true,
        tint: 0x192230,
        accent: 0xffffff,
        transparency: 100,
        header_height: 64,
        icon_size: 96,
        labels: false,
        font_size: 24,
        gap: 32,
        radius: 48,
        border: 4,
        zoom: 80,
        duration_ms: 600,
        auto_collapse: true,
        delay_ms: 5000,
        edge: Edge::Free,
    };
    let original = q.style;
    ws.convert(p, Layout::Dock)?;
    let side = Placement {
        width: 80,
        height: 420,
        ..pos("right", 4)
    };
    ws.place(p, side.clone())?;
    let q = ws.panel_mut(p).unwrap();
    q.style.edge = Edge::Left;
    q.style.material = Material::Solid;
    q.style.transparency = 0;
    q.style.duration_ms = 0;
    q.style.zoom = 0;
    q.collapsed = true;
    q.locked = true;
    assert!(q.style.edge.vertical());
    let dock = q.clone();
    let mut reopened = codec::decode(&codec::encode(&ws)?)?;
    assert_eq!(reopened, ws);
    reopened.panel_mut(p).unwrap().locked = false;
    reopened.convert(p, Layout::List)?;
    let panel = reopened.panel(p).unwrap();
    assert_eq!(panel.style, original);
    assert_eq!(panel.placement, pos("left", 8));
    assert_eq!(panel.active, tab);
    reopened.convert(p, Layout::Dock)?;
    let panel = reopened.panel(p).unwrap();
    assert_eq!(panel.placement, side);
    assert_eq!(panel.style, dock.style);
    assert!(panel.collapsed);
    Ok(())
}

#[test]
fn multi_select_gaps_use_visible_order_and_preserve_missing_slots() -> AppResult<()> {
    let (mut ws, p, a) = start();
    let b = ws.add_tab(p, "常用")?;
    let rows = [
        row(1, "甲"),
        row(2, "乙"),
        row(3, "丙"),
        row(4, "丁"),
        row(5, "戊"),
    ];
    assert_eq!(ws.bind(&rows), Bindings::default());
    ws.move_items(&rows, &[0, 1, 2, 3], Some(a), usize::MAX)?;
    ws.move_items(&rows, &[0, 2], Some(a), 3)?;
    assert_eq!(ws.bind(&rows).indices(a), [1, 0, 2, 3]);
    let fewer = [
        rows[0].clone(),
        rows[2].clone(),
        rows[3].clone(),
        rows[4].clone(),
    ];
    ws.move_items(&fewer, &[3], Some(a), 1)?;
    assert_eq!(ws.bind(&fewer).indices(a), [0, 3, 1, 2]);
    assert_eq!(ws.bind(&rows).indices(a), [1, 0, 4, 2, 3]);
    ws.move_items(&rows, &[4, 1], Some(b), 0)?;
    let bound = ws.bind(&rows);
    assert_eq!(bound.indices(a), [0, 2, 3]);
    assert_eq!(bound.indices(b), [4, 1]);
    assert_eq!(bound.owner(0), Some(a));
    assert_eq!(bound.owner(4), Some(b));
    assert_eq!(bound.owner(usize::MAX), None);
    ws.move_items(&rows, &[2, 4], None, 0)?;
    assert_eq!(ws.bind(&rows).indices(a), [0, 3]);
    assert_eq!(ws.bind(&rows).indices(b), [1]);
    ws.remove_tab(a)?;
    assert_eq!(ws.bind(&rows).owner(0), None);
    ws.dissolve(p)?;
    assert_eq!(ws.bind(&rows), Bindings::default());
    Ok(())
}

#[test]
fn unverified_identity_duplicates_and_replacements_never_claim_icons() -> AppResult<()> {
    let (mut ws, _, t) = start();
    let mut unknown = row(1, "a");
    unknown.unresolved_leaf = Some(UnresolvedLeaf {
        parent_prefix: None,
        leaf: unknown.key.take().unwrap().leaf,
    });
    let original = [row(1, "a"), row(2, "b")];
    ws.move_items(&original, &[0, 1], Some(t), 0)?;
    let before = ws.clone();
    let pending = [unknown.clone(), row(1, "renamed"), row(8, "b")];
    assert!(ws.refresh(&pending).indices(t).is_empty());
    assert!(ws.move_items(&pending, &[2, 0], Some(t), 0).is_err());
    assert!(ws.move_items(&pending, &[1, 1], Some(t), 0).is_err());
    let duplicate = [row(1, "a"), row(1, "a")];
    assert!(ws.bind(&duplicate).indices(t).is_empty());
    assert!(ws.move_items(&duplicate, &[0], Some(t), 0).is_err());
    assert_eq!(ws, before);
    unknown.unresolved_leaf.as_mut().unwrap().parent_prefix = Some(vec![9]);
    assert_eq!(ws.refresh(&[unknown, row(1, "renamed")]).indices(t), [1]);
    assert_eq!(ws.bind(&[row(1, "a"), row(1, "renamed")]).indices(t), [1]);
    assert_eq!(
        ws.bind(&[row(1, "x"), row(1, "y")]).indices(t),
        &[] as &[usize]
    );
    Ok(())
}

#[test]
fn real_file_hard_links_rename_rescan_and_restart() -> AppResult<()> {
    crate::check::isolate();
    let root = fixture::fresh_dir("shelf-links")?;
    let dir = Bound::directory(&root)?;
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|n| root.join(n));
    fs::write(&a, b"original").unwrap();
    fs::hard_link(&a, &b).unwrap();
    let row = |path: &std::path::Path| dir.child(path).unwrap().layout_item("", path.as_os_str());
    let (mut ws, p, t) = start();
    ws.move_items(&[row(&a), row(&b)], &[0], Some(t), 0)?;
    let mut store = Store::isolated(&root)?;
    store.save(&ws)?;
    fs::rename(&a, &c).unwrap();
    fs::write(&a, b"replacement").unwrap();
    let mut loaded = Store::isolated(&root)?.record().unwrap().clone();
    let rescanned = [row(&a), row(&b), row(&c)];
    assert_eq!(loaded.bind(&rescanned).indices(t), [2]);
    assert!(loaded.bind(&[row(&b)]).indices(t).is_empty());
    assert_eq!(loaded.refresh(&rescanned).indices(t), [2]);
    fs::rename(&b, &d).unwrap();
    let now = [row(&d), row(&c), row(&a)];
    assert!(ws.bind(&now).indices(t).is_empty());
    assert_eq!(loaded.refresh(&now).indices(t), [1]);
    store.save(&loaded)?;
    let mut reopened = Store::isolated(&root)?.record().unwrap().clone();
    assert_eq!(reopened.bind(&now).indices(t), [1]);
    let other = reopened.add_tab(p, "链接")?;
    reopened.move_items(&now, &[0], Some(other), 0)?;
    reopened.remove_tab(t)?;
    assert!(reopened.bind(&[row(&c)]).indices(other).is_empty());
    reopened.dissolve(p)?;
    assert_eq!(reopened.bind(&now), Bindings::default());
    assert!(reopened.peers.is_empty());
    assert_eq!(fs::read(&c).unwrap(), b"original");
    assert_eq!(fs::read(&d).unwrap(), b"original");
    assert_eq!(fs::read(&a).unwrap(), b"replacement");
    Ok(())
}

#[test]
fn store_distinguishes_first_run_cancel_empty_and_conflict() -> AppResult<()> {
    crate::check::isolate();
    let root = fixture::fresh_dir("shelf-commit")?;
    assert!(Store::daily().is_err());
    assert!(Store::isolated(&fixture::target()?).is_err());
    let mut writer = Store::isolated(&root)?;
    let mut other = Store::isolated(&root)?;
    let dir = root.join("IconLayer");
    assert!(writer.record().is_none() && !dir.exists());
    let (mut ws, p, t) = start();
    writer.save(&ws)?;
    let prefs = dir.join("settings.txt");
    let layout = dir.join("layout-a.bin");
    fs::write(&prefs, b"settings fixture").unwrap();
    fs::write(&layout, b"layout fixture").unwrap();
    let mut cancelled = ws.clone();
    cancelled.rename(t, "草稿")?;
    drop(cancelled);
    assert_eq!(Store::isolated(&root)?.record(), Some(&ws));
    assert!(other.save(&Workspace::default()).is_err());
    assert!(other.record().is_none());
    let mut second = Store::isolated(&root)?;
    ws.dissolve(p)?;
    writer.save(&ws)?;
    assert!(second.save(&Workspace::default()).is_err());
    let empty = Store::isolated(&root)?;
    assert!(empty.record().is_some_and(|w| w.panels.is_empty()));
    assert_eq!(fs::read(&prefs).unwrap(), b"settings fixture");
    assert_eq!(fs::read(&layout).unwrap(), b"layout fixture");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
    Ok(())
}

#[test]
fn busy_writer_corruption_unknown_schema_and_invalid_edits_do_not_overwrite() -> AppResult<()> {
    crate::check::isolate();
    let root = fixture::fresh_dir("shelf-failure")?;
    let mut writer = Store::isolated(&root)?;
    let (mut ws, p, t) = start();
    writer.save(&ws)?;
    let dir = root.join("IconLayer");
    let path = dir.join("shelf.bin");
    let lock = dir.join("shelf.lock");
    let original = fs::read(&path).unwrap();
    let mut invalid = ws.clone();
    invalid.panel_mut(p).unwrap().active = p;
    assert!(writer.save(&invalid).is_err());
    invalid = ws.clone();
    invalid.panel_mut(p).unwrap().style.transparency = 101;
    assert!(writer.save(&invalid).is_err());
    assert_eq!(writer.record(), Some(&ws));
    ws.rename(t, "待保存")?;
    fs::write(&lock, b"another writer").unwrap();
    assert!(writer.save(&ws).is_err());
    assert_eq!(fs::read(&lock).unwrap(), b"another writer");
    fs::remove_file(&lock).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original);
    let mut future = original.clone();
    let version = future.iter().position(|b| *b == b'1').unwrap();
    future[version] = b'2';
    let payload = future.len() - 4;
    let crc = crc32fast::hash(&future[..payload]);
    future[payload..].copy_from_slice(&crc.to_le_bytes());
    let mut damaged = original.clone();
    damaged[20] ^= 1;
    for bad in [future, damaged, original[..10].to_vec()] {
        fs::write(&path, &bad).unwrap();
        assert!(Store::isolated(&root).is_err());
        assert!(writer.save(&ws).is_err());
        assert_eq!(fs::read(&path).unwrap(), bad);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
    Ok(())
}

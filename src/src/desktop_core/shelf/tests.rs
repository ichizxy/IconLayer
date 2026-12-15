use super::*;
use crate::model::{LayoutItem, UnresolvedLeaf};

mod edit_fields;
mod execution;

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
fn dissolving_last_member_releases_hard_link_peers() -> AppResult<()> {
    let (mut ws, panel, tab) = start();
    let rows = [row(1, "first"), row(1, "second")];
    ws.move_items(&rows, &[0], Some(tab), 0)?;
    assert!(ws.peers.contains(rows[1].key.as_ref().unwrap()));
    ws.dissolve(panel)?;
    assert!(ws.peers.is_empty());
    Ok(())
}

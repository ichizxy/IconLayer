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
        hover_labels: false,
        hide_heading: false,
        columns: DetailColumns::ALL,
        fit_content: false,
        font_size: 24,
        gap: 32,
        radius: 48,
        border: 4,
        zoom: 80,
        duration_ms: 600,
        auto_collapse: true,
        delay_ms: 5000,
        lens_radius: 400,
        lens_lift: 120,
        wheel_distance: 400,
        scroll_ms: 2000,
        edge_speed: 40,
        hover_ms: 2000,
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
    assert_eq!(q.style.scroll_ms, original.scroll_ms);
    q.style.scroll_ms = 0;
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
fn v1_and_v2_keep_both_presentations_and_initialize_tuning() -> AppResult<()> {
    // Frozen v1 record: a Grid with inline labels converted to a label-free Dock.
    let hex = concat!(
        "49636f6e4c61796572207368656c6620310a02000000000000000100000001000000000000000200000000000000000001",
        "04006c656674080000000c000000e00100005400000002020003000000fff2e900e86b32001000000024000000",
        "300000000c0000000a0000001c000000010000001c000000c80000008a020000",
        "04006c656674080000000c0000007c010000f000000000000001000100fff2e900e86b32001000000024000000",
        "280000000c0000000a000000140000000100000008000000c80000008a020000",
        "0100000002000000000000000600e8b584e696990000000000000000c067c25a",
    );
    let bytes: Vec<_> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    // V2 extends the same byte with hover-only labels and content fitting.
    let mut v2 = bytes.clone();
    v2[b"IconLayer shelf ".len()] = b'2';
    let flags = 49 + 2 + "left".len() + 16 + 5;
    v2[flags] = 2 | 4;
    let payload = v2.len() - 4;
    let crc = crc32fast::hash(&v2[..payload]);
    v2[payload..].copy_from_slice(&crc.to_le_bytes());
    for (bytes, modern) in [(bytes, false), (v2, true)] {
        let migrated = codec::decode(&bytes)?;
        let (mut expected, id, _) = start();
        expected.convert(id, Layout::Dock)?;
        let dock = expected.panel_mut(id).unwrap();
        dock.placement.width = 480;
        dock.placement.height = 84;
        dock.style.zoom = 28;
        dock.style.fit_content = modern;
        dock.style.hover_labels = modern;
        assert_eq!(migrated, expected);
        let encoded = codec::encode(&migrated)?;
        assert_eq!(bytes.len(), encoded.len());
        assert!(encoded.starts_with(b"IconLayer shelf 3\n"));
        let mut reopened = codec::decode(&encoded)?;
        assert_eq!(migrated, reopened);
        reopened.convert(id, Layout::Grid)?;
        let panel = reopened.panel(id).unwrap();
        assert_eq!(panel.style, Style::new(Layout::Grid));
        assert_eq!(panel.placement, pos("left", 8));
    }
    Ok(())
}

#[test]
fn one_hundred_conversions_retain_ownership_tabs_and_distinct_frames() -> AppResult<()> {
    use edit::{Choice, LabelMode};
    let (mut ws, id, first) = start();
    let second = ws.add_tab(id, "常用")?;
    let rows = [row(1, "甲"), row(2, "乙"), row(3, "丙"), row(4, "丁")];
    ws.move_items(&rows, &[3, 0], Some(first), 0)?;
    ws.move_items(&rows, &[2, 1], Some(second), 0)?;
    ws.activate(first)?;
    ws.convert(id, Layout::List)?;
    Choice::Labels(LabelMode::Hidden).apply(&mut ws, id)?;
    let list = ws.panel(id).unwrap().clone();
    let vertical = Choice::Dock { vertical: true };
    vertical.apply(&mut ws, id)?;
    Choice::Edge(Edge::Left).apply(&mut ws, id)?;
    ws.place(
        id,
        Placement {
            width: 110,
            height: 580,
            y: 44,
            ..pos("right", 12)
        },
    )?;
    let dock = ws.panel(id).unwrap().clone();
    assert!(dock.style.fit_content && dock.style.hover_labels && !dock.style.labels);
    for _ in 0..50 {
        for (choice, expected) in [(Choice::Layout(Layout::List), &list), (vertical, &dock)] {
            choice.apply(&mut ws, id)?;
            ws = codec::decode(&codec::encode(&ws)?)?;
            let p = ws.panel(id).unwrap();
            assert_eq!(
                (&p.placement, p.style),
                (&expected.placement, expected.style)
            );
            assert_eq!(p.tabs, list.tabs);
            assert_eq!(p.active, first);
            let bindings = ws.bind(&rows);
            assert_eq!(bindings.indices(first), [3, 0]);
            assert_eq!(bindings.indices(second), [2, 1]);
            assert_eq!(bindings.owner(1), Some(second));
        }
    }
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

#[test]
fn folder_policy_is_per_tab_and_old_records_stay_compatible() -> AppResult<()> {
    let (mut ws, p, first) = start();
    let old = codec::encode(&ws)?;
    let second = ws.add_tab(p, "代码")?;
    ws.panel_mut(p).unwrap().tabs[1].browse = Browse {
        root: Some(Folder {
            path: r"D:\目录\code".into(),
            identity: "device.file.created".into(),
        }),
        external: true,
        confined: true,
        read_only: true,
    };
    let encoded = codec::encode(&ws)?;
    assert!(encoded.starts_with(b"IconLayer shelf 8\n"));
    assert_eq!(codec::decode(&encoded)?, ws);
    let restored = codec::decode(&old)?;
    assert_eq!(
        restored.panel(p).unwrap().active_tab().browse,
        Browse::default()
    );
    assert_eq!(codec::encode(&restored)?, old);
    let panel = ws.panel(p).unwrap();
    assert_eq!(panel.tabs[0].id, first);
    assert_eq!(panel.tabs[0].browse, Browse::default());
    assert_eq!(panel.active, second);
    let mut invalid = encoded.clone();
    invalid[15] ^= 8;
    assert!(codec::decode(&invalid).is_err());
    Ok(())
}

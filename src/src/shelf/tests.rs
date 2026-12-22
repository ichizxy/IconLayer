//! Store integration and hard links made only in a new fixture.
use super::*;
use crate::{AppResult, fixture, snapshot::Bound};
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

#[test]
fn real_file_hard_links_rename_rescan_and_restart() -> AppResult<()> {
    crate::session::isolate();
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
    // A workspace without members must also have dropped every hard-link
    // peer. The codec rejects any peer with no matching member identity.
    assert!(reopened.panels.is_empty());
    assert_eq!(codec::decode(&codec::encode(&reopened)?)?, reopened);
    assert_eq!(fs::read(&c).unwrap(), b"original");
    assert_eq!(fs::read(&d).unwrap(), b"original");
    assert_eq!(fs::read(&a).unwrap(), b"replacement");
    Ok(())
}

#[test]
fn store_distinguishes_first_run_cancel_empty_and_conflict() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("shelf-commit")?;
    assert!(Store::daily().is_err());
    assert!(Store::isolated(&fixture::target()?).is_err());
    let mut writer = Store::isolated(&root)?;
    let mut other = Store::isolated(&root)?;
    let dir = root.join("IconLayer");
    assert!(writer.record().is_none() && !dir.exists());
    let (mut ws, p, t) = start();
    ws.panel_mut(p).unwrap().style.wheel_distance = 400;
    ws.convert(p, Layout::Dock)?;
    let dock = &mut ws.panel_mut(p).unwrap().style;
    dock.wheel_distance = 1;
    dock.lens_lift = 120;
    dock.scroll_ms = 0;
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
fn linked_shelf_data_is_rejected_on_open_and_before_publish() -> AppResult<()> {
    crate::session::isolate();
    let root = fixture::fresh_dir("shelf-aliased-store")?;
    let mut writer = Store::isolated(&root)?;
    let (original, _, _) = start();
    writer.save(&original)?;
    let dir = root.join("IconLayer");
    let data = dir.join("shelf.bin");
    let alias = root.join("alias");
    fs::hard_link(&data, &alias).unwrap();
    let bytes = fs::read(&data).unwrap();
    assert!(Store::isolated(&root).is_err());
    assert!(writer.save(&Workspace::default()).is_err());
    assert_eq!(writer.record(), Some(&original));
    assert_eq!(fs::read(data).unwrap(), bytes);
    assert_eq!(fs::read(alias).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    Ok(())
}

#[test]
fn busy_writer_corruption_unknown_schema_and_invalid_edits_do_not_overwrite() -> AppResult<()> {
    crate::session::isolate();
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
    // Change only the schema line. Keep the body and a valid checksum so
    // failure cannot be explained by a damaged payload.
    let (header, body) = original.split_at(original.iter().position(|&b| b == b'\n').unwrap());
    let version: u32 = std::str::from_utf8(header.strip_prefix(b"IconLayer shelf ").unwrap())
        .unwrap()
        .parse()
        .unwrap();
    let relabel = |version| {
        let mut future = format!("IconLayer shelf {version}").into_bytes();
        future.extend_from_slice(body);
        let payload = future.len() - 4;
        let crc = crc32fast::hash(&future[..payload]);
        future[payload..].copy_from_slice(&crc.to_le_bytes());
        future
    };
    let mut damaged = original.clone();
    damaged[20] ^= 1;
    // V4 requires a placement reference; a future schema is also rejected.
    for bad in [
        relabel(version + 1),
        relabel(5),
        damaged,
        original[..10].to_vec(),
    ] {
        fs::write(&path, &bad).unwrap();
        assert!(Store::isolated(&root).is_err());
        assert!(writer.save(&ws).is_err());
        assert_eq!(fs::read(&path).unwrap(), bad);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
    Ok(())
}

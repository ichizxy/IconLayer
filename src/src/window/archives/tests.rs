use super::*;
use crate::{
    model::{LayoutItem, NativeLayout, ObjectKey, Rect, Screen},
    screens::Monitor,
    shelf::{Layout as Form, Placement, Workspace},
};

fn displays(dpi: u32) -> (Layout, [Rect; 2]) {
    let main = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1440,
    };
    let side = Rect {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    let monitors = vec![
        Monitor {
            id: "main".into(),
            dpi,
            work: Rect {
                bottom: 1394,
                ..main
            },
        },
        Monitor {
            id: "left".into(),
            dpi: 96,
            work: Rect {
                bottom: 1040,
                ..side
            },
        },
    ];
    (
        Layout {
            bounds: Rect {
                left: side.left,
                ..main
            },
            monitors,
        },
        [main, side],
    )
}

fn desktop(layout: &Layout, changed: bool) -> AppResult<Desktop> {
    let names = [
        "ReadMe.txt",
        "甲",
        "乙",
        "丙",
        "丁",
        "戊",
        r"C:\private\临时",
        "相册",
    ];
    let items = names
        .iter()
        .enumerate()
        .map(|(id, name)| LayoutItem {
            key: (id != 6 || changed).then(|| ObjectKey {
                identity: vec![id as u8],
                leaf: vec![id as u8],
            }),
            unresolved_leaf: None,
            name: name.to_lowercase(),
            kind: if id == 0 { "2txt" } else { "1" }.into(),
            size: None,
            modified: (id == 1).then_some(930),
        })
        .collect();
    let mut points = vec![
        (332, 196),
        (510, 73),
        (510, 226),
        (510, 379),
        (510, 532),
        (510, 685),
        (872, 808),
        (-975, 243),
    ];
    if changed {
        points[0] = (1200, 400);
        points[6] = (616, 934);
        points[7] = (76, 872);
    }
    let mut desktop = Desktop::listed_native(
        items,
        NativeLayout {
            points: points
                .into_iter()
                .map(|(x, y)| Some(Point { x, y }))
                .collect(),
            icon: 72,
            step: Point { x: 115, y: 150 },
            grid: false,
            auto: false,
        },
    )?;
    desktop.reflow(
        layout
            .monitors
            .iter()
            .map(|m| Screen {
                id: m.id.clone(),
                work: m.work,
                physical_dpi: m.dpi,
                dpi: m.dpi,
                line_px: 18,
                labels: names.iter().map(|name| vec![name.to_string()]).collect(),
                checkboxes: false,
            })
            .collect(),
    )?;
    Ok(desktop)
}

#[test]
fn archive_loose_icons_tabs_and_dock_survive_manual_save_and_recovery() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("archive-loose")?;
    let (layout, bounds) = displays(144);
    let mut saved = desktop(&layout, false)?;
    let mut ws = Workspace::default();
    let place = Placement {
        screen: "main".into(),
        x: 618,
        y: 122,
        width: 719,
        height: 418,
    };
    let grid = ws.create(Form::Grid, "一", place.clone())?;
    let first = ws.panel(grid).unwrap().active;
    let second = ws.add_tab(grid, "二")?;
    let dock = ws.create(
        Form::Dock,
        "常用",
        Placement {
            y: 725,
            height: 117,
            ..place
        },
    )?;
    let dock_tab = ws.panel(dock).unwrap().active;
    ws.move_items(saved.layout_items(), &[2, 1], Some(first), 0)?;
    ws.move_items(saved.layout_items(), &[3], Some(second), 0)?;
    ws.move_items(saved.layout_items(), &[5, 4], Some(dock_tab), 0)?;
    ws.panel_mut(dock).unwrap().collapsed = true;
    saved.install_board(ws, &layout.monitors, false);
    let record = saved.archive_layout()?;
    let (display, loose) = metadata::capture(&saved, &record, &layout, &bounds)?;
    let data = Snapshot {
        icons: record.count(),
        panels: 2,
        layout: layout::encode(&record, 1)?,
        shelf: shelf::encode(saved.board.workspace())?,
        display,
        loose,
        ..Snapshot::default()
    };
    store::save(&root, &data)?;
    store::prepare(&root, &data)?.commit();
    let entries = store::list(&root)?;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, crate::settings::ArchiveKind::Recovery);
    assert_eq!(entries[1].kind, crate::settings::ArchiveKind::Manual);
    for entry in entries {
        let display = entry.display.unwrap();
        assert_eq!(
            (entry.icons, display.loose, display.screens.len()),
            (7, 3, 2)
        );
        let primary = &display.screens[0];
        assert_eq!(
            (primary.width, primary.height, primary.dpi),
            (2560, 1440, 144)
        );
        let loaded = store::load(&root, &entry.id)?;
        assert_eq!(loaded.loose, data.loose);
        let bytes = &loaded.loose;
        let has = |value: &str| bytes.windows(value.len()).any(|w| w == value.as_bytes());
        assert!(has("ReadMe.txt") && has("2txt") && has("相册") && has("临时"));
        assert!(!has("甲") && !has("丙") && !has("戊") && !has("private"));
        assert_eq!(&bytes[..8], &[0, 0, 0, 0, 0, 0, 72, 0]);
        let unkeyed = bytes.windows(4).position(|v| v == [0xff; 4]).unwrap();
        assert_eq!(&bytes[unkeyed + 8..unkeyed + 12], &872i32.to_le_bytes());
        assert_eq!(&bytes[unkeyed + 12..unkeyed + 16], &808i32.to_le_bytes());

        let record = layout::decode_archive(&loaded.layout)?;
        let live = desktop(&layout, true)?;
        let restored = restore(
            &live,
            &layout,
            &record,
            &Appearance::default(),
            shelf::decode(&loaded.shelf)?,
            false,
        )?;
        for id in [0, 7] {
            assert_ne!(live.icon_frame(id).icon, saved.icon_frame(id).icon);
            assert_eq!(restored.icon_frame(id).icon, saved.icon_frame(id).icon);
        }
        assert_ne!(restored.icon_frame(6).icon, saved.icon_frame(6).icon);
        let ws = restored.board.workspace();
        let panel = ws.panel(grid).unwrap();
        assert_eq!([panel.tabs[0].id, panel.tabs[1].id], [first, second]);
        assert_eq!(panel.active, second);
        assert!(ws.panel(dock).unwrap().collapsed);
        let owners = ws.bind(restored.layout_items());
        assert_eq!(owners.indices(first), [2, 1]);
        assert_eq!(owners.indices(second), [3]);
        assert_eq!(owners.indices(dock_tab), [5, 4]);
    }

    // A four-section archive still restores across DPI settings. The live
    // icon starts on the projected panel; its restored position is outside.
    let old = Snapshot {
        display: vec![],
        loose: vec![],
        ..data
    };
    store::save(&root, &old)?;
    let entry = store::list(&root)?.remove(0);
    assert!(entry.display.is_none());
    let old = store::load(&root, &entry.id)?;
    let (other, _) = displays(96);
    let live = desktop(&other, true)?;
    let restored = restore(
        &live,
        &other,
        &layout::decode_archive(&old.layout)?,
        &Appearance::default(),
        shelf::decode(&old.shelf)?,
        false,
    )?;
    let panel = restored
        .board
        .frames()
        .iter()
        .find(|p| p.id == grid)
        .unwrap();
    assert!(panel.bounds.contains(live.icon_frame(0).icon.middle()));
    assert!(!panel.bounds.overlaps(restored.icon_frame(0).icon));
    assert_eq!(restored.icon_frame(0).icon.left, 332);
    Ok(())
}

#[test]
fn archive_size_rows_are_compact_keyed_and_never_replace_fresher_totals() -> AppResult<()> {
    crate::session::isolate();
    let root = crate::fixture::fresh_dir("archive-sizes")?;
    let (layout, _) = displays(96);
    let mut saved = desktop(&layout, false)?;
    let mut ws = Workspace::default();
    let p = ws.create(
        Form::Details,
        "详情",
        Placement {
            screen: "main".into(),
            x: 12,
            y: 14,
            width: 470,
            height: 305,
        },
    )?;
    let tab = ws.panel(p).unwrap().active;
    ws.move_items(saved.layout_items(), &[1], Some(tab), 0)?;
    let style = &mut ws.panel_mut(p).unwrap().style;
    style.columns = style
        .columns
        .toggled(crate::model::Sort::Extension)
        .unwrap();
    style.hide_heading = true;
    saved.install_board(ws, &layout.monitors, false);
    let mut live = saved.clone();
    saved.update_folder_sizes(&[(1, Some(124))]);
    let record = saved.archive_layout()?;
    let data = Snapshot {
        icons: record.count(),
        panels: 1,
        layout: layout::encode(&record, 1)?,
        shelf: shelf::encode(saved.board.workspace())?,
        sizes: metadata::sizes(&saved, &record),
        ..Default::default()
    };
    assert_eq!(data.sizes.len(), 20);
    store::save(&root, &data)?;
    let entry = store::list(&root)?.remove(0);
    let mut loaded = store::load(&root, &entry.id)?;
    assert_eq!(shelf::decode(&loaded.shelf)?, *saved.board.workspace());
    let mut restored = live.clone();
    metadata::restore_sizes(&loaded, &record, &live, &mut restored);
    assert_eq!(restored.board.size_hint(1), Some(124));
    assert_eq!(restored.board.folder_size(1), None);
    live.update_folder_sizes(&[(1, Some(200))]);
    metadata::restore_sizes(&loaded, &record, &live, &mut restored);
    assert_eq!(restored.board.folder_size(1), Some(200));
    assert_eq!(restored.board.size_hint(1), None);
    loaded.sizes.push(0);
    assert!(metadata::validate(&loaded).is_err());
    Ok(())
}

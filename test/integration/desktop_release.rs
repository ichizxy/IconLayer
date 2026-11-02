use desktop_organizer::{
    application::{
        history::{UndoHistory, UndoStep},
        workspace::Workspace,
    },
    domain::{
        catalog::*,
        layout::{BoxLayout, Monitor, Rect},
        organizer::{Config, GroupKind},
    },
};
use std::path::PathBuf;

#[test]
fn temporary_receiver_never_accepts_native_icon_or_label_regions() {
    use desktop_organizer::{
        application::box_session::BoxSession,
        ui::box_view::{BoxView, Hit},
    };
    let mut app = BoxSession::preview(String::new());
    app.capture_desktop_drop = true;
    app.presentation.desktop = Some(Default::default());
    app.layout.rect = Rect {
        x: 0,
        y: 0,
        width: 420,
        height: 350,
    };
    app.desktop_drop_holes = vec![
        Rect {
            x: -20,
            y: 30,
            width: 120,
            height: 70,
        },
        Rect {
            x: 80,
            y: 60,
            width: 150,
            height: 100,
        },
    ];
    let view = BoxView { scale: 1.5 };
    for y in (0..350).step_by(5) {
        let spans = view.interactive_spans(&app, y);
        for x in (0..420).step_by(7) {
            let native = app
                .desktop_drop_holes
                .iter()
                .any(|rect| rect.contains(x, y));
            assert_eq!(
                view.hit(&app, x, y),
                if native { Hit::Outside } else { Hit::Blank }
            );
            assert_eq!(view.interactive(&app, x, y), !native);
            assert_eq!(spans.iter().any(|(l, r)| x >= *l && x < *r), !native);
        }
    }
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop")
}
fn item() -> Item {
    Item {
        target: root().join("计划.txt").into(),
        name: "计划.txt".into(),
        kind: ItemKind::File,
        availability: Availability::Available,
        metadata: Default::default(),
    }
}
fn monitor() -> Monitor {
    let work = Rect {
        x: -2560,
        y: 0,
        width: 2560,
        height: 1394,
    };
    Monitor {
        name: "left".into(),
        bounds: work,
        work,
        dpi: 144,
        primary: true,
    }
}
fn model() -> Workspace {
    let mut model = Workspace::new(Config::default(), vec![root()]).unwrap();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item()],
    }]);
    model
}

#[test]
fn external_reference_dissolves_without_creating_a_fake_native_desktop_item() {
    let mut model = model();
    let path = std::path::absolute("README.md").unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let target: ItemTarget = path.clone().into();
    model.map_drop(std::slice::from_ref(&target), 2).unwrap();
    let before = serde_json::to_value(model.config()).unwrap();
    assert!(!model.belongs_to_native_desktop(&target));
    assert!(
        model
            .release_to_desktop(std::slice::from_ref(&target), &monitor(), (-1300, 600))
            .is_err()
    );
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
    model.dissolve_group(2, &[monitor()]).unwrap();
    assert!(!model.config().references.contains(&path));
    assert!(
        model
            .project()
            .iter()
            .flat_map(|group| &group.items)
            .all(|item| item.target != target)
    );
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn drag_to_desktop_is_only_membership_and_can_return_to_a_box_or_undo() {
    let mut model = model();
    let target = item().target;
    let monitor = monitor();
    let before = model.config().clone();
    let bytes = std::fs::read(target.file_path().unwrap()).unwrap();
    let id = model
        .release_to_desktop(std::slice::from_ref(&target), &monitor, (-1300, 600))
        .unwrap();
    assert_eq!(model.config().classify(&item()), id);
    assert!(model.config().presentation[&id].desktop.is_some());
    assert_eq!(std::fs::read(target.file_path().unwrap()).unwrap(), bytes);
    let config: Config =
        serde_json::from_slice(&serde_json::to_vec(model.config()).unwrap()).unwrap();
    config.validate().unwrap();
    let mut history = UndoHistory::default();
    history
        .record_organization(before, Default::default(), model.config())
        .unwrap();
    let UndoStep::Organization { config, .. } = history.latest().unwrap().unwrap() else {
        panic!()
    };
    model.restore_organization(*config).unwrap();
    assert_eq!(model.config().classify(&item()), 2);
    model
        .release_to_desktop(std::slice::from_ref(&target), &monitor, (-1300, 600))
        .unwrap();
    model.map_drop(&[target], 3).unwrap();
    assert_eq!(model.config().classify(&item()), 3);
}

#[test]
fn desktop_membership_persists_monitor_local_logical_grid_positions() {
    let mut model = model();
    let monitor = monitor();
    let id = model
        .release_to_desktop(&[item().target], &monitor, (-8, 1380))
        .unwrap();
    let positions = &model.config().presentation[&id]
        .desktop
        .as_ref()
        .unwrap()
        .positions;
    assert_eq!(positions.len(), 1);
    assert_eq!(positions[0].target, item().target);
    assert_eq!((positions[0].x, positions[0].y), (1536, 900));
    assert_eq!(model.config().classify(&item()), id);
    let reloaded: Config =
        serde_json::from_value(serde_json::to_value(model.config()).unwrap()).unwrap();
    reloaded.validate().unwrap();
}

#[test]
fn dissolving_a_classification_scatters_all_items_and_directory_dissolution_only_unmaps() {
    let mut model = model();
    model.dissolve_group(2, &[monitor()]).unwrap();
    let group = model.config().classify(&item());
    assert!(model.config().presentation[&group].desktop.is_some());
    assert!(model.config().groups.iter().all(|g| g.id != 2));
    let directory = model
        .create_group(
            "目录".into(),
            GroupKind::Directory { root: root() },
            BoxLayout::default(),
        )
        .unwrap();
    let config = model.config().manual.clone();
    model.dissolve_group(directory, &[]).unwrap();
    assert_eq!(model.config().manual, config);
}

#[test]
fn invalid_native_desktop_batch_does_not_partially_change_the_workspace() {
    let mut model = model();
    let before = serde_json::to_value(model.config()).unwrap();
    let mut monitor = monitor();
    monitor.work.width = 1;
    monitor.work.height = 1;
    assert!(
        model
            .release_to_desktop(
                &[
                    item().target,
                    std::path::absolute("README.md").unwrap().into()
                ],
                &monitor,
                (0, 0)
            )
            .is_err()
    );
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
    assert!(model.release_to_desktop(&[], &monitor, (0, 0)).is_err());
}

#[test]
fn desktop_drop_preserves_stationary_cells_and_box_local_positions_at_mixed_dpi() {
    use desktop_organizer::domain::{desktop_surface::DesktopPosition, free_layout::FreeLayout};
    for dpi in [96, 120, 144, 192] {
        let mut config = Config::default();
        config.presentation.entry(2).or_default().free = FreeLayout {
            enabled: true,
            positions: vec![DesktopPosition {
                target: item().target,
                x: 123,
                y: 77,
            }],
        };
        let original_free = config.presentation[&2].free.clone();
        let mut model = Workspace::new(config, vec![root()]).unwrap();
        let mut second = item();
        second.target = root().join("another.txt").into();
        second.name = "another.txt".into();
        model.refresh(vec![DirectorySnapshot {
            root: root(),
            state: DirectoryState::Ready,
            items: vec![item(), second.clone()],
        }]);
        let mut monitor = monitor();
        monitor.dpi = dpi;
        let point = (
            monitor.work.x + (192 * dpi / 96) as i32,
            (200 * dpi / 96) as i32,
        );
        let id = model
            .release_to_desktop(&[item().target], &monitor, point)
            .unwrap();
        let first = model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions[0]
            .clone();
        assert_eq!((first.x, first.y), (192, 200));
        model
            .release_to_desktop(&[second.target.clone()], &monitor, point)
            .unwrap();
        let positions = &model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions;
        assert_eq!(
            positions.iter().find(|p| p.target == first.target),
            Some(&first)
        );
        let other = positions
            .iter()
            .find(|p| p.target == second.target)
            .unwrap();
        assert_ne!((other.x, other.y), (first.x, first.y));
        assert_eq!(model.config().presentation[&2].free, original_free);
        let before = serde_json::to_value(model.config()).unwrap();
        assert!(
            model
                .release_to_desktop(&[second.target.clone(), second.target], &monitor, point)
                .is_err()
        );
        assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
        let primary_count = model
            .project()
            .iter()
            .filter(|p| matches!(p.group.kind, GroupKind::Classification))
            .flat_map(|p| &p.items)
            .filter(|i| i.target == first.target)
            .count();
        assert_eq!(primary_count, 1);
    }
}

#[cfg(windows)]
#[test]
fn large_exclusively_locked_file_changes_owner_and_coordinates_without_content_transfer() {
    use std::{
        io::{Read, Seek, SeekFrom, Write},
        os::windows::fs::OpenOptionsExt,
    };
    let dir = std::env::current_dir()
        .unwrap()
        .join("test/output/desktop-metadata")
        .join(format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("内部换组大文件.bin");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let length = 512 * 1024 * 1024;
    file.set_len(length).unwrap();
    file.write_all(b"HEAD").unwrap();
    file.seek(SeekFrom::End(-4)).unwrap();
    file.write_all(b"TAIL").unwrap();
    file.sync_all().unwrap();
    let before = file.metadata().unwrap();
    let mut entry = item();
    entry.target = path.clone().into();
    entry.name = "内部换组大文件.bin".into();
    entry.metadata.size_bytes = Some(length);
    let mut model = Workspace::new(Config::default(), vec![dir.clone()]).unwrap();
    model.refresh(vec![DirectorySnapshot {
        root: dir,
        state: DirectoryState::Ready,
        items: vec![entry.clone()],
    }]);
    for _ in 0..20 {
        let id = model
            .release_to_desktop(
                std::slice::from_ref(&entry.target),
                &monitor(),
                (-1300, 600),
            )
            .unwrap();
        assert_eq!(model.config().classify(&entry), id);
        assert_eq!(
            model.config().presentation[&id]
                .desktop
                .as_ref()
                .unwrap()
                .positions
                .len(),
            1
        );
        model
            .map_drop(std::slice::from_ref(&entry.target), 2)
            .unwrap();
        assert_eq!(model.config().classify(&entry), 2);
    }
    let after = file.metadata().unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    let mut sentinel = [0; 4];
    file.seek(SeekFrom::Start(0)).unwrap();
    file.read_exact(&mut sentinel).unwrap();
    assert_eq!(&sentinel, b"HEAD");
    file.seek(SeekFrom::End(-4)).unwrap();
    file.read_exact(&mut sentinel).unwrap();
    assert_eq!(&sentinel, b"TAIL");
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[path = "desktop_release_layout.rs"]
mod layout_reconciliation;

#[path = "desktop_release_checkpoint.rs"]
mod migration_checkpoint;

#[path = "desktop_release_import.rs"]
mod native_layout_import;

#[test]
fn takeover_prepares_empty_monitors_without_changing_ownership_and_is_idempotent() {
    let mut workspace = Workspace::new(Config::default(), vec![root()]).unwrap();
    let before = workspace.config().clone();
    let left = monitor();
    let mut right = left.clone();
    right.name = "second-monitor".into();
    right.work.x += right.work.width;
    right.bounds = right.work;
    right.dpi = 144;
    right.primary = false;
    let monitors = [left, right];
    assert!(workspace.prepare_desktop_surfaces(&monitors).unwrap());
    assert!(!workspace.prepare_desktop_surfaces(&monitors).unwrap());
    assert_eq!(workspace.config().fallback, before.fallback);
    for old in &before.groups {
        let current = workspace
            .config()
            .groups
            .iter()
            .find(|g| g.id == old.id)
            .unwrap();
        assert_eq!(
            serde_json::to_value(current).unwrap(),
            serde_json::to_value(old).unwrap()
        );
    }
    for monitor in monitors {
        let group = workspace
            .config()
            .groups
            .iter()
            .find(|g| {
                g.layout.monitor == monitor.name
                    && workspace
                        .config()
                        .presentation
                        .get(&g.id)
                        .is_some_and(|p| p.desktop.is_some())
            })
            .unwrap();
        assert_eq!(group.layout.rect, monitor.work);
        assert!(!group.layout.collapsed);
        assert!(!group.layout.pass_blank);
    }
}

#[test]
fn takeover_rejects_invalid_or_disconnected_monitor_without_partial_config_changes() {
    let mut workspace = Workspace::new(Config::default(), vec![root()]).unwrap();
    let original = serde_json::to_value(workspace.config()).unwrap();
    let mut invalid = monitor();
    invalid.dpi = 0;
    assert!(
        workspace
            .prepare_desktop_surfaces(&[monitor(), invalid])
            .is_err()
    );
    assert_eq!(serde_json::to_value(workspace.config()).unwrap(), original);
    workspace.prepare_desktop_surfaces(&[monitor()]).unwrap();
    let prepared = serde_json::to_value(workspace.config()).unwrap();
    let mut replacement = monitor();
    replacement.name = "unrelated-monitor".into();
    assert!(workspace.prepare_desktop_surfaces(&[replacement]).is_err());
    assert_eq!(serde_json::to_value(workspace.config()).unwrap(), prepared);
}

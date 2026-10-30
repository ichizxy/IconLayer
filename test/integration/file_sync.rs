use desktop_organizer::{
    application::{
        history::{SelectedItems, SelectionSnapshot, UndoHistory, UndoStep},
        workspace::{DisplayEdit, Workspace},
    },
    domain::{
        catalog::*,
        organizer::{Config, GroupKind},
        path_changes::{PathChange, PathChanges},
        presentation::SortKey,
    },
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
#[path = "file_sync/fixtures.rs"]
mod fixtures;
use fixtures::*;
#[test]
fn rename_follows_identity_and_preserves_manual_hidden_order_and_backup_manifest() {
    let fixture = Fixture::new();
    let old = fixture.desktop.join("before.txt");
    let new = fixture.desktop.join("after.bin");
    let mut workspace = fixture.workspace();
    workspace.refresh(vec![snapshot(&fixture.desktop, vec![item(&old, 1)])]);
    workspace.assign(std::slice::from_ref(&old), 3).unwrap();
    workspace
        .edit_display(3, DisplayEdit::Hide(vec![old.clone().into()]))
        .unwrap();
    workspace
        .edit_display(3, DisplayEdit::Sort(SortKey::Manual))
        .unwrap();
    let mut config = workspace.backup_snapshot().unwrap();
    config.presentation.get_mut(&3).unwrap().order = vec![old.clone().into()];
    workspace = Workspace::new(config, vec![fixture.desktop.clone()]).unwrap();
    workspace.refresh(vec![snapshot(&fixture.desktop, vec![item(&old, 1)])]);
    let changes = workspace.refresh(vec![snapshot(&fixture.desktop, vec![item(&new, 1)])]);
    assert!(changes.config_changed);
    assert_eq!(changes.paths.0.len(), 1);
    assert!(changes.warning.is_none());
    assert_eq!(workspace.config().manual.get(&new), Some(&3));
    assert!(!workspace.config().references.contains(&old));
    assert!(workspace.config().references.contains(&new));
    let display = &workspace.config().presentation[&3];
    assert!(display.hidden.contains(&new.clone().into()));
    assert_eq!(display.order, vec![new.clone().into()]);
    assert_eq!(workspace.config().remembered[0].target, new.into());
}
#[test]
fn ambiguous_hardlinks_replacements_and_absent_or_unsupported_identity_are_not_guessed() {
    let fixture = Fixture::new();
    let a = fixture.desktop.join("a.txt");
    let b = fixture.desktop.join("b.txt");
    let c = fixture.desktop.join("c.txt");
    for mode in 0..6 {
        let mut workspace = fixture.workspace();
        let mut old = item(&a, 1);
        let mut new = item(&c, 1);
        match mode {
            0 => {}
            1 => new.metadata.identity.as_mut().unwrap().volume = "different".into(),
            2 => new.metadata.identity.as_mut().unwrap().created_ticks += 1,
            3 => new.metadata.identity = None,
            4 => new.metadata.identity.as_mut().unwrap().file_id = [0; 16],
            _ => old.metadata.identity = None,
        };
        let mut initial = vec![old];
        if mode == 0 {
            initial.push(item(&b, 1));
        }
        workspace.refresh(vec![snapshot(&fixture.desktop, initial)]);
        workspace.assign(std::slice::from_ref(&a), 3).unwrap();
        let changes = workspace.refresh(vec![snapshot(&fixture.desktop, vec![new])]);
        assert!(changes.paths.is_empty(), "mode {mode}");
        assert!(workspace.config().manual.contains_key(&a));
    }
}
#[test]
fn partial_or_inaccessible_scans_cannot_prove_a_rename() {
    let fixture = Fixture::new();
    let old = fixture.desktop.join("a.txt");
    let new = fixture.other.join("b.txt");
    for state in [
        DirectoryState::Partial("partial".into()),
        DirectoryState::Inaccessible("denied".into()),
    ] {
        let mut workspace = fixture.workspace();
        workspace.refresh(vec![
            snapshot(&fixture.desktop, vec![item(&old, 1)]),
            snapshot(&fixture.other, vec![]),
        ]);
        workspace.assign(std::slice::from_ref(&old), 3).unwrap();
        let mut source = snapshot(&fixture.desktop, vec![]);
        source.state = state;
        let changes =
            workspace.refresh(vec![source, snapshot(&fixture.other, vec![item(&new, 1)])]);
        assert!(changes.paths.is_empty());
        assert!(workspace.config().manual.contains_key(&old));
    }
}
#[test]
fn proven_directory_rename_retargets_children_and_mapping_root_without_faking_contents() {
    let fixture = Fixture::new();
    let old = fixture.desktop.join("old-folder");
    let new = fixture.desktop.join("new-folder");
    let child = old.join("child.txt");
    let mut workspace = fixture.workspace();
    let group = workspace
        .create_group(
            "mapped".into(),
            GroupKind::Directory { root: old.clone() },
            Default::default(),
        )
        .unwrap();
    let mut folder = item(&old, 1);
    folder.kind = ItemKind::Folder;
    workspace.refresh(vec![
        snapshot(&fixture.desktop, vec![folder]),
        snapshot(&old, vec![item(&child, 2)]),
    ]);
    workspace.assign(std::slice::from_ref(&child), 3).unwrap();
    let mut folder = item(&new, 1);
    folder.kind = ItemKind::Folder;
    let changes = workspace.refresh(vec![
        snapshot(&fixture.desktop, vec![folder]),
        DirectorySnapshot {
            root: old.clone(),
            state: DirectoryState::Missing,
            items: vec![],
        },
    ]);
    assert_eq!(changes.paths.0.len(), 1);
    assert!(
        workspace
            .config()
            .references
            .contains(&new.join("child.txt"))
    );
    assert!(
        matches!(&workspace.config().groups.iter().find(|g|g.id==group).unwrap().kind,GroupKind::Directory{root} if root==&new)
    );
    assert!(workspace.directory_snapshot_pending(group));
    assert!(
        workspace
            .project()
            .into_iter()
            .find(|g| g.group.id == group)
            .unwrap()
            .items
            .is_empty()
    );
    workspace.refresh(vec![snapshot(&new, vec![item(&new.join("child.txt"), 2)])]);
    let projection = workspace
        .project()
        .into_iter()
        .find(|g| g.group.id == group)
        .unwrap();
    assert_eq!(projection.items.len(), 1);
    assert_eq!(projection.items[0].target, new.join("child.txt").into());
}
#[test]
fn destination_mapping_collision_preserves_every_existing_relationship_and_reports_it() {
    let fixture = Fixture::new();
    let old = fixture.desktop.join("old.txt");
    let new = fixture.desktop.join("new.txt");
    let mut workspace = fixture.workspace();
    workspace.refresh(vec![snapshot(
        &fixture.desktop,
        vec![item(&old, 1), item(&new, 2)],
    )]);
    workspace.assign(std::slice::from_ref(&old), 3).unwrap();
    workspace.assign(std::slice::from_ref(&new), 4).unwrap();
    let before = serde_json::to_vec(workspace.config()).unwrap();
    let changes = workspace.refresh(vec![snapshot(&fixture.desktop, vec![item(&new, 1)])]);
    assert!(changes.paths.is_empty());
    assert!(changes.warning.is_some());
    assert_eq!(serde_json::to_vec(workspace.config()).unwrap(), before);
}
#[test]
fn undo_selection_and_organization_snapshots_follow_paths_without_undoing_file_operations() {
    let fixture = Fixture::new();
    let old = fixture.desktop.join("old.txt");
    let new = fixture.desktop.join("new.txt");
    let mut before = Config::default();
    before.references.insert(old.clone());
    before.manual.insert(old.clone(), 3);
    let selection: SelectionSnapshot = BTreeMap::from([(
        3,
        SelectedItems {
            targets: vec![old.clone().into()],
            anchor: Some(old.clone().into()),
        },
    )]);
    let mut after = before.clone();
    after.groups[0].name = "renamed box".into();
    let mut history = UndoHistory::default();
    history
        .record_organization(before, selection.clone(), &after)
        .unwrap();
    history
        .record_selection(selection, &Default::default())
        .unwrap();
    let changes = PathChanges(vec![PathChange {
        from: old.clone(),
        to: new.clone(),
        directory: false,
    }]);
    history.retarget_files(&changes).unwrap();
    let Some(UndoStep::Selection(selection)) = history.latest().unwrap() else {
        panic!()
    };
    assert_eq!(selection[&3].targets, vec![new.clone().into()]);
    assert_eq!(selection[&3].anchor, Some(new.clone().into()));
    history.accept_undo();
    let Some(UndoStep::Organization { config, .. }) = history.latest().unwrap() else {
        panic!()
    };
    assert_eq!(config.manual.get(&new), Some(&3));
    assert!(!config.references.contains(&old));
    assert_eq!(config.groups[0].name, "其他");
}
#[cfg(windows)]
#[test]
fn real_windows_watcher_and_file_ids_follow_only_a_project_fixture_move() {
    use desktop_organizer::{
        application::ports::FileCatalog, infrastructure::watch::CatalogFeed,
        platform::windows::catalog::WindowsCatalog,
    };
    use std::{
        fs,
        sync::mpsc,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let old = fixture.desktop.join("original.txt");
    let new = fixture.other.join("moved.txt");
    fs::write(&old, b"fixture bytes unchanged").unwrap();
    let first = WindowsCatalog.scan(&fixture.desktop);
    assert!(
        first.items[0].metadata.identity.is_some(),
        "Win10 local test volume must expose a stable identity"
    );
    let mut workspace = fixture.workspace();
    workspace.refresh(vec![first, snapshot(&fixture.other, vec![])]);
    workspace.assign(std::slice::from_ref(&old), 3).unwrap();
    let (tx, rx) = mpsc::channel();
    let feed = CatalogFeed::start_with_catalog(
        vec![fixture.desktop.clone(), fixture.other.clone()],
        WindowsCatalog,
        move || {
            let _ = tx.send(());
        },
    )
    .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    if let Some(update) = feed.take_latest() {
        workspace.refresh(update.snapshots);
    }
    fs::rename(&old, &new).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let mut found = false;
    while Instant::now() < until {
        let _ = rx.recv_timeout(Duration::from_millis(100));
        if let Some(update) = feed.take_latest() {
            let change = workspace.refresh(update.snapshots);
            if !change.paths.is_empty() {
                found = true;
                break;
            }
        }
    }
    assert!(found, "watcher did not deliver proven move");
    assert_eq!(workspace.config().manual.get(&new), Some(&3));
    assert_eq!(fs::read(&new).unwrap(), b"fixture bytes unchanged");
    assert!(!old.exists());
    drop(feed);
}

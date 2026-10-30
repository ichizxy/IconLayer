use desktop_organizer::{
    application::workspace::Workspace,
    domain::{catalog::*, layout::BoxLayout, organizer::*},
};
use std::path::PathBuf;

fn root(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test/fixtures")
        .join(name)
}
fn item(path: PathBuf) -> Item {
    Item {
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
        target: path.into(),
        kind: ItemKind::File,
        availability: Availability::Available,
        metadata: Default::default(),
    }
}
fn snapshot(root: PathBuf, items: Vec<Item>) -> DirectorySnapshot {
    DirectorySnapshot {
        root,
        items,
        state: DirectoryState::Ready,
    }
}

#[test]
fn mixed_drop_is_atomic_and_rejects_system_items_without_visible_snapshots() {
    let path = root("desktop").join("file.txt");
    let system = ItemTarget::Shell("namespace-computer".into());
    let virtual_item = Item {
        target: system.clone(),
        name: "此电脑".into(),
        kind: ItemKind::Shell,
        availability: Availability::Available,
        metadata: Default::default(),
    };
    let mut workspace = Workspace::new(Config::default(), vec![root("desktop")]).unwrap();
    workspace.refresh(vec![snapshot(root("desktop"), vec![item(path.clone())])]);
    let mixed = vec![ItemTarget::FileSystem(path.clone()), system.clone()];
    let before = serde_json::to_value(workspace.config()).unwrap();
    assert!(workspace.map_drop(&mixed, 3).is_err());
    assert_eq!(serde_json::to_value(workspace.config()).unwrap(), before);
    workspace.refresh_shell(vec![virtual_item]);
    workspace.map_drop(&mixed, 3).unwrap();
    let shown = workspace
        .project()
        .into_iter()
        .find(|g| g.group.id == 3)
        .unwrap()
        .items;
    assert_eq!(shown.len(), 2);
    assert!(
        mixed
            .iter()
            .all(|t| shown.iter().any(|item| &item.target == t))
    );
    let before = serde_json::to_value(workspace.config()).unwrap();
    assert!(
        workspace
            .map_drop(
                &[
                    ItemTarget::FileSystem(path),
                    ItemTarget::Shell("unknown-namespace".into())
                ],
                2
            )
            .is_err()
    );
    assert_eq!(serde_json::to_value(workspace.config()).unwrap(), before);
    assert!(workspace.map_drop(&[], 2).is_err());
}

#[test]
fn system_items_keep_visible_membership_without_becoming_file_references() {
    let mut workspace = Workspace::new(Config::default(), vec![root("desktop")]).unwrap();
    let target = ItemTarget::Shell("namespace-computer".into());
    let virtual_item = Item {
        target: target.clone(),
        name: "此电脑".into(),
        kind: ItemKind::Shell,
        availability: Availability::Available,
        metadata: Default::default(),
    };
    workspace.refresh_shell(vec![
        virtual_item.clone(),
        virtual_item.clone(),
        item(root("unwanted.txt")),
    ]);
    let groups = workspace.project();
    assert_eq!(groups.iter().map(|g| g.items.len()).sum::<usize>(), 1);
    assert_eq!(
        groups
            .iter()
            .find(|g| g.group.id == workspace.config().fallback)
            .unwrap()
            .items[0]
            .target,
        target
    );
    let directory = workspace
        .create_group(
            "真实目录".into(),
            GroupKind::Directory {
                root: root("mapped"),
            },
            BoxLayout::default(),
        )
        .unwrap();
    workspace.refresh(vec![snapshot(root("mapped"), vec![virtual_item.clone()])]);
    assert!(
        workspace
            .assign_targets(std::slice::from_ref(&target), directory)
            .is_err()
    );
    workspace
        .assign_targets(std::slice::from_ref(&target), 3)
        .unwrap();
    assert!(workspace.config().manual.is_empty() && workspace.config().references.is_empty());
    assert!(
        workspace
            .scan_roots()
            .iter()
            .all(|path| !path.to_string_lossy().contains("namespace"))
    );
    let serialized = serde_json::to_string(workspace.config()).unwrap();
    let config: Config = serde_json::from_str(&serialized).unwrap();
    let mut restored = Workspace::new(config, vec![]).unwrap();
    restored.refresh_shell(vec![virtual_item.clone()]);
    assert_eq!(restored.config().classify(&virtual_item), 3);
    assert_eq!(
        restored
            .project()
            .iter()
            .find(|g| g.group.id == directory)
            .unwrap()
            .items
            .len(),
        0
    );
    restored.remove_group(3).unwrap();
    assert_eq!(
        restored.config().classify(&virtual_item),
        restored.config().fallback
    );
    assert!(
        restored
            .assign_targets(&[target.clone(), ItemTarget::Shell(String::new())], 2)
            .is_err()
    );
    assert!(restored.config().shell_manual.is_empty());
    restored
        .assign_targets(std::slice::from_ref(&target), 2)
        .unwrap();
    restored.remove_target(2, &target).unwrap();
    assert_eq!(
        restored
            .project()
            .iter()
            .map(|g| g.items.len())
            .sum::<usize>(),
        1
    );
    assert!(target.file_path().is_none());
    restored.refresh_shell(vec![]);
    assert_eq!(
        restored
            .project()
            .iter()
            .map(|g| g.items.len())
            .sum::<usize>(),
        0
    );
}

#[test]
fn desktop_is_unique_and_manual_grouping_survives_refresh() {
    let desktop = root("desktop");
    let path = desktop.join("report.txt");
    let mut workspace = Workspace::new(Config::default(), vec![desktop.clone()]).unwrap();
    workspace.refresh(vec![snapshot(
        desktop.clone(),
        vec![item(path.clone()), item(desktop.join("unmatched.zzz"))],
    )]);
    let groups = workspace.project();
    assert_eq!(groups.iter().map(|g| g.items.len()).sum::<usize>(), 2);
    workspace.assign(std::slice::from_ref(&path), 3).unwrap();
    workspace.refresh(vec![snapshot(desktop, vec![item(path.clone())])]);
    let groups = workspace.project();
    assert_eq!(
        groups.iter().find(|g| g.group.id == 3).unwrap().items[0]
            .target
            .file_path()
            .unwrap(),
        path
    );
    assert!(
        groups
            .iter()
            .find(|g| g.group.id == 2)
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
fn directory_projection_is_faithful_and_external_siblings_do_not_leak_in() {
    let desktop = root("desktop");
    let mapped = root("mapped");
    let external = root("external");
    let external_path = external.join("only-reference.txt");
    let mut workspace = Workspace::new(Config::default(), vec![desktop.clone()]).unwrap();
    let directory = workspace
        .create_group(
            "映射".into(),
            GroupKind::Directory {
                root: mapped.clone(),
            },
            BoxLayout::default(),
        )
        .unwrap();
    workspace
        .assign(std::slice::from_ref(&external_path), 2)
        .unwrap();
    workspace.refresh(vec![
        snapshot(desktop, vec![]),
        snapshot(mapped.clone(), vec![item(mapped.join("inside.txt"))]),
        snapshot(
            external.clone(),
            vec![
                item(external_path.clone()),
                item(external.join("unrelated.txt")),
            ],
        ),
    ]);
    let groups = workspace.project();
    assert_eq!(
        groups
            .iter()
            .find(|g| g.group.id == directory)
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        groups.iter().find(|g| g.group.id == 2).unwrap().items[0]
            .target
            .file_path()
            .unwrap(),
        external_path
    );
    assert_eq!(groups.iter().map(|g| g.items.len()).sum::<usize>(), 2);
    assert!(workspace.assign(&[external_path], directory).is_err());
    assert!(
        workspace
            .remove_mapping(directory, &mapped.join("inside.txt"))
            .is_err()
    );
}

#[test]
fn assignment_batch_is_atomic_and_deleted_group_falls_back_visibly() {
    let desktop = root("desktop");
    let path = desktop.join("unmatched.zzz");
    let mut workspace = Workspace::new(Config::default(), vec![desktop.clone()]).unwrap();
    assert!(
        workspace
            .assign(&[path.clone(), PathBuf::from("relative")], 2)
            .is_err()
    );
    assert!(workspace.config().manual.is_empty());
    assert!(workspace.config().references.is_empty());
    workspace.refresh(vec![snapshot(desktop, vec![item(path.clone())])]);
    workspace.assign(std::slice::from_ref(&path), 2).unwrap();
    workspace.remove_group(2).unwrap();
    workspace.remove_group(workspace.config().fallback).unwrap();
    let groups = workspace.project();
    assert_eq!(groups.iter().map(|g| g.items.len()).sum::<usize>(), 1);
    assert_eq!(
        groups
            .iter()
            .find(|g| g.group.id == workspace.config().fallback)
            .unwrap()
            .items[0]
            .target
            .file_path()
            .unwrap(),
        path
    );
}

#[test]
fn missing_and_inaccessible_references_remain_visible_with_status() {
    let external = root("external");
    let path = external.join("gone.txt");
    let mut workspace = Workspace::new(Config::default(), vec![]).unwrap();
    workspace.assign(std::slice::from_ref(&path), 3).unwrap();
    workspace.refresh(vec![snapshot(external.clone(), vec![])]);
    assert_eq!(
        workspace
            .project()
            .iter()
            .find(|g| g.group.id == 3)
            .unwrap()
            .items[0]
            .availability,
        Availability::Missing
    );
    workspace.refresh(vec![DirectorySnapshot {
        root: external,
        items: vec![],
        state: DirectoryState::Inaccessible("denied".into()),
    }]);
    assert!(matches!(
        workspace
            .project()
            .iter()
            .find(|g| g.group.id == 3)
            .unwrap()
            .items[0]
            .availability,
        Availability::Inaccessible(_)
    ));
}

use desktop_organizer::{
    application::{
        box_session::BoxSession,
        workspace::{DisplayEdit, Workspace},
    },
    domain::{
        catalog::*,
        layout::BoxLayout,
        organizer::{Config, GroupKind},
        path_changes::{PathChange, PathChanges},
        shortcut::ShortcutStatus,
    },
};
use std::{fs, path::PathBuf};
#[path = "shortcut_targets/fixture.rs"]
mod fixture;
use fixture::*;
#[cfg(windows)]
#[path = "shortcut_targets/native.rs"]
mod native;

#[test]
fn missing_target_warns_without_losing_link_identity_name_selection_or_own_availability() {
    let f = Fixture::new();
    let mut item = f.item(&f.desktop, "失效.lnk");
    let path = item.target.clone();
    item.metadata.shortcut = Some(ShortcutStatus::Missing(f.outside.join("gone.txt")));
    let mut model = Workspace::new(Config::default(), vec![f.desktop.clone()]).unwrap();
    model.refresh(vec![snapshot(&f.desktop, vec![item])]);
    let project = model
        .project()
        .into_iter()
        .find(|p| p.group.id == 7)
        .unwrap();
    let mut app = BoxSession::preview("links".into());
    app.apply_projection(project);
    app.select(0, false);
    assert_eq!(app.items[0].target, path);
    assert_eq!(app.items[0].availability, Availability::Available);
    assert!(app.items[0].display_warning());
    assert!(app.item_label(0).unwrap().starts_with('⚠'));
    assert!(app.full_name(0).unwrap().contains("快捷方式目标不存在"));
    assert!(app.full_name(0).unwrap().contains("失效.lnk"));
    assert!(app.status.contains("目标不存在 1"));
    assert_eq!(app.selected, vec![0]);
}
#[test]
fn cleanup_removes_external_mapping_filters_real_directory_and_desktop_links_and_undo_restores() {
    let f = Fixture::new();
    let mut a = f.item(&f.desktop, "desktop.lnk");
    let mut b = f.item(&f.outside, "outside.lnk");
    for i in [&mut a, &mut b] {
        i.metadata.shortcut = Some(ShortcutStatus::Missing(f.outside.join("absent")));
    }
    let paths = [a.target.clone(), b.target.clone()];
    let bytes: Vec<_> = paths
        .iter()
        .map(|p| fs::read(p.file_path().unwrap()).unwrap())
        .collect();
    let mut model = Workspace::new(Config::default(), vec![f.desktop.clone()]).unwrap();
    let directory = model
        .create_group(
            "directory".into(),
            GroupKind::Directory {
                root: f.outside.clone(),
            },
            BoxLayout::default(),
        )
        .unwrap();
    model.refresh(vec![
        snapshot(&f.desktop, vec![a]),
        snapshot(&f.outside, vec![b]),
    ]);
    model.assign_targets(&paths, 2).unwrap();
    let before = model.backup_snapshot().unwrap();
    assert_eq!(model.clean_missing_references().unwrap(), 2);
    assert_eq!(model.clean_missing_references().unwrap(), 0);
    assert!(model.config().references.is_empty());
    assert!(model.project().iter().all(|p| p.items.is_empty()));
    assert!(model.config().presentation[&7].hidden.contains(&paths[0]));
    assert!(
        model.config().presentation[&directory]
            .hidden
            .contains(&paths[1])
    );
    model.edit_display(7, DisplayEdit::ShowHidden).unwrap();
    assert_eq!(
        model
            .project()
            .iter()
            .find(|p| p.group.id == 7)
            .unwrap()
            .items
            .len(),
        1
    );
    model.restore_organization(before).unwrap();
    assert_eq!(
        model
            .project()
            .iter()
            .find(|p| p.group.id == 2)
            .unwrap()
            .items
            .len(),
        2
    );
    for (p, bytes) in paths.iter().zip(bytes) {
        assert_eq!(fs::read(p.file_path().unwrap()).unwrap(), bytes);
    }
}
#[test]
fn incomplete_scans_unreadable_unverified_and_inaccessible_targets_are_never_cleaned() {
    let f = Fixture::new();
    for state in [
        DirectoryState::Ready,
        DirectoryState::Partial("partial".into()),
        DirectoryState::Inaccessible("denied".into()),
    ] {
        let statuses = [
            ShortcutStatus::Missing(f.outside.join("gone")),
            ShortcutStatus::Unreadable("bad format".into()),
            ShortcutStatus::Unverified("network".into()),
            ShortcutStatus::Inaccessible {
                target: f.outside.join("private"),
                reason: "denied".into(),
            },
        ];
        let items: Vec<_> = statuses
            .into_iter()
            .enumerate()
            .map(|(n, s)| {
                let mut i = f.item(&f.desktop, &format!("{n}.lnk"));
                i.metadata.shortcut = Some(s);
                i
            })
            .collect();
        let mut model = Workspace::new(Config::default(), vec![f.desktop.clone()]).unwrap();
        let mut scan = snapshot(&f.desktop, items);
        scan.state = state.clone();
        model.refresh(vec![scan]);
        assert_eq!(
            model.clean_missing_references().unwrap(),
            usize::from(state == DirectoryState::Ready)
        );
        assert_eq!(fs::read_dir(&f.desktop).unwrap().count(), 4);
    }
}
#[test]
fn old_metadata_defaults_backup_hints_wait_for_scan_and_path_changes_invalidate_link_target_hints()
{
    let f = Fixture::new();
    let metadata: ItemMetadata =
        serde_json::from_str(r#"{"identity":null,"size_bytes":3,"modified_ms":null}"#).unwrap();
    assert!(metadata.shortcut.is_none());
    let mut item = f.item(&f.desktop, "before.lnk");
    item.metadata.shortcut = Some(ShortcutStatus::Missing(f.outside.join("gone")));
    let old = item.target.file_path().unwrap().to_owned();
    let next = f.desktop.join("after.lnk");
    let mut config = Config::default();
    config.assign(old.clone(), 7).unwrap();
    config.remembered.push(item.clone());
    let mut model = Workspace::new(config.clone(), vec![f.desktop.clone()]).unwrap();
    assert_eq!(model.clean_missing_references().unwrap(), 0);
    model.refresh(vec![snapshot(
        &f.desktop,
        vec![Item {
            metadata: Default::default(),
            ..item.clone()
        }],
    )]);
    assert!(
        !model
            .project()
            .iter()
            .flat_map(|p| &p.items)
            .any(Item::target_missing)
    );
    PathChanges(vec![PathChange {
        from: old,
        to: next.clone(),
        directory: false,
    }])
    .item(&mut item);
    assert_eq!(item.target.file_path(), Some(next.as_path()));
    assert!(item.metadata.shortcut.is_none());
    config.remembered[0].metadata.shortcut =
        Some(ShortcutStatus::Missing(PathBuf::from("relative")));
    assert!(config.validate().is_err());
}

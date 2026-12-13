use desktop_organizer::{
    application::{
        box_session::BoxSession,
        folder_drag::FolderDragTracker,
        ports::FileCatalog,
        workspace::{DisplayEdit, Workspace},
    },
    domain::{layout::BoxLayout, organizer::Config},
    infrastructure::catalog::FsCatalog,
};
fn model() -> (Workspace, u64, u64, u64) {
    let root =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop");
    let mut w = Workspace::new(Config::default(), vec![root.clone()]).unwrap();
    w.refresh(vec![FsCatalog.scan(&root)]);
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(2, "B".into(), BoxLayout::default())
        .unwrap();
    let child = w
        .create_folder(a, "child".into(), BoxLayout::default())
        .unwrap();
    (w, a, b, child)
}
fn bytes(w: &Workspace) -> Vec<u8> {
    serde_json::to_vec(w.config()).unwrap()
}
#[test]
fn legacy_nodes_default_visible_and_hidden_metadata_roundtrips_without_file_targets() {
    let (mut w, a, _, _) = model();
    let mut legacy = serde_json::to_value(w.config()).unwrap();
    for node in legacy["folders"].as_array_mut().unwrap() {
        node.as_object_mut().unwrap().remove("hidden");
    }
    let config: Config = serde_json::from_value(legacy.clone()).unwrap();
    config.validate().unwrap();
    assert!(config.folders.iter().all(|node| !node.hidden));
    w.set_folders_hidden(2, &[a], true).unwrap();
    let saved: Config = serde_json::from_slice(&bytes(&w)).unwrap();
    saved.validate().unwrap();
    assert!(saved.folder_hidden(a));
    assert!(
        !saved
            .presentation
            .values()
            .any(|p| p.hidden.iter().any(|t| t.file_path().is_none()))
    );
    legacy["folders"][0]["hidden"] = "true".into();
    assert!(serde_json::from_value::<Config>(legacy).is_err());
}
#[test]
fn hidden_nodes_leave_projection_and_input_but_preview_keeps_their_identity_and_hint() {
    use desktop_organizer::ui::box_view::{BoxView, Hit};
    let (mut w, a, b, _) = model();
    let roots = w.scan_roots();
    let total = w
        .project()
        .into_iter()
        .find(|p| p.group.id == 2)
        .unwrap()
        .entry_count();
    w.set_folders_hidden(2, &[a], true).unwrap();
    let p = w.project().into_iter().find(|p| p.group.id == 2).unwrap();
    assert_eq!(p.hidden_count, 1);
    assert_eq!(p.entry_count(), total - 1);
    assert_eq!(p.folders.iter().map(|f| f.id).collect::<Vec<_>>(), [b]);
    w.edit_display(2, DisplayEdit::ShowHidden).unwrap();
    for scale in [1., 1.5, 2.] {
        let mut app = BoxSession::preview("hidden".into());
        app.apply_projection(w.project().into_iter().find(|p| p.group.id == 2).unwrap());
        let index = app.folder_index(a).unwrap();
        let view = BoxView { scale };
        let rect = view.item_rect(&app, index);
        assert_eq!(
            view.hit(&app, rect.x + rect.width / 2, rect.y + rect.height / 2),
            Hit::Folder(a)
        );
        assert!(app.folder_at(index).unwrap().hidden);
        assert!(app.full_name(index).unwrap().contains("已隐藏（预览）"));
    }
    assert_eq!(w.scan_roots(), roots);
}
#[test]
fn batch_edit_is_atomic_and_hidden_state_follows_reparent_but_not_a_detached_or_reused_id() {
    let (mut w, a, b, child) = model();
    let original = bytes(&w);
    for ids in [vec![], vec![a, child], vec![a, 2], vec![a, u64::MAX]] {
        assert!(w.set_folders_hidden(2, &ids, true).is_err());
        assert_eq!(bytes(&w), original);
    }
    w.set_folders_hidden(2, &[a, a, b], true).unwrap();
    w.reparent_folder(a, Some(b), None).unwrap();
    assert!(w.config().folder_hidden(a));
    let before = bytes(&w);
    assert!(w.set_folders_hidden(2, &[a], false).is_err());
    assert_eq!(bytes(&w), before);
    w.reparent_folder(a, None, None).unwrap();
    assert!(!w.config().folder_hidden(a));
    assert!(w.config().folder_path_visible(a));
    w.remove_group(a).unwrap();
    let reused = w
        .create_folder(2, "reused".into(), BoxLayout::default())
        .unwrap();
    assert_eq!(a, reused);
    assert!(!w.config().folder_hidden(reused));
}
#[test]
fn unhide_and_reset_are_scoped_to_direct_entries_and_include_real_files() {
    let (mut w, a, _, child) = model();
    let target = w
        .project()
        .into_iter()
        .find(|p| p.group.id == 2)
        .unwrap()
        .items[0]
        .target
        .clone();
    w.edit_display(2, DisplayEdit::Hide(vec![target.clone()]))
        .unwrap();
    w.set_folders_hidden(2, &[a], true).unwrap();
    w.set_folders_hidden(a, &[child], true).unwrap();
    assert_eq!(
        w.project()
            .into_iter()
            .find(|p| p.group.id == 2)
            .unwrap()
            .hidden_count,
        2
    );
    w.edit_display(2, DisplayEdit::UnhideAll).unwrap();
    assert!(!w.config().folder_hidden(a));
    assert!(w.config().folder_hidden(child));
    assert!(
        w.project()
            .into_iter()
            .find(|p| p.group.id == 2)
            .unwrap()
            .items
            .iter()
            .any(|i| i.target == target)
    );
    w.set_folders_hidden(2, &[a], true).unwrap();
    w.reset_display(2).unwrap();
    assert!(!w.config().folder_hidden(a));
    assert!(w.config().folder_hidden(child));
    w.reset_display(a).unwrap();
    assert!(!w.config().folder_hidden(child));
}
#[test]
fn ancestor_visibility_and_preview_roundtrips_never_reactivate_old_drag_tickets() {
    let (mut w, a, _, child) = model();
    let mut tracker = FolderDragTracker::default();
    let ticket = tracker.issue(w.config(), child).unwrap();
    w.set_folders_hidden(2, &[a], true).unwrap();
    tracker.observe(w.config()).unwrap();
    assert!(!w.config().folder_path_visible(child));
    w.set_folders_hidden(2, &[a], false).unwrap();
    tracker.observe(w.config()).unwrap();
    assert!(!tracker.valid(w.config(), ticket));
    w.set_folders_hidden(2, &[a], true).unwrap();
    w.set_folders_hidden(a, &[child], true).unwrap();
    w.edit_display(2, DisplayEdit::ShowHidden).unwrap();
    assert!(w.config().folder_path_visible(a));
    assert!(!w.config().folder_path_visible(child));
    w.edit_display(a, DisplayEdit::ShowHidden).unwrap();
    assert!(w.config().folder_path_visible(child));
    let ticket = tracker.issue(w.config(), child).unwrap();
    for _ in 0..2 {
        w.edit_display(2, DisplayEdit::ShowHidden).unwrap();
        tracker.observe(w.config()).unwrap();
    }
    assert!(w.config().folder_path_visible(child));
    assert!(!tracker.valid(w.config(), ticket));
    assert!(!w.config().folder_path_visible(u64::MAX));
}
#[test]
fn backups_organization_restore_and_dissolve_keep_hidden_descendants_and_real_bytes() {
    let (mut w, a, _, child) = model();
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("test/fixtures/sample-desktop/计划.txt");
    let original = std::fs::read(&path).unwrap();
    w.assign(std::slice::from_ref(&path), child).unwrap();
    w.set_folders_hidden(a, &[child], true).unwrap();
    let saved = w.backup_snapshot().unwrap();
    w.dissolve_group(a, &[]).unwrap();
    assert_eq!(w.config().folder_parent(child), Some(2));
    assert!(w.config().folder_hidden(child));
    assert_eq!(w.config().manual.get(&path), Some(&child));
    w.restore_organization(saved.clone()).unwrap();
    assert_eq!(w.config().folder_parent(child), Some(a));
    w.set_folders_hidden(a, &[child], false).unwrap();
    w.restore_backup(saved, &[]).unwrap();
    assert!(w.config().folder_hidden(child));
    assert_eq!(w.config().manual.get(&path), Some(&child));
    assert_eq!(std::fs::read(&path).unwrap(), original);
}

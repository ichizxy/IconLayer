use desktop_organizer::{
    application::{
        folder_drag::{FolderDragTracker, FolderTicket},
        workspace::Workspace,
    },
    domain::{
        layout::BoxLayout,
        organizer::{Config, GroupKind},
    },
};
#[path = "folder_drag/geometry.rs"]
mod geometry;
fn model() -> (Workspace, u64, u64) {
    let mut w = Workspace::new(Config::default(), Vec::new()).unwrap();
    let a = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    let b = w
        .create_folder(2, "B".into(), BoxLayout::default())
        .unwrap();
    (w, a, b)
}
#[test]
fn tickets_are_exact_monotonic_and_ignore_unrelated_layout_preferences() {
    let (mut w, a, b) = model();
    let mut tracker = FolderDragTracker::default();
    let first = tracker.issue(w.config(), a).unwrap();
    assert!(tracker.valid(w.config(), first));
    for fake in [
        FolderTicket { group: b, ..first },
        FolderTicket {
            serial: first.serial + 1,
            ..first
        },
        FolderTicket {
            revision: first.revision + 1,
            ..first
        },
    ] {
        assert!(!tracker.valid(w.config(), fake));
    }
    w.set_double_click_desktop(false);
    assert!(tracker.valid(w.config(), first));
    let second = tracker.issue(w.config(), a).unwrap();
    assert!(second.serial > first.serial);
    assert!(!tracker.valid(w.config(), first));
    assert!(tracker.valid(w.config(), second));
    assert!(tracker.issue(w.config(), 2).is_err());
}
#[test]
fn hierarchy_name_and_a_b_a_changes_invalidate_old_gestures() {
    let (mut w, a, b) = model();
    let mut tracker = FolderDragTracker::default();
    let old = tracker.issue(w.config(), a).unwrap();
    w.rename_group(2, "新上级".into()).unwrap();
    assert!(!tracker.valid(w.config(), old));
    tracker.observe(w.config()).unwrap();
    w.rename_group(2, "文档".into()).unwrap();
    tracker.observe(w.config()).unwrap();
    assert!(!tracker.valid(w.config(), old));
    let old = tracker.issue(w.config(), a).unwrap();
    w.reparent_folder(a, Some(b), None).unwrap();
    tracker.observe(w.config()).unwrap();
    w.reparent_folder(a, Some(2), Some(b)).unwrap();
    tracker.observe(w.config()).unwrap();
    assert!(!tracker.valid(w.config(), old));
}
#[test]
fn deleted_and_reused_group_ids_never_revalidate_a_previous_ticket() {
    let (mut w, a, _) = model();
    let mut tracker = FolderDragTracker::default();
    let old = tracker.issue(w.config(), a).unwrap();
    w.remove_group(a).unwrap();
    tracker.observe(w.config()).unwrap();
    let reused = w
        .create_folder(2, "A".into(), BoxLayout::default())
        .unwrap();
    assert_eq!(a, reused);
    tracker.observe(w.config()).unwrap();
    assert!(!tracker.valid(w.config(), old));
    let fresh = tracker.issue(w.config(), reused).unwrap();
    assert!(tracker.valid(w.config(), fresh));
}
#[test]
fn preview_matches_atomic_commit_for_cycles_depth_and_non_virtual_destinations() {
    let (mut w, a, b) = model();
    let child = w
        .create_folder(a, "child".into(), BoxLayout::default())
        .unwrap();
    let root = std::path::absolute("test/fixtures").unwrap();
    let directory = w
        .create_group(
            "directory".into(),
            GroupKind::Directory { root },
            BoxLayout::default(),
        )
        .unwrap();
    for source in [a, b, child, 2, u64::MAX] {
        for parent in [a, b, child, 2, directory, u64::MAX] {
            for before in [None, Some(a), Some(b), Some(u64::MAX)] {
                let allowed = w
                    .config()
                    .folder_drop_allowed(source, parent, before)
                    .is_ok();
                let mut next = w.clone();
                let initial = serde_json::to_vec(next.config()).unwrap();
                let accepted = next.reparent_folder(source, Some(parent), before).is_ok();
                assert_eq!(
                    allowed, accepted,
                    "source {source}, parent {parent}, before {before:?}"
                );
                if !accepted {
                    assert_eq!(serde_json::to_vec(next.config()).unwrap(), initial);
                }
            }
        }
    }
    let mut deep = 2;
    let mut path = Vec::new();
    for i in 0..16 {
        deep = w
            .create_folder(deep, format!("depth {i}"), BoxLayout::default())
            .unwrap();
        path.push(deep);
    }
    assert!(w.config().folder_drop_allowed(a, path[13], None).is_ok());
    assert!(w.config().folder_drop_allowed(a, path[14], None).is_err());
}

use desktop_organizer::{
    application::{
        history::{SelectedItems, SelectionSnapshot, UndoHistory, UndoStep},
        workspace::Workspace,
    },
    domain::{catalog::ItemTarget, organizer::Config, preferences::FrameRate},
};

fn selection(name: &str) -> SelectionSnapshot {
    [(
        1,
        SelectedItems {
            targets: vec![ItemTarget::FileSystem(std::path::PathBuf::from(name))],
            anchor: None,
        },
    )]
    .into()
}

#[test]
fn selection_and_organization_undo_follow_one_order_and_preserve_preferences() {
    let mut history = UndoHistory::default();
    let first = selection("first");
    history
        .record_selection(SelectionSnapshot::new(), &first)
        .unwrap();
    let before = Config::default();
    let mut workspace = Workspace::new(before.clone(), Vec::new()).unwrap();
    workspace.rename_group(1, "renamed".into()).unwrap();
    history
        .record_organization(before.clone(), first.clone(), workspace.config())
        .unwrap();
    history
        .record_selection(first.clone(), &selection("second"))
        .unwrap();
    match history.latest().unwrap().unwrap() {
        UndoStep::Selection(s) => assert_eq!(s, first),
        _ => panic!("wrong order"),
    }
    history.accept_undo();
    workspace.set_animation_fps(FrameRate::Fps120);
    workspace.set_hotkey_enabled(false);
    match history.latest().unwrap().unwrap() {
        UndoStep::Organization { config, selection } => {
            assert_eq!(selection, first);
            workspace.restore_organization(*config).unwrap();
            assert_eq!(workspace.config().groups[0].name, before.groups[0].name);
            assert_eq!(
                workspace.config().preferences.animation_fps,
                FrameRate::Fps120
            );
            assert!(!workspace.config().preferences.hotkey_enabled);
        }
        _ => panic!("wrong order"),
    }
    history.accept_undo();
    assert!(matches!(history.latest().unwrap(), Some(UndoStep::Selection(s)) if s.is_empty()));
    history.accept_undo();
    assert!(history.is_empty());
    assert_eq!(history.allocated_bytes(), 0);
}

#[test]
fn noops_do_not_fill_history_and_capacity_rejects_skipping_latest_operation() {
    let mut history = UndoHistory::with_limits(2, 4096);
    let first = selection("a");
    assert!(!history.record_selection(first.clone(), &first).unwrap());
    let config = Config::default();
    assert!(
        !history
            .record_organization(config.clone(), first.clone(), &config)
            .unwrap()
    );
    for name in ["b", "c", "d"] {
        history.record_selection(selection(name), &first).unwrap();
    }
    assert_eq!(history.len(), 2);
    assert!(history.allocated_bytes() <= 4096);
    history.accept_undo();
    assert!(
        matches!(history.latest().unwrap(), Some(UndoStep::Selection(s)) if s == selection("c"))
    );
    assert!(
        history
            .record_selection(selection(&"x".repeat(5000)), &first)
            .is_err()
    );
    assert!(history.is_empty());
    assert_eq!(history.allocated_bytes(), 0);
}

#[test]
fn invalid_organization_restore_is_atomic_and_does_not_change_sources() {
    let mut workspace = Workspace::new(Config::default(), Vec::new()).unwrap();
    let before = serde_json::to_vec(workspace.config()).unwrap();
    let mut invalid = workspace.config().clone();
    invalid.groups.clear();
    assert!(workspace.restore_organization(invalid).is_err());
    assert_eq!(serde_json::to_vec(workspace.config()).unwrap(), before);
    assert!(workspace.scan_roots().is_empty());
}

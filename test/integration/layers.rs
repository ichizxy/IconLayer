use desktop_organizer::{
    application::{
        history::{SelectionSnapshot, UndoHistory},
        workspace::Workspace,
    },
    domain::{
        desktop_surface::DesktopSurface,
        layers::LayerChange,
        layout::BoxLayout,
        organizer::{Config, GroupKind},
        presentation::BoxPresentation,
    },
};

fn model() -> Workspace {
    Workspace::new(Config::default(), Vec::new()).unwrap()
}
fn encoded(config: &Config) -> Vec<u8> {
    serde_json::to_vec(config).unwrap()
}

#[test]
fn legacy_configs_keep_creation_order_and_repeated_front_back_are_noops() {
    let mut model = model();
    assert!(
        !String::from_utf8(encoded(model.config()))
            .unwrap()
            .contains("layer_order")
    );
    let reloaded: Config = serde_json::from_slice(&encoded(model.config())).unwrap();
    assert_eq!(reloaded.box_stack(), vec![1, 2, 3, 4, 5, 6, 7, 8]);
    let before = encoded(model.config());
    model.change_layer(1, LayerChange::Back).unwrap();
    model.change_layer(8, LayerChange::Forward).unwrap();
    assert_eq!(encoded(model.config()), before);
}

#[test]
fn all_four_moves_change_only_relative_order_and_reset_canonicalizes_metadata() {
    let mut model = model();
    let before = model.config().clone();
    model.change_layer(3, LayerChange::Forward).unwrap();
    assert_eq!(model.config().box_stack(), vec![1, 2, 4, 3, 5, 6, 7, 8]);
    model.change_layer(3, LayerChange::Backward).unwrap();
    assert!(model.config().layer_order.is_empty());
    model.change_layer(3, LayerChange::Front).unwrap();
    assert_eq!(model.config().box_stack(), vec![1, 2, 4, 5, 6, 7, 8, 3]);
    model.change_layer(3, LayerChange::Back).unwrap();
    assert_eq!(model.config().box_stack(), vec![3, 1, 2, 4, 5, 6, 7, 8]);
    let mut expected = before.clone();
    expected.layer_order = model.config().layer_order.clone();
    assert_eq!(encoded(model.config()), encoded(&expected));
    model.set_layer_order(Vec::new()).unwrap();
    assert_eq!(encoded(model.config()), encoded(&before));
}

#[test]
fn partial_saved_order_appends_new_boxes_and_desktop_is_not_user_reorderable() {
    let mut config = Config::default();
    config.presentation.insert(
        4,
        BoxPresentation {
            desktop: Some(DesktopSurface::default()),
            ..Default::default()
        },
    );
    config.layer_order = vec![4, 8, 1];
    config.validate().unwrap();
    let mut model = Workspace::new(config, Vec::new()).unwrap();
    assert_eq!(model.config().box_stack(), vec![8, 1, 2, 3, 5, 6, 7]);
    let original = encoded(model.config());
    assert!(model.change_layer(4, LayerChange::Front).is_err());
    assert_eq!(encoded(model.config()), original);
    let id = model
        .create_group(
            "新增".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )
        .unwrap();
    assert_eq!(model.config().box_stack().last(), Some(&id));
    assert_eq!(&model.config().box_stack()[..7], &[8, 1, 2, 3, 5, 6, 7]);
}

#[test]
fn removed_ids_are_pruned_before_id_reuse_and_invalid_requests_are_atomic() {
    let mut model = model();
    model.change_layer(8, LayerChange::Back).unwrap();
    model.remove_group(8).unwrap();
    assert!(!model.config().layer_order.contains(&8));
    let id = model
        .create_group(
            "重新创建".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )
        .unwrap();
    assert_eq!(model.config().box_stack().last(), Some(&id));
    let original = encoded(model.config());
    for order in [vec![1, 1], vec![u64::MAX], vec![1; 129]] {
        assert!(model.set_layer_order(order).is_err());
        assert_eq!(encoded(model.config()), original);
    }
    assert!(model.change_layer(u64::MAX, LayerChange::Front).is_err());
    assert_eq!(encoded(model.config()), original);
}

#[test]
fn backup_and_organization_undo_preserve_layers_geometry_membership_and_preferences() {
    let mut model = model();
    let original = model.config().clone();
    model.change_layer(2, LayerChange::Front).unwrap();
    let backup = model.backup_snapshot().unwrap();
    let reloaded: Config = serde_json::from_slice(&encoded(&backup)).unwrap();
    reloaded.validate().unwrap();
    assert_eq!(reloaded.box_stack(), model.config().box_stack());
    assert_eq!(
        reloaded.groups[1].layout.rect,
        original.groups[1].layout.rect
    );
    assert_eq!(reloaded.references, original.references);
    assert_eq!(reloaded.manual, original.manual);
    model.set_hotkey_enabled(false);
    model.restore_organization(original.clone()).unwrap();
    assert!(!model.config().preferences.hotkey_enabled);
    assert_eq!(model.config().box_stack(), original.box_stack());
    assert!(model.config().layer_order.is_empty());
}

#[test]
fn layer_noops_do_not_fill_undo_history() {
    let mut model = model();
    let mut history = UndoHistory::default();
    let before = model.config().clone();
    model.change_layer(8, LayerChange::Front).unwrap();
    assert!(
        !history
            .record_organization(before.clone(), SelectionSnapshot::new(), model.config())
            .unwrap()
    );
    model.change_layer(2, LayerChange::Front).unwrap();
    assert!(
        history
            .record_organization(before, SelectionSnapshot::new(), model.config())
            .unwrap()
    );
    assert_eq!(history.len(), 1);
}

#[test]
fn desktop_surfaces_stay_below_all_containers_despite_legacy_saved_order() {
    let mut config = Config::default();
    for id in [2, 5] {
        config.presentation.insert(
            id,
            BoxPresentation {
                desktop: Some(DesktopSurface::default()),
                ..Default::default()
            },
        );
    }
    config.layer_order = vec![8, 2, 1, 5];
    config.validate().unwrap();
    let mut model = Workspace::new(config, vec![]).unwrap();
    assert_eq!(model.config().surface_stack(), vec![2, 5, 8, 1, 3, 4, 6, 7]);
    for change in [
        LayerChange::Front,
        LayerChange::Back,
        LayerChange::Forward,
        LayerChange::Backward,
    ] {
        model.change_layer(8, change).unwrap();
        assert_eq!(&model.config().surface_stack()[..2], &[2, 5]);
        assert_eq!(
            &model.config().surface_stack()[2..],
            model.config().box_stack()
        );
    }
    let before = encoded(model.config());
    assert!(model.change_layer(2, LayerChange::Front).is_err());
    assert_eq!(encoded(model.config()), before);
    let restored: Config = serde_json::from_slice(&before).unwrap();
    assert_eq!(restored.surface_stack(), model.config().surface_stack());
}

#[test]
fn complete_surface_order_contains_each_group_once_after_add_and_remove() {
    let mut model = model();
    let desktop = model
        .create_group(
            "Desktop".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )
        .unwrap();
    let mut config = model.config().clone();
    config.presentation.insert(
        desktop,
        BoxPresentation {
            desktop: Some(DesktopSurface::default()),
            ..Default::default()
        },
    );
    model.restore_organization(config).unwrap();
    let container = model
        .create_group(
            "New box".into(),
            GroupKind::Classification,
            BoxLayout::default(),
        )
        .unwrap();
    assert_eq!(model.config().surface_stack().first(), Some(&desktop));
    assert_eq!(model.config().surface_stack().last(), Some(&container));
    model.remove_group(3).unwrap();
    let order = model.config().surface_stack();
    let unique: std::collections::BTreeSet<_> = order.iter().copied().collect();
    assert_eq!(order.len(), unique.len());
    assert_eq!(unique, model.config().groups.iter().map(|g| g.id).collect());
    assert!(!order.contains(&3));
}

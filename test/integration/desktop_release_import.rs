use super::*;
use desktop_organizer::domain::desktop_surface::NativeDesktopPosition;

fn legacy() -> (Workspace, u64) {
    let mut model = model();
    let id = model
        .release_to_desktop(
            &[item().target],
            &monitor(),
            (monitor().work.x, monitor().work.y),
        )
        .unwrap();
    let mut config = model.config().clone();
    config
        .presentation
        .get_mut(&id)
        .unwrap()
        .desktop
        .as_mut()
        .unwrap()
        .positions
        .clear();
    model.restore_organization(config).unwrap();
    (model, id)
}
fn point(monitor: &Monitor) -> NativeDesktopPosition {
    NativeDesktopPosition {
        target: item().target,
        x: monitor.work.x + 192 * monitor.dpi as i32 / 96,
        y: monitor.work.y + 200 * monitor.dpi as i32 / 96,
    }
}
#[test]
fn legacy_positions_import_once_at_each_dpi_without_changing_membership() {
    for dpi in [96, 120, 144, 192] {
        let (mut model, id) = legacy();
        let mut screen = monitor();
        screen.dpi = dpi;
        let ownership = model.config().manual.clone();
        assert!(
            model
                .import_desktop_positions(&[point(&screen)], &[screen.clone()])
                .unwrap()
        );
        let grid = model.config().presentation[&id].desktop.as_ref().unwrap();
        assert_eq!((grid.positions[0].x, grid.positions[0].y), (192, 200));
        assert_eq!(model.config().manual, ownership);
        let mut moved = point(&screen);
        moved.x += 90;
        assert!(
            !model
                .import_desktop_positions(&[moved], &[screen.clone()])
                .unwrap()
        );
        model.layout_desktops(&[screen]).unwrap();
        assert_eq!(model.config().manual, ownership);
    }
}
#[test]
fn ambiguous_or_foreign_points_do_not_seed_a_grid() {
    let (mut model, id) = legacy();
    let point = point(&monitor());
    assert!(
        !model
            .import_desktop_positions(&[point.clone(), point.clone()], &[monitor()])
            .unwrap()
    );
    let mut outside = point;
    outside.x = monitor().work.x - 1;
    assert!(
        !model
            .import_desktop_positions(&[outside], &[monitor()])
            .unwrap()
    );
    assert!(
        model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .is_empty()
    );
    let mut invalid = monitor();
    invalid.dpi = 0;
    let before = serde_json::to_value(model.config()).unwrap();
    assert!(model.import_desktop_positions(&[], &[invalid]).is_err());
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
}
#[test]
fn incomplete_snapshot_does_not_consume_legacy_position_import() {
    let (mut model, id) = legacy();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Partial("denied".into()),
        items: vec![item()],
    }]);
    assert!(
        !model
            .import_desktop_positions(&[point(&monitor())], &[monitor()])
            .unwrap()
    );
    assert!(
        model.config().presentation[&id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .is_empty()
    );
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item()],
    }]);
    assert!(
        model
            .import_desktop_positions(&[point(&monitor())], &[monitor()])
            .unwrap()
    );
}

#[test]
fn later_reflow_failure_does_not_commit_import_and_retry_remains_possible() {
    let (mut model, left_id) = legacy();
    let mut second = item();
    second.target = root().join("second.txt").into();
    model.refresh(vec![DirectorySnapshot {
        root: root(),
        state: DirectoryState::Ready,
        items: vec![item(), second.clone()],
    }]);
    let mut right = monitor();
    right.name = "right".into();
    right.work.x = 0;
    model
        .release_to_desktop(&[second.target], &right, (500, 500))
        .unwrap();
    let before = serde_json::to_value(model.config()).unwrap();
    let mut invalid_right = right.clone();
    invalid_right.dpi = 0;
    // Existing right coordinates skip import, then fail in the subsequent reflow.
    assert!(
        model
            .migrate_desktop_layout(&[point(&monitor())], &[monitor(), invalid_right])
            .is_err()
    );
    assert_eq!(serde_json::to_value(model.config()).unwrap(), before);
    assert!(
        model.config().presentation[&left_id]
            .desktop
            .as_ref()
            .unwrap()
            .positions
            .is_empty()
    );
    assert!(
        model
            .migrate_desktop_layout(&[point(&monitor())], &[monitor(), right.clone()])
            .unwrap()
    );
    let after = serde_json::to_value(model.config()).unwrap();
    assert!(
        !model
            .migrate_desktop_layout(&[point(&monitor())], &[monitor(), right])
            .unwrap()
    );
    assert_eq!(serde_json::to_value(model.config()).unwrap(), after);
}

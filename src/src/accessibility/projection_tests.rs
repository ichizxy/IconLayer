use super::*;
use crate::{
    model::{Layer, LayoutItem, ObjectKey, board::Board},
    screens::Monitor,
    shelf::{Layout, Placement, Workspace},
};

#[test]
fn panel_hit_uses_exact_rounding_and_hidden_providers_stay_stale() -> crate::AppResult<()> {
    let screen = Monitor {
        id: "left".into(),
        work: Rect {
            left: -960,
            top: -40,
            right: 0,
            bottom: 720,
        },
        dpi: 96,
    };
    let rows = [LayoutItem {
        key: Some(ObjectKey {
            identity: vec![1],
            leaf: vec![2],
        }),
        unresolved_leaf: None,
        name: "file".into(),
        kind: String::new(),
        size: None,
        modified: None,
    }];
    let mut ws = Workspace::default();
    let panel = ws.create(
        Layout::Grid,
        "一",
        Placement {
            screen: screen.id.clone(),
            x: 40,
            y: 80,
            width: 300,
            height: 220,
        },
    )?;
    let tab = ws.panels[0].active;
    let other = ws.add_tab(panel, "二")?;
    ws.move_items(&rows, &[0], Some(tab), 0)?;
    let mut board = Board::new(ws, &rows, std::slice::from_ref(&screen), false);
    let bounds = Rect {
        left: 50,
        top: 60,
        right: 1010,
        bottom: 820,
    };
    let shifted = |x, y| Point {
        x: x - screen.work.left + bounds.left,
        y: y - screen.work.top + bounds.top,
    };
    let project = |board: &Board, ids: &mut HashMap<usize, Id>, previous: Option<&Tree>| {
        let icon = |index, rect, in_panel| Icon {
            index,
            rect,
            in_panel,
            name: index.to_string(),
            native_image: None,
            layer: Layer::Cell,
            selected: false,
            focused: false,
            enabled: true,
            invokable: true,
        };
        let mut icons = vec![icon(1, bounds, false)];
        if let Some(s) = board.slot(0).filter(|_| board.visible(0)) {
            let a = shifted(s.bounds.left, s.bounds.top);
            let b = shifted(s.bounds.right, s.bounds.bottom);
            icons.push(icon(
                0,
                Rect {
                    left: a.x,
                    top: a.y,
                    right: b.x,
                    bottom: b.y,
                },
                true,
            ));
        }
        Tree::project(
            View {
                generation: 1,
                revision: 0,
                enabled: true,
                visible: true,
                caption: Some((1, bounds)),
                origin: Point {
                    x: screen.work.left,
                    y: screen.work.top,
                },
                panels: board.frames().into(),
                board: board.revision(),
                panel_enabled: true,
                icons,
            },
            bounds,
            true,
            ids,
            previous,
        )
    };
    let mut ids = HashMap::new();
    let first = project(&board, &mut ids, None);
    let before = ids[&0];
    let behind = ids[&1];
    let bounds = board.frames()[0].bounds;
    assert_eq!(first.at(shifted(bounds.left, bounds.top)), behind);
    assert_eq!(first.at(shifted(bounds.left + 10, bounds.top + 20)), ROOT);
    assert_eq!(
        first.at(shifted(bounds.left + 100, bounds.top + 20)),
        first.controls.id(Key::Tab(panel, tab)).unwrap()
    );
    let slot = board.slot(0).unwrap().icon;
    let item = shifted((slot.left + slot.right) / 2, (slot.top + slot.bottom) / 2);
    assert_eq!(first.at(item), before);
    assert!(board.cycle(panel, 1));
    assert_eq!(board.frames()[0].active, other);
    let second = project(&board, &mut ids, Some(&first));
    for key in [
        Key::Tab(panel, tab),
        Key::Tab(panel, other),
        Key::Fold(panel),
        Key::More(panel),
    ] {
        assert_eq!(
            first.controls.id(key).unwrap(),
            second.controls.id(key).unwrap()
        );
    }
    assert_eq!(second.at(item), ROOT);
    assert!(!second.enabled(before));
    // Only the second (active) tab disappears. The strip and first tab
    // survive, but neither acquires a replacement selection.
    let open = board.workspace().clone();
    let mut overlap = open.clone();
    let mut place = overlap.panels[0].placement.clone();
    place.x = board.frames()[0].tabs[1].bounds.left - screen.work.left;
    place.y -= 30;
    overlap.create(Layout::Grid, "遮挡第二页", place)?;
    board.replace(overlap, &rows);
    let partial = project(&board, &mut ids, Some(&second));
    let strip = second.controls.id(Key::Strip(panel)).unwrap();
    let a = second.controls.id(Key::Tab(panel, tab)).unwrap();
    let b = second.controls.id(Key::Tab(panel, other)).unwrap();
    let tabs = partial.controls.tabs(strip).unwrap();
    assert_eq!(tabs.children, [a]);
    assert_eq!(tabs.selected, None);
    assert!(!partial.enabled(b));
    assert_eq!(
        PanelAction::Activate(panel, other).anchor(board.frames()),
        None
    );
    board.replace(open, &rows);
    let restored = project(&board, &mut ids, Some(&partial));
    let fresh = restored.controls.id(Key::Tab(panel, other)).unwrap();
    assert_ne!(fresh, b);
    assert_eq!(restored.controls.tabs(strip).unwrap().selected, Some(fresh));
    assert!(!restored.enabled(b));
    board.set_motion(true);
    assert!(board.cycle(panel, -1));
    let entering = project(&board, &mut ids, Some(&restored));
    assert_eq!(entering.at(item), ROOT);
    assert!(!ids.contains_key(&0));
    assert!(!entering.enabled(before));
    board.tick(std::time::Duration::from_millis(240));
    let third = project(&board, &mut ids, Some(&entering));
    assert_eq!(ids[&1], behind);
    assert_ne!(ids[&0], before);
    assert!(!third.enabled(before));
    assert_eq!(third.at(item), ids[&0]);
    // A fully occluded strip cannot be selected through a retained ID.
    let mut ws = board.workspace().clone();
    let place = ws.panels[0].placement.clone();
    let cover = ws.create(Layout::Grid, "遮挡", place)?;
    board.set_motion(false);
    board.replace(ws, &rows);
    let covered = project(&board, &mut ids, Some(&third));
    assert!(covered.controls.id(Key::Fold(cover)).is_some());
    assert!(!covered.enabled(third.controls.id(Key::Tab(panel, tab)).unwrap()));
    assert_eq!(
        PanelAction::Activate(panel, tab).anchor(board.frames()),
        None
    );
    Ok(())
}

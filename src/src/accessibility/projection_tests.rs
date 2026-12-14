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
    let project = |board: &Board, ids: &mut HashMap<usize, Id>| {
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
                panels: board.frames().to_vec(),
                icons,
            },
            bounds,
            true,
            ids,
        )
    };
    let mut ids = HashMap::new();
    let first = project(&board, &mut ids);
    let before = ids[&0];
    let behind = ids[&1];
    let bounds = board.frames()[0].bounds;
    assert_eq!(first.at(shifted(bounds.left, bounds.top)), behind);
    assert_eq!(first.at(shifted(bounds.left + 100, bounds.top + 20)), ROOT);
    let slot = board.slot(0).unwrap().icon;
    let item = shifted((slot.left + slot.right) / 2, (slot.top + slot.bottom) / 2);
    assert_eq!(first.at(item), before);
    assert!(board.cycle(panel, 1));
    assert_eq!(board.frames()[0].active, other);
    let second = project(&board, &mut ids);
    assert_eq!(second.at(item), ROOT);
    assert!(!second.enabled(before));
    board.set_motion(true);
    assert!(board.cycle(panel, -1));
    let entering = project(&board, &mut ids);
    assert_eq!(entering.at(item), ROOT);
    assert!(!ids.contains_key(&0));
    assert!(!entering.enabled(before));
    board.tick(std::time::Duration::from_millis(240));
    let third = project(&board, &mut ids);
    assert_eq!(ids[&1], behind);
    assert_ne!(ids[&0], before);
    assert!(!third.enabled(before));
    assert_eq!(third.at(item), ids[&0]);
    Ok(())
}

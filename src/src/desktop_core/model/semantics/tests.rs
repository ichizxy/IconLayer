use super::*;
use crate::{
    model::{Layer, LayoutAction, LayoutItem, ObjectKey, Screen, board::Board},
    screens::Monitor,
    shelf::{Layout, Placement, Workspace},
};

fn row(id: u8) -> LayoutItem {
    LayoutItem {
        key: Some(ObjectKey {
            identity: vec![id],
            leaf: vec![id + 1],
        }),
        unresolved_leaf: None,
        name: "file".into(),
        kind: String::new(),
        size: None,
        modified: None,
    }
}

fn icon(index: usize, rect: Rect, in_panel: bool) -> Icon {
    Icon {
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
    }
}

#[test]
fn hit_rank_never_reorders_reading_and_remap_only_keeps_known_identities() {
    let bounds = Rect {
        left: -110,
        top: -89,
        right: -20,
        bottom: -10,
    };
    let point = bounds.middle();
    let view = |layer| View {
        generation: 1,
        revision: 0,
        enabled: true,
        visible: true,
        caption: None,
        viewport: Viewport {
            bounds,
            origin: Point::default(),
        },
        panels: Arc::default(),
        board: 0,
        panel_enabled: false,
        icons: vec![
            Icon {
                native_image: Some(bounds),
                ..icon(1, bounds, false)
            },
            Icon {
                layer,
                selected: true,
                focused: true,
                ..icon(0, bounds, false)
            },
        ],
    };
    let mut next = 1..;
    let mut ids = Ids::default();
    let mut project = |view, ids: &mut Ids, previous: Option<&Tree>| {
        Tree::project(view, true, ids, previous, || next.next().unwrap())
    };
    let compact = project(view(Layer::Front), &mut ids, None);
    let (image, label) = (compact.icon_ids()[0], compact.icon_ids()[1]);
    assert_eq!(compact.hit(point), Some(image));
    assert_eq!(
        compact.hit(Point {
            x: bounds.right,
            ..point
        }),
        None
    );
    assert_eq!(compact.focus(), Some(label));
    assert!(compact.selected().eq([label]));
    assert_eq!(compact.navigate(image, Direction::NextSibling), Some(label));
    let unfolded = project(view(Layer::Unfolded), &mut ids, Some(&compact));
    assert_eq!(unfolded.children(), compact.children());
    assert_eq!(unfolded.hit(point), Some(label));
    let mut caption = view(Layer::Front);
    caption.caption = Some((0, bounds));
    let caption = project(caption, &mut ids, Some(&unfolded));
    assert_eq!(caption.hit(point), Some(label));

    ids.remap(&[Some(1), None]);
    let mut rescan = view(Layer::Front);
    rescan.generation += 1;
    let after = project(rescan, &mut ids, Some(&caption));
    assert_eq!(after.item(image).unwrap().index, 0);
    assert_eq!(after.focus(), Some(image));
    assert!(!after.contains(label));
    assert_eq!(after.bounds(label), None);
    assert_eq!(after.navigate(label, Direction::Parent), None);
}

#[test]
fn capture_shares_frames_and_tracks_clipped_controls_at_scaled_negative_coordinates()
-> crate::AppResult<()> {
    use Direction::*;
    let monitor = Monitor {
        id: "left".into(),
        work: Rect {
            left: -1800,
            top: -300,
            right: 0,
            bottom: 780,
        },
        dpi: 144,
    };
    let mut desktop = Desktop::listed(vec![row(1), row(2)], Default::default());
    desktop.reflow(vec![Screen {
        id: monitor.id.clone(),
        work: monitor.work,
        physical_dpi: monitor.dpi,
        dpi: monitor.dpi,
        line_px: 24,
        labels: vec![vec!["A".into()], vec!["B".into()]],
        checkboxes: false,
    }])?;
    let mut ws = Workspace::default();
    let place = Placement {
        screen: monitor.id.clone(),
        x: 80,
        y: 80,
        width: 420,
        height: 260,
    };
    let panel = ws.create(Layout::List, "A", place.clone())?;
    let tab = ws.panels[0].active;
    let other = ws.add_tab(panel, "B")?;
    ws.move_items(desktop.layout_items(), &[0, 1], Some(tab), 0)?;
    ws.activate(tab)?;
    desktop.install_board(ws.clone(), std::slice::from_ref(&monitor), false);
    desktop.select_item(0);
    let viewport = Viewport {
        origin: Point {
            x: monitor.work.left,
            y: monitor.work.top,
        },
        bounds: Rect {
            left: -1300,
            top: -650,
            right: 500,
            bottom: 430,
        },
    };
    let screen = |p: Point| Point {
        x: p.x + 500,
        y: p.y - 350,
    };
    let capture = |d: &Desktop, enabled, previous: Option<&Tree>| {
        let host = Host {
            generation: 1,
            revision: d.revision(),
            enabled,
            visible: true,
            panel_enabled: true,
        };
        View::capture(d, viewport, host, previous.map(Tree::view), |i| Item {
            name: d.display_name(i).into(),
            enabled: i == 0,
            invokable: false,
        })
    };
    let mut next = 1..;
    let mut ids = Ids::default();
    let mut project = |view, previous: Option<&Tree>| {
        Tree::project(view, true, &mut ids, previous, || next.next().unwrap())
    };
    let open = project(capture(&desktop, true, None), None);
    let same = capture(&desktop, true, Some(&open));
    assert!(Arc::ptr_eq(&same.panels, &open.view().panels));
    assert!(open.unchanged(&same, true));
    assert!(!open.unchanged(&same, false));
    let (first, second) = (open.icon_ids()[0], open.icon_ids()[1]);
    assert_eq!(open.focus(), Some(first));
    assert!(open.selected().eq([first]));
    assert_eq!(open.item(first).unwrap().name, "A");
    assert!(open.enabled(first) && !open.item(first).unwrap().invokable);
    assert!(open.contains(second) && !open.enabled(second));
    let strip = open.controls().id(Key::Strip(panel)).unwrap();
    let a = open.controls().id(Key::Tab(panel, tab)).unwrap();
    let b = open.controls().id(Key::Tab(panel, other)).unwrap();
    assert_eq!(open.navigate(ROOT, FirstChild), Some(first));
    assert_eq!(open.navigate(second, NextSibling), Some(strip));
    assert_eq!(open.navigate(strip, FirstChild), Some(a));
    assert_eq!(open.navigate(strip, LastChild), Some(b));
    assert_eq!(open.navigate(b, PreviousSibling), Some(a));
    assert_eq!(open.navigate(a, Parent), Some(strip));
    assert_eq!(open.navigate(b, NextSibling), None);
    assert!(open.enabled(a) && !open.is_root_child(a));

    // Cover the active tab's old centre and part of both list rows.
    let centre = desktop.board.frames()[0].tabs[0].bounds.middle();
    let cover = ws.create(
        Layout::Grid,
        "cover",
        Placement {
            x: (centre.x - monitor.work.left) * 96 / monitor.dpi as i32,
            y: place.y / 2,
            ..place
        },
    )?;
    desktop.set_workspace(ws);
    assert_eq!(desktop.board.hit(centre).unwrap().panel, cover);
    let partial = project(capture(&desktop, true, Some(&open)), Some(&open));
    assert_eq!(partial.icon_ids(), [first, second]);
    assert_eq!(partial.focus(), Some(first));
    assert!(!partial.contains(b));
    let anchor = PanelAction::Activate(panel, tab)
        .anchor(desktop.board.frames())
        .unwrap();
    assert_ne!(anchor, centre);
    assert_eq!(partial.hit(screen(anchor)), Some(a));
    assert!(partial.bounds(a).unwrap().contains(screen(anchor)));
    let target = desktop.board.target(0).unwrap();
    assert_eq!(partial.bounds(first), Some(viewport.project(target.bounds)));
    assert_ne!(partial.bounds(first), open.bounds(first));
    assert_eq!(partial.hit(screen(target.anchor)), Some(first));
    let disabled = project(capture(&desktop, false, Some(&partial)), Some(&partial));
    assert_eq!(disabled.focus(), None);
    assert!(
        [ROOT, first, a]
            .iter()
            .all(|&id| disabled.contains(id) && !disabled.enabled(id))
    );
    desktop.apply(LayoutAction::Visible)?;
    let hidden = project(capture(&desktop, true, Some(&disabled)), Some(&disabled));
    assert!(hidden.children().is_empty());
    assert_eq!(hidden.focus(), Some(ROOT));
    assert!(!hidden.contains(first) && !hidden.contains(a));
    Ok(())
}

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
    let rows = [row(1)];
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
    let mut next = 1..;
    let mut project = |board: &Board, ids: &mut Ids, previous: Option<&Tree>| {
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
                viewport: Viewport {
                    bounds,
                    origin: Point {
                        x: screen.work.left,
                        y: screen.work.top,
                    },
                },
                panels: board.frames().into(),
                board: board.revision(),
                panel_enabled: true,
                icons,
            },
            true,
            ids,
            previous,
            || next.next().unwrap(),
        )
    };
    let mut ids = Ids::default();
    let first = project(&board, &mut ids, None);
    let before = ids.icons[&0];
    let behind = ids.icons[&1];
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
    assert!(!ids.icons.contains_key(&0));
    assert!(!entering.enabled(before));
    board.tick(std::time::Duration::from_millis(240));
    let third = project(&board, &mut ids, Some(&entering));
    assert_eq!(ids.icons[&1], behind);
    assert_ne!(ids.icons[&0], before);
    assert!(!third.enabled(before));
    assert_eq!(third.at(item), ids.icons[&0]);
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

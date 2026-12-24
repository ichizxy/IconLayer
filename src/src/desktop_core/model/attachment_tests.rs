use super::*;
use crate::{
    AppResult,
    screens::Monitor,
    shelf::{Layout, Placement, Workspace},
};
use std::time::Duration;

const PLAIN: Mods = Mods {
    ctrl: false,
    shift: false,
};

fn pt(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn monitors() -> [Monitor; 2] {
    [
        Monitor {
            id: "main".into(),
            work: Rect {
                left: 0,
                top: 0,
                right: 1440,
                bottom: 900,
            },
            dpi: 144,
        },
        Monitor {
            id: "left".into(),
            work: Rect {
                left: -1200,
                top: -40,
                right: 0,
                bottom: 800,
            },
            dpi: 96,
        },
    ]
}

fn screens(items: &[LayoutItem]) -> Vec<Screen> {
    monitors()
        .into_iter()
        .map(|m| Screen {
            id: m.id,
            work: m.work,
            physical_dpi: m.dpi,
            dpi: m.dpi,
            checkboxes: true,
            line_px: px(m.dpi, 24),
            labels: items
                .iter()
                .map(|r| vec!["Fi".into(), r.name[2..].into()])
                .collect(),
        })
        .collect()
}

fn desktop(count: usize, grid: bool, auto: bool) -> AppResult<Desktop> {
    let rows = (0..count)
        .map(|n| LayoutItem {
            key: Some(ObjectKey {
                identity: n.to_le_bytes().to_vec(),
                leaf: format!("File{n}.txt").into_bytes(),
            }),
            unresolved_leaf: None,
            name: format!("file{n}.txt"),
            kind: String::new(),
            modified: None,
            size: None,
        })
        .collect::<Vec<_>>();
    let native = NativeLayout {
        icon: 74,
        step: pt(115, 150),
        grid,
        auto,
        points: (0..count as i32)
            .map(|id| Some(pt(20 + id / 5 * 115, 7 + id % 5 * 150)))
            .collect(),
    };
    let mut d = Desktop::listed_native(rows, native)?;
    d.reflow(screens(d.layout_items()))?;
    Ok(d)
}

fn placement() -> Placement {
    Placement {
        screen: "left".into(),
        x: 100,
        y: 120,
        width: 364,
        height: 234,
    }
}

fn workspace(d: &Desktop, ids: &[usize]) -> AppResult<Workspace> {
    let mut ws = Workspace::default();
    let id = ws.create(Layout::Grid, "研究", placement())?;
    let tab = ws.panel(id).unwrap().active;
    ws.move_items(d.layout_items(), ids, Some(tab), 0)?;
    Ok(ws)
}

fn ghosts(d: &Desktop) -> Vec<Frame> {
    d.frames().into_iter().filter(|f| f.ghost).collect()
}

#[test]
fn display_projection_avoids_only_new_desktop_ink_without_editing_either_home() -> AppResult<()> {
    let rows = desktop(1, false, false)?.layout_items().to_vec();
    let mut screen = screens(&rows).remove(0);
    screen.dpi = 96;
    screen.physical_dpi = 96;
    let monitor = Monitor {
        id: screen.id.clone(),
        work: screen.work,
        dpi: 96,
    };
    for (x, deliberate) in [(730, false), (550, true)] {
        let mut d = Desktop::listed_native(
            rows.clone(),
            NativeLayout {
                icon: 48,
                step: pt(80, 106),
                grid: false,
                auto: false,
                points: vec![Some(pt(x, 360))],
            },
        )?;
        d.reflow(vec![screen.clone()])?;
        let mut ws = Workspace::default();
        ws.create(
            Layout::Grid,
            "资料",
            Placement {
                screen: screen.id.clone(),
                x: 400,
                y: 300,
                width: 300,
                height: 200,
            },
        )?;
        d.install_board(ws.clone(), std::slice::from_ref(&monitor), false);
        let initial = d.board.frames()[0].bounds;
        let cell = d.icon_frame(0).icon;
        assert_eq!(initial.overlaps(cell), deliberate);
        let homes = d.record();
        let mut next = screen.clone();
        next.dpi = 144;
        next.physical_dpi = 144;
        d.reflow(vec![next.clone()])?;
        let now = d.board.frames()[0].bounds;
        let icon = d.icon_frame(0).icon;
        assert_eq!(now.overlaps(icon), deliberate);
        if deliberate {
            assert_eq!(now.left, 325);
        } else {
            assert_eq!(now.right, d.desktop_ink(0).left);
            assert_eq!(d.hit(icon.middle()), Some(0));
            d.board.move_to(now.middle());
            assert_eq!(d.board.frames()[0].bounds, now);
            d.reflow(vec![next.clone()])?;
            assert_eq!(d.board.frames()[0].bounds, now);
        }
        assert_eq!(d.record(), homes);
        assert_eq!(d.board.workspace(), &ws);
        let positions = codec::encode(&d.display_positions()?, 1)?;
        let overlay = crate::shelf::codec::encode_display(&d.board.workspace().display_layout())?;
        d.reflow(vec![screen.clone()])?;
        assert_eq!(d.board.frames()[0].bounds, initial);
        assert_eq!(d.icon_frame(0).icon, cell);
        d.reflow(vec![next])?;
        d.restore_display(
            codec::decode_archive(&positions)?,
            crate::shelf::codec::decode_display(&overlay)?,
        )?;
        assert_eq!(d.board.frames()[0].bounds, now);
        assert_eq!(d.board.workspace(), &ws);
        assert_eq!(d.hit(icon.middle()) == Some(0), !deliberate);
    }
    Ok(())
}

#[test]
fn previous_caption_overlap_does_not_allow_a_newly_hidden_image() -> AppResult<()> {
    let rows = desktop(1, false, false)?.layout_items().to_vec();
    let mut screen = screens(&rows).remove(0);
    screen.work.right = 2560;
    screen.work.bottom = 1410;
    screen.dpi = 96;
    screen.physical_dpi = 96;
    let monitor = Monitor {
        id: screen.id.clone(),
        work: screen.work,
        dpi: 96,
    };
    let mut d = Desktop::listed_native(
        rows,
        NativeLayout {
            icon: 74,
            step: pt(115, 150),
            grid: false,
            auto: false,
            points: vec![Some(pt(1200, 210))],
        },
    )?;
    d.reflow(vec![screen.clone()])?;
    let mut ws = Workspace::default();
    let panel = ws.create(
        Layout::Grid,
        "资料",
        Placement {
            screen: screen.id.clone(),
            x: 1107,
            y: 293,
            width: 719,
            height: 418,
        },
    )?;
    ws.panel_mut(panel).unwrap().style.auto_collapse = true;
    d.install_board(ws, &[monitor], false);
    let original = d.board.frames()[0].bounds;
    let ink = d.desktop_ink(0);
    assert!(original.overlaps(ink));
    assert!(!original.overlaps(d.icon_frame(0).icon));
    screen.work.bottom = 1394;
    screen.dpi = 144;
    screen.physical_dpi = 144;
    d.reflow(vec![screen])?;
    let adjusted = d.board.frames()[0].bounds;
    assert!(!adjusted.overlaps(d.desktop_ink(0)));
    assert_eq!(d.hit(d.icon_frame(0).icon.middle()), Some(0));
    d.board.tick(Duration::from_secs(1));
    let grip = d.board.frames()[0].grip;
    assert!(d.board.frames()[0].collapsed);
    assert_eq!((grip.left, grip.top), (adjusted.left, adjusted.top));
    d.board.move_to(grip.middle());
    assert_eq!(d.board.frames()[0].bounds, adjusted);
    assert_eq!(d.board.hit(grip.middle()).unwrap().panel, panel);
    Ok(())
}

#[test]
fn one_projection_for_labels_pointer_keyboard_and_hidden_tabs() -> AppResult<()> {
    let mut d = desktop(4, true, false)?;
    let homes = d.cells.clone();
    let mut ws = workspace(&d, &[0, 1])?;
    let panel = ws.panels[0].id;
    let first = ws.panels[0].active;
    let other = ws.add_tab(panel, "第二页")?;
    ws.move_items(d.layout_items(), &[2], Some(other), 0)?;
    ws.activate(first)?;
    d.install_board(ws, &monitors(), false);
    assert_eq!(
        d.frames().iter().map(|f| f.id).collect::<Vec<_>>(),
        [3, 0, 1]
    );
    assert_eq!(d.hit(d.center(homes[0])), None);
    assert_eq!(d.icon_frame(2).icon, Rect::default());
    let f = d.icon_frame(0);
    let slot = d.board.slot(0).unwrap();
    assert_eq!(
        (f.icon, f.dpi, f.image_size, f.bounds),
        (slot.icon, 96, slot.image_size, slot.bounds)
    );
    assert!(f.checkbox.is_none());
    assert_eq!(d.screen(0).id, "left");
    assert_eq!(f.lines, ["File0.txt"]);
    d.set_labels(&LabelFont::default(), false, |_| unreachable!())?;
    assert!(d.on_label(0, f.label.middle()));
    assert!(d.icon_frame(3).lines.is_empty());
    d.move_to(f.icon.middle());
    assert!(d.icon_frame(0).hot);
    d.key(Key::Home, PLAIN);
    assert_eq!(d.focus(), Some(0));
    assert_eq!(d.context_point(), Some(d.icon_frame(0).icon.middle()));
    d.key(
        Key::Right,
        Mods {
            shift: true,
            ..PLAIN
        },
    );
    assert!(d.selection().eq([0, 1]));
    assert!(!d.find_prefix("file2", false));
    assert!(d.board.cycle(panel, 1));
    d.sync_board();
    assert!(d.selection().next().is_none());
    assert_eq!((d.focus(), d.selection_anchor()), (None, None));
    d.select_item(0);
    d.set_selected(1, true);
    d.focus_item(0);
    assert_eq!(d.focus(), None);
    assert!(d.selection().next().is_none());
    d.key(Key::All, PLAIN);
    assert!(d.selection().eq([2, 3]));
    let mut ws = d.board.workspace().clone();
    ws.panels[0].style.labels = false;
    d.set_workspace(ws.clone());
    let no_name = d.icon_frame(2);
    assert!(no_name.lines.is_empty() && !d.on_label(2, no_name.label.middle()));
    assert_eq!(no_name.icon.middle().x, no_name.label.left);
    ws.panels[0].collapsed = true;
    d.set_workspace(ws);
    assert!(d.selection().eq([3]));
    assert_eq!(d.visible_indices(), [3]);
    d.apply(LayoutAction::Visible)?;
    assert!(d.frames().is_empty() && d.visible_indices().is_empty());
    assert_eq!(d.hit(d.center(homes[3])), None);
    d.apply(LayoutAction::Visible)?;
    d.set_workspace(Workspace::default());
    assert_eq!(d.cells, homes);
    assert_eq!(d.hit(d.center(homes[0])), Some(0));
    Ok(())
}

#[test]
fn partial_cover_moves_the_menu_anchor_but_not_the_reading_column() -> AppResult<()> {
    let mut d = desktop(3, true, false)?;
    let mut ws = workspace(&d, &[0, 1, 2])?;
    ws.convert(ws.panels[0].id, Layout::List)?;
    d.install_board(ws.clone(), &monitors(), false);
    let middle = d.icon_frame(1).icon;
    let centre = middle.middle();
    let screen = monitors()[1].work;
    let cover = ws.create(
        Layout::Grid,
        "遮挡",
        Placement {
            x: centre.x - screen.left,
            y: middle.top - screen.top,
            ..placement()
        },
    )?;
    ws.panel_mut(cover).unwrap().collapsed = true;
    d.set_workspace(ws);
    assert_eq!(d.board.hit(centre).unwrap().panel, cover);
    assert_eq!(d.visible_indices(), [0, 1, 2]);
    d.key(Key::Home, PLAIN);
    assert_eq!(d.focus(), Some(0));
    d.key(
        Key::End,
        Mods {
            shift: true,
            ..PLAIN
        },
    );
    assert!(d.selection().eq([0, 1, 2]));
    d.key(Key::Up, PLAIN);
    assert_eq!(d.focus(), Some(1));
    let point = d.context_point().unwrap();
    assert!(middle.contains(point) && point.x < centre.x);
    assert_eq!(d.hit(point), Some(1));
    Ok(())
}

#[test]
fn covered_cells_and_covered_slots_do_not_leak_commands_or_marquee() -> AppResult<()> {
    let mut d = desktop(4, true, false)?;
    let ws = workspace(&d, &[0])?;
    d.install_board(ws.clone(), &monitors(), false);
    let slot = d.icon_frame(0).icon.middle();
    let ordinary = d.icon_frame(1).icon.middle();
    d.key(Key::All, PLAIN);
    let mut over = ws.clone();
    over.create(Layout::Grid, "前景", placement())?;
    over.create(
        Layout::Grid,
        "遮挡",
        Placement {
            screen: "main".into(),
            x: 0,
            y: 70,
            width: 180,
            // Include the final row of text inside the straight edge,
            // not the exposed bottom-left rounded corner.
            height: 148,
        },
    )?;
    d.install_board(over, &monitors(), false);
    let covered = d.icon_frame(1);
    assert!(!d.board.exposed(covered.icon) && !d.board.exposed(covered.label));
    for p in [slot, ordinary] {
        assert_eq!(d.hit(p), None);
        d.down(p, PLAIN);
        d.move_to(pt(640, 690));
        assert!(d.marquee().is_none());
    }
    assert_eq!(d.visible_indices(), [2, 3]);
    assert!(d.selection().eq([2, 3]));
    assert!(!d.find_prefix("file1", false));
    d.key(Key::Home, PLAIN);
    assert!(d.selection().eq([2]));
    d.down(pt(1000, 800), PLAIN);
    d.up(pt(-1200, -40));
    assert!(d.selection().eq([2, 3]));
    d.set_workspace(ws);
    d.down(pt(-1160, 35), PLAIN);
    d.up(pt(-700, 410));
    assert!(d.selection().eq([0]));
    assert_eq!(d.hit(slot), Some(0));
    Ok(())
}

#[test]
fn viewport_changes_retire_focus_and_keep_real_slot_indices() -> AppResult<()> {
    let mut d = desktop(24, true, false)?;
    let all: Vec<_> = (0..24).collect();
    let ws = workspace(&d, &all)?;
    d.install_board(ws, &monitors(), false);
    let n = d.frames().len();
    assert!((1..24).contains(&n));
    let first = d.icon_frame(0).icon.middle();
    d.right_down(first);
    d.up(first);
    assert!(d.selection().eq([0]));
    assert!(d.board.wheel(first, -10));
    d.sync_board();
    assert_eq!(d.focus(), None);
    assert!(d.selection().next().is_none());
    assert!(!d.can_target(0) && !d.find_prefix("file0", false));
    let visible = d.visible_indices();
    d.key(Key::All, PLAIN);
    assert_eq!(d.selection().count(), visible.len());
    assert!(
        visible
            .iter()
            .all(|&id| d.hit(d.board.target(id).unwrap().anchor) == Some(id))
    );
    Ok(())
}

#[test]
fn shelf_drop_is_logical_only_and_rejects_unresolved_items_atomically() -> AppResult<()> {
    let mut d = desktop(4, true, false)?;
    let homes = d.cells.clone();
    let ws = workspace(&d, &[1])?;
    let tab = ws.panels[0].active;
    d.install_board(ws, &monitors(), false);
    let to = d.icon_frame(1).icon.middle();
    d.down(d.center(homes[0]), PLAIN);
    assert!(!d.shelf_drag(to));
    d.move_to(to);
    assert!(d.shelf_drag(to));
    d.drop_feedback(Some(to), true);
    assert!(d.board.hint().is_some());
    d.drop_feedback(None, true);
    assert!(d.board.hint().is_none() && ghosts(&d).is_empty());
    d.drop_feedback(Some(to), true);
    assert_eq!(ghosts(&d).len(), 1);
    d.drop_shelf(to)?;
    assert_eq!(d.board.owner(0), Some(tab));
    assert_eq!(d.cells, homes);
    assert!(!d.dragging() && d.board.hint().is_none() && ghosts(&d).is_empty());
    d.drop_feedback(Some(to), false);
    assert!(d.board.hint().is_none() && !d.shelf_drag(to));
    d.drop_feedback(None, false);
    Arc::make_mut(&mut d.items)[3].key = None;
    let before = d.board.workspace().clone();
    d.down(d.center(homes[3]), PLAIN);
    d.move_to(to);
    assert!(d.drop_shelf(to).is_err());
    assert_eq!(*d.board.workspace(), before);
    assert!(!d.dragging() && d.board.hint().is_none() && ghosts(&d).is_empty());
    Ok(())
}

#[test]
fn dock_drag_tracks_pressed_pixels_across_fold_seam_and_reentry() -> AppResult<()> {
    let mut d = desktop(4, false, false)?;
    let mut ws = workspace(&d, &[0, 1])?;
    let id = ws.panels[0].id;
    ws.convert(id, Layout::Dock)?;
    let style = &mut ws.panels[0].style;
    style.auto_collapse = true;
    style.delay_ms = 240;
    style.zoom = 60;
    d.install_board(ws, &monitors(), true);
    d.move_to(d.icon_frame(0).icon.middle());
    d.board.tick(Duration::from_millis(200));
    d.sync_board();
    d.select_item(0);
    d.set_selected(1, true);
    let icons = [0, 1].map(|i| d.icon_frame(i).icon);
    let home = d.cells.clone();
    let grip = pt(icons[0].left + 12, icons[0].top + 22);
    d.down(grip, PLAIN);
    d.move_to(pt(-200, 250));
    d.board.tick(Duration::from_millis(500));
    d.sync_board();
    assert!(d.board.frames()[0].collapsed);
    assert_eq!(d.drag_icon(), Some(icons[0]));
    assert_eq!(d.icon_frame(0).icon, Rect::default());
    assert!(d.selection().eq([0, 1]));
    assert_eq!(d.selection_anchor(), Some(0));
    let folder = d.center(home[2]);
    assert!(!d.shelf_drag(folder));
    d.drop_feedback(Some(folder), true);
    assert!(ghosts(&d).is_empty() && d.icon_frame(2).hot);
    d.drop_feedback(None, true);
    for x in -12..=12 {
        let p = pt(x, 250);
        d.drop_feedback(Some(p), true);
        let frames = ghosts(&d);
        assert_eq!(frames.len(), 2);
        for (f, r) in frames.iter().zip(icons) {
            assert_eq!(
                (f.icon.left, f.icon.top),
                (r.left + x - grip.x, r.top + 250 - grip.y)
            );
            assert_eq!(f.icon.right - f.icon.left, r.right - r.left);
        }
    }
    let end = pt(720, 460);
    d.drop_feedback(Some(end), true);
    let projected = ghosts(&d);
    assert!(d.shelf_drag(end));
    d.drop_shelf(end)?;
    assert_eq!(projected.len(), 2);
    for (i, frame) in projected.iter().enumerate() {
        assert_eq!(d.board.owner(i), None);
        assert_eq!(d.icon_frame(i).icon.middle(), frame.icon.middle());
    }
    assert_eq!(d.cells[2..], home[2..]);
    assert!(ghosts(&d).is_empty() && !d.dragging());
    Ok(())
}

fn arriving(count: usize, animate: bool) -> AppResult<Desktop> {
    let mut d = desktop(count + 1, true, false)?;
    let mut ws = workspace(&d, &[])?;
    let tab = ws.panels[0].active;
    ws.add_tab(ws.panels[0].id, "另页")?;
    ws.activate(tab)?;
    d.install_board(ws, &monitors(), animate);
    let to = d.board.frames()[0].content.middle();
    d.select_item(1);
    for id in 0..count {
        d.set_selected(id, true);
    }
    d.down(d.icon_frame(1).icon.middle(), PLAIN);
    d.move_to(to);
    d.drop_shelf(to)?;
    Ok(d)
}

#[test]
fn animated_drop_selects_only_the_arriving_viewport_without_blocking_motion() -> AppResult<()> {
    for animate in [true, false] {
        let mut d = arriving(20, animate)?;
        let frame = &d.board.frames()[0];
        let ids: Vec<_> = frame.slots.iter().map(|s| s.id).collect();
        assert!((2..20).contains(&ids.len()));
        if animate {
            d.board.tick(Duration::from_millis(1));
            d.sync_board();
            assert!(d.board.slot(1).unwrap().alpha > 0);
            assert!(!d.can_target(1));
            assert!(d.selection().next().is_none());
            assert_eq!((d.focus(), d.selection_anchor()), (None, None));
            assert_eq!(d.visible_indices(), [20]);
            d.board.tick(Duration::from_millis(60));
            d.sync_board();
            assert!(d.board.animating());
        }
        assert!(d.selection().eq(ids));
        assert_eq!((d.focus(), d.selection_anchor()), (Some(1), Some(1)));
        let p = d.icon_frame(1).icon.middle();
        assert!(d.board.wheel(p, -20));
        d.sync_board();
        d.board.tick(Duration::from_secs(1));
        d.sync_board();
        assert!(d.can_target(19));
        assert!(d.selection().next().is_none());
    }
    Ok(())
}

#[test]
fn arriving_selection_never_replays_after_reselection_clear_tab_or_rescan() -> AppResult<()> {
    let original = arriving(2, true)?;
    let settle = |mut d: Desktop| {
        d.board.tick(Duration::from_secs(1));
        d.sync_board();
        assert!(d.can_target(0));
        d.selection().collect::<Vec<_>>()
    };
    let mut d = original.clone();
    d.key(Key::Escape, PLAIN);
    assert!(settle(d).is_empty());
    let mut d = original.clone();
    let other = d.icon_frame(2).icon.middle();
    d.down(other, PLAIN);
    d.up(other);
    assert_eq!(settle(d), [2]);
    let mut d = original.clone();
    d.set_selected(2, true);
    assert_eq!(settle(d), [2]);
    let mut d = original.clone();
    let panel = d.board.frames()[0].id;
    for _ in 0..2 {
        assert!(d.board.cycle(panel, 1));
        d.sync_board();
    }
    assert!(settle(d).is_empty());
    let mut d = original;
    let mut rows = d.layout_items().to_vec();
    rows.swap(0, 2);
    let map = [Some(2), Some(1), Some(0)];
    let mut next = d.relisted(rows, &map)?;
    next.reflow(screens(next.layout_items()))?;
    d.replace(next, &map)?;
    assert!(settle(d).is_empty());
    Ok(())
}

#[test]
fn mixed_selection_auto_and_grid_release_keep_the_grip_and_cancel_cleanly() -> AppResult<()> {
    for auto in [false, true] {
        let mut d = desktop(4, true, auto)?;
        let home = d.cells.clone();
        let ws = workspace(&d, &[0])?;
        d.install_board(ws.clone(), &monitors(), false);
        let end = pt(740, 380);
        d.select_item(1);
        d.set_selected(0, true);
        let from = d.icon_frame(0).icon.middle();
        d.right_down(from);
        d.move_to(end);
        assert!(d.shelf_drag(end));
        assert_eq!(ghosts(&d).len(), 2);
        d.cancel();
        assert_eq!(d.cells, home);
        assert_eq!(*d.board.workspace(), ws);
        assert!(ghosts(&d).is_empty() && d.board.hint().is_none());
        d.down(from, PLAIN);
        d.move_to(end);
        d.drop_shelf(end)?;
        assert_eq!(d.board.owner(0), None);
        if auto {
            assert_eq!(d.cells, home);
        } else {
            let c = d.icon_frame(0).icon.middle();
            assert!(c.x.abs_diff(end.x) <= 58 && c.y.abs_diff(end.y) <= 75);
            assert_eq!((d.cells[0].dx, d.cells[0].dy), (0, 0));
        }
    }
    Ok(())
}

#[test]
fn relist_and_monitor_fallback_bind_by_key_not_cell_or_index() -> AppResult<()> {
    let mut d = desktop(4, true, false)?;
    let ws = workspace(&d, &[0])?;
    let tab = ws.panels[0].active;
    d.install_board(ws, &monitors(), false);
    d.select_item(0);
    let mut rows = d.layout_items().to_vec();
    rows.swap(0, 3);
    rows[3].key.as_mut().unwrap().leaf = b"Final.txt".to_vec();
    rows[3].name = "final.txt".into();
    let map = [Some(3), Some(1), Some(2), Some(0)];
    let mut next = d.relisted(rows, &map)?;
    next.reflow(screens(next.layout_items()))?;
    d.replace(next, &map)?;
    assert_eq!(d.board.owner(0), None);
    assert_eq!(d.board.owner(3), Some(tab));
    assert!(d.selection().eq([3]));
    assert_eq!(d.icon_frame(3).lines, ["Final.txt"]);
    let original = d.icon_frame(3).icon;
    let both = screens(d.layout_items());
    d.reflow(vec![both[0].clone()])?;
    assert_eq!(d.icon_frame(3).dpi, 144);
    assert_eq!(d.board.workspace().panels[0].placement, placement());
    d.reflow(both)?;
    assert_eq!(d.icon_frame(3).icon, original);
    assert_eq!(d.hit(original.middle()), Some(3));
    Ok(())
}

fn covered_creation(auto: bool, sorted: bool, full: bool) -> AppResult<Desktop> {
    let mut d = desktop(1, true, auto)?;
    if sorted {
        d.apply(LayoutAction::Sort(Sort::Name))?;
    }
    let mut ws = Workspace::default();
    let panel = ws.create(
        Layout::Grid,
        "锁定",
        Placement {
            screen: "main".into(),
            x: 0,
            y: 70,
            width: if full { 960 } else { 180 },
            height: if full { 530 } else { 148 },
        },
    )?;
    ws.panel_mut(panel).unwrap().locked = true;
    if full {
        // Cover all but the occupied first row; no second display to spill to.
        ws.create(
            Layout::Grid,
            "顶栏",
            Placement {
                screen: "main".into(),
                x: 78,
                y: 0,
                width: 882,
                height: 200,
            },
        )?;
        ws.panels[1].locked = true;
        for panel in &mut ws.panels {
            panel.style.radius = 0;
        }
    }
    d.install_board(ws, &monitors(), false);
    let rows = desktop(2, true, auto)?.layout_items().to_vec();
    let map = [Some(0), None];
    let mut next = d.relisted(rows, &map)?;
    let mut screens = screens(next.layout_items());
    if full {
        screens.truncate(1);
    }
    next.reflow(screens)?;
    d.replace(next, &map)?;
    assert!(!d.can_target(1));
    assert!(d.can_target(0));
    d.select_item(0);
    Ok(d)
}

#[test]
fn guard_created_item_avoids_locked_panel_across_rename() -> AppResult<()> {
    for (auto, sorted) in [(false, false), (true, false), (true, true)] {
        let mut d = covered_creation(auto, sorted, false)?;
        let old = d.icon_frame(0).icon;
        let old_home = d.homes[0].clone();
        let ws = d.board.workspace().clone();
        d.select_created(1)?;
        let edit = d.icon_frame(1);
        assert!(edit.selected && edit.focused && !edit.ghost);
        assert_eq!(d.hit(edit.icon.middle()), Some(1));
        assert!(d.board.hit(edit.label.middle()).is_none());
        assert_eq!(d.icon_frame(0).icon, old);
        assert_eq!(d.homes[0], old_home);
        let mut renamed = d.layout_items().to_vec();
        renamed[1].key.as_mut().unwrap().leaf = b"file2.txt".to_vec();
        renamed[1].name = "file2.txt".into();
        renamed.swap(0, 1);
        let map = [Some(1), Some(0)];
        let mut next = d.relisted(renamed, &map)?;
        next.reflow(screens(next.layout_items()))?;
        d.replace(next, &map)?;
        assert_eq!(d.icon_frame(0).icon, edit.icon);
        assert_eq!(d.hit(edit.icon.middle()), Some(0));
        assert!(d.selection().eq([0]));
        assert_eq!(d.icon_frame(1).icon, old);
        assert_eq!(d.homes[1], old_home);
        assert_eq!(d.board.workspace(), &ws);
        assert_eq!(d.view().auto, auto);
        assert_eq!(d.view().sort.is_some(), sorted);
        if sorted {
            // After leaving auto-sort the user can deliberately cover this
            // position like any other. F5 must not keep chasing the panel.
            d.apply(LayoutAction::Auto)?;
            let mut moved = ws;
            moved.panels[0].placement.y = (edit.icon.top - 40) * 2 / 3;
            d.set_workspace(moved);
            d.reflow(screens(d.layout_items()))?;
            assert_eq!(d.icon_frame(0).icon, edit.icon);
            assert!(!d.can_target(0));
        }
    }
    Ok(())
}

#[test]
fn guard_no_free_slot_still_has_a_rename_anchor_not_a_hidden_selection() -> AppResult<()> {
    let mut d = covered_creation(true, false, true)?;
    let cells = d.cells.clone();
    let ws = d.board.workspace().clone();
    d.select_created(1)?;
    let anchor = d.icon_frame(1);
    assert_eq!(anchor.id, 1);
    assert!(d.in_work_area(anchor.label.middle()));
    assert!(!d.can_target(1));
    assert!(d.selection().next().is_none());
    assert_eq!(d.focus(), None);
    assert_eq!(d.cells, cells);
    assert_eq!(d.board.workspace(), &ws);
    d.select_item(1);
    assert!(d.selection().next().is_none());
    assert!(d.select_created(99).is_err());
    Ok(())
}

#[test]
fn guard_scroll_selection_and_accessibility_indices_track_paint() -> AppResult<()> {
    let mut d = desktop(4, true, false)?;
    let mut ws = Workspace::default();
    ws.create(
        Layout::List,
        "列表",
        Placement {
            screen: "main".into(),
            x: 96,
            y: 50,
            width: 300,
            height: 240,
        },
    )?;
    ws.move_items(
        d.layout_items(),
        &[0, 1, 2, 3],
        Some(ws.panels[0].active),
        0,
    )?;
    d.install_board(ws, &monitors(), true);
    let p = d.icon_frame(2).icon.middle();
    assert!(d.board.wheel(p, -1));
    d.sync_board();
    assert_eq!(d.hit(p), Some(2));
    // The last row now enters through the viewport, rather than a
    // crossfade over the preceding row. Its visible sliver is actionable.
    let target = d.board.target(3).unwrap();
    let view = d.board.frames()[0].viewport().unwrap();
    assert_eq!(target.bounds.bottom, view.bottom);
    assert!(target.bounds.bottom < d.icon_frame(3).bounds.bottom);
    assert_eq!(d.hit(target.anchor), Some(3));
    assert!(d.visible_indices().contains(&3));
    d.select_item(3);
    assert!(d.selection().eq([3]));
    d.down(p, PLAIN);
    d.up(p);
    assert!(d.selection().eq([2]));
    d.board.tick(Duration::from_millis(200));
    d.sync_board();
    assert!(d.visible_indices().contains(&3));
    let target = d.board.target(3).unwrap();
    assert_eq!(d.hit(target.anchor), Some(3));
    assert_eq!(target.bounds.bottom, d.icon_frame(3).bounds.bottom);
    Ok(())
}

#[test]
fn keyboard_scrolls_columns_and_follows_sorted_identity() -> AppResult<()> {
    let mut d = desktop(28, true, false)?;
    let mut ws = Workspace::default();
    let p = ws.create(
        Layout::Columns,
        "列表",
        Placement {
            screen: "main".into(),
            x: 50,
            y: 60,
            width: 368,
            height: 240,
        },
    )?;
    let tab = ws.panel(p).unwrap().active;
    ws.move_items(
        d.layout_items(),
        &(0..28).rev().collect::<Vec<_>>(),
        Some(tab),
        0,
    )?;
    ws.panels[0].tabs[0].sort = Some(Sort::Name);
    d.install_board(ws, &monitors(), true);
    d.select_item(0);
    d.key(Key::Down, PLAIN);
    assert_eq!(d.focus, Some(1));
    d.key(Key::Right, PLAIN);
    assert!(d.focus.unwrap() > 1);
    d.key(Key::End, PLAIN);
    assert_eq!(d.focus, Some(27));
    assert!(d.board.target(27).is_some());
    d.key(Key::Home, PLAIN);
    assert_eq!(d.focus, Some(0));
    Ok(())
}

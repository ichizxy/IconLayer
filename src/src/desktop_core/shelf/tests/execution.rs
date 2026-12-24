use super::*;
use crate::{
    model::{Desktop, LayoutAction, Point, Rect, Screen},
    screens::Monitor,
};
use Command::*;

const AT: Point = Point { x: -720, y: 240 };

fn monitors() -> [Monitor; 2] {
    [("main", 0, 96), ("left", -1440, 144)].map(|(id, left, dpi)| Monitor {
        id: id.into(),
        dpi,
        work: Rect {
            left,
            top: 0,
            right: left + 1440,
            bottom: 900,
        },
    })
}

fn desktop(items: Vec<LayoutItem>, ws: Workspace) -> AppResult<Desktop> {
    let labels: Vec<_> = items.iter().map(|item| vec![item.name.clone()]).collect();
    let mut d = Desktop::listed(items, Default::default());
    d.reflow(
        monitors()
            .into_iter()
            .map(|m| Screen {
                id: m.id,
                work: m.work,
                physical_dpi: m.dpi,
                dpi: m.dpi,
                checkboxes: false,
                line_px: 20,
                labels: labels.clone(),
            })
            .collect(),
    )?;
    d.install_board(ws, &monitors(), false);
    Ok(d)
}

fn run(j: &mut Journal, d: &mut Desktop, cmd: Command, ids: &[usize]) -> AppResult<()> {
    j.apply(d, &monitors(), cmd, ids, AT, |ws| {
        codec::encode(ws).map(|_| ())
    })
}

#[test]
fn failed_saves_keep_both_histories_visibility_and_board_until_retry() -> AppResult<()> {
    let (ws, panel, tab) = start();
    let mut d = desktop(vec![], ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, Collapse(panel, true), &[])?;
    run(&mut j, &mut d, Lock(panel, true), &[])?;
    run(&mut j, &mut d, Undo, &[])?;
    d.apply(LayoutAction::Visible)?;
    d.clear_history();
    let before = d.board.workspace().clone();
    let revisions = (d.revision(), d.board.revision());
    let history = j.history();
    assert!(history.undo && history.redo);
    for cmd in [Create(Layout::Dock), Activate(tab), Undo, Redo] {
        let result = j.apply(&mut d, &monitors(), cmd, &[], AT, |candidate| {
            assert_ne!(candidate, &before);
            Err("write failed".into())
        });
        assert_eq!(result, Err("write failed".into()));
        assert_eq!(j.history(), history);
        assert_eq!(d.board.workspace(), &before);
        assert_eq!((d.revision(), d.board.revision()), revisions);
        assert!(!d.view().visible && !d.can_apply(LayoutAction::Undo));
    }
    run(&mut j, &mut d, Redo, &[])?;
    assert!(d.board.workspace().panel(panel).unwrap().locked);
    run(&mut j, &mut d, Undo, &[])?;
    run(&mut j, &mut d, Activate(tab), &[])?;
    assert!(!d.board.workspace().panel(panel).unwrap().collapsed);
    assert!(d.view().visible && d.can_apply(LayoutAction::Undo));
    assert!(!j.history().redo);
    Ok(())
}

#[test]
fn reactivating_current_tab_reveals_without_writing_or_discarding_redo() -> AppResult<()> {
    let (ws, panel, tab) = start();
    let mut d = desktop(vec![], ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, NewTab(panel), &[])?;
    run(&mut j, &mut d, Undo, &[])?;
    d.apply(LayoutAction::Visible)?;
    j.apply(&mut d, &monitors(), Activate(tab), &[], AT, |_| {
        panic!("unexpected write")
    })?;
    assert!(d.view().visible);
    assert!(!j.history().undo && j.history().redo);
    run(&mut j, &mut d, Redo, &[])?;
    assert_eq!(
        d.board.workspace().panel(panel).unwrap().active_tab().name,
        "标签页 1"
    );
    Ok(())
}

#[test]
fn release_and_undo_follow_relisted_members_instead_of_desktop_indices() -> AppResult<()> {
    let (ws, _, tab) = start();
    let mut d = desktop(vec![row(1, "a"), row(2, "b")], ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, Collect(tab), &[0])?;
    assert_eq!(d.focus(), Some(0));
    run(&mut j, &mut d, Release, &[0])?;
    d = desktop(
        vec![row(2, "b"), row(1, "renamed")],
        d.board.workspace().clone(),
    )?;
    run(&mut j, &mut d, Undo, &[])?;
    assert_eq!(d.board.owner(0), None);
    assert_eq!(d.board.owner(1), Some(tab));
    assert_eq!(
        d.board.workspace().members().next().unwrap().leaf,
        b"renamed"
    );
    run(&mut j, &mut d, Redo, &[])?;
    assert_eq!(d.board.owner(1), None);
    Ok(())
}

#[test]
fn dock_axis_is_one_undo_step_and_respects_the_position_lock() -> AppResult<()> {
    let (ws, id, _) = start();
    let mut d = desktop(vec![], ws.clone())?;
    let mut j = Journal::default();
    let vertical = Dock { id, vertical: true };
    run(&mut j, &mut d, vertical, &[])?;
    let upright = d.board.workspace().clone();
    let side = upright.panel(id).unwrap();
    assert_eq!(
        (side.style.layout, side.style.edge),
        (Layout::Dock, Edge::Right)
    );
    run(&mut j, &mut d, Undo, &[])?;
    assert_eq!(d.board.workspace(), &ws);
    run(&mut j, &mut d, Redo, &[])?;
    assert_eq!(d.board.workspace(), &upright);
    let horizontal = Dock {
        id,
        vertical: false,
    };
    run(&mut j, &mut d, Lock(id, true), &[])?;
    assert!(run(&mut j, &mut d, horizontal, &[]).is_err());
    run(&mut j, &mut d, Undo, &[])?;
    run(&mut j, &mut d, horizontal, &[])?;
    let wide = d.board.workspace().panel(id).unwrap();
    assert_eq!(wide.placement.width, side.placement.height);
    assert_eq!(wide.placement.height, side.placement.width);
    assert_eq!(wide.style.edge, Edge::Bottom);
    Ok(())
}

#[test]
fn new_dock_centers_twelve_visible_items_instead_of_the_size_limit() -> AppResult<()> {
    let rows = (0..12).map(|i| row(i, &format!("图标{i}"))).collect();
    let mut d = desktop(rows, Workspace::default())?;
    let mut j = Journal::default();
    let ids = (0..12).collect::<Vec<_>>();
    run(&mut j, &mut d, Create(Layout::Dock), &ids)?;
    let frame = &d.board.frames()[0];
    assert_eq!(frame.style.zoom, 40);
    assert!(frame.style.fit_content && frame.style.hover_labels);
    assert_eq!(frame.slots.len(), ids.len());
    assert!(frame.scroll.is_none());
    assert!(((frame.bounds.left + frame.bounds.right) / 2 - AT.x).abs() <= 1);
    Ok(())
}

#[test]
fn dock_creation_and_detach_respect_monitor_scale_and_active_page() -> AppResult<()> {
    let mut d = desktop(vec![], Workspace::default())?;
    let mut j = Journal::default();
    for _ in 0..2 {
        run(&mut j, &mut d, Create(Layout::Dock), &[])?;
    }
    let panels = &d.board.workspace().panels;
    assert_eq!(panels[0].placement.screen, "left");
    let bounds = d.board.frames()[0].bounds;
    assert!(((bounds.left + bounds.right) / 2 - AT.x).abs() <= 1);
    assert_eq!(panels[0].style.edge, Edge::Bottom);
    assert_eq!(panels[1].style.edge, Edge::Free);
    let (panel, old) = (panels[0].id, panels[0].active);
    run(&mut j, &mut d, NewTab(panel), &[])?;
    let active = d.board.workspace().panel(panel).unwrap().active;
    for stale in [Detach(old), RemoveTab(old)] {
        assert!(
            j.apply(&mut d, &monitors(), stale, &[], AT, |_| panic!(
                "stale write"
            ))
            .is_err()
        );
    }
    run(&mut j, &mut d, Detach(active), &[])?;
    let detached = d.board.workspace().panels.last().unwrap();
    assert_eq!(detached.active, active);
    assert_eq!(detached.style.edge, Edge::Free);
    assert_eq!(d.board.workspace().panel(panel).unwrap().active, old);
    Ok(())
}

#[test]
fn sort_is_a_per_page_projection_and_manual_order_survives_reopen() -> AppResult<()> {
    use crate::model::Sort;
    let (mut ws, p, a) = start();
    let b = ws.add_tab(p, "其他")?;
    let mut items = vec![row(1, "图10"), row(2, "图2"), row(3, "图1"), row(4, "图12")];
    for (i, item) in items.iter_mut().enumerate() {
        item.size = Some(i as u64);
        item.modified = Some(7 - i as u64);
    }
    ws.move_items(&items, &[0, 2, 1], Some(a), 0)?;
    let mut d = desktop(items.clone(), ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, SortPage(a, Some(Sort::Name)), &[])?;
    let mut ws = codec::decode(&codec::encode(d.board.workspace())?)?;
    assert_eq!(ws.bind(&items).indices(a), [2, 1, 0]);
    assert_eq!(ws.panel(p).unwrap().tabs[1].sort, None);
    ws.move_items(&items, &[1], Some(a), 0)?;
    ws.move_items(&items, &[3], Some(a), 0)?;
    assert_eq!(ws.bind(&items).indices(a), [2, 1, 0, 3]);
    ws.convert(p, Layout::Columns)?;
    ws.activate(b)?;
    ws = codec::decode(&codec::encode(&ws)?)?;
    d.set_workspace(ws);
    run(&mut j, &mut d, SortPage(a, Some(Sort::SizeDescending)), &[])?;
    assert_eq!(d.board.workspace().bind(&items).indices(a), [3, 2, 1, 0]);
    run(&mut j, &mut d, SortPage(a, None), &[])?;
    assert_eq!(d.board.workspace().bind(&items).indices(a), [0, 2, 1, 3]);
    run(&mut j, &mut d, Undo, &[])?;
    assert_eq!(d.board.workspace().bind(&items).indices(a), [3, 2, 1, 0]);
    assert_eq!(d.board.workspace().panel(p).unwrap().active, b);
    Ok(())
}

#[test]
fn collection_is_atomic_reversible_and_keeps_hidden_page_state() -> AppResult<()> {
    let (mut ws, p, a) = start();
    let b = ws.add_tab(p, "第二页")?;
    let panel = ws.panel_mut(p).unwrap();
    panel.tabs[0].binding = 42;
    panel.tabs[1].binding = 43;
    panel.collapsed = true;
    let items = vec![
        row(1, "图"),
        row(2, "文档"),
        row(3, "同源"),
        row(3, "链接"),
        row(4, "已有"),
    ];
    ws.move_items(&items, &[4], Some(b), 0)?;
    let choose = |item: &LayoutItem| {
        Some(if item.name == "图" {
            (p, a, 42)
        } else {
            (p, b, 43)
        })
    };
    let plan = ws.plan_collection(&items, None, choose);
    assert_eq!(plan.indices().collect::<Vec<_>>(), [0, 1]);
    assert_eq!(
        ws.plan_collection(&items, None, |_| Some((p, b, 100)))
            .groups
            .len(),
        0
    );
    let next = ws.collected(&items, &plan)?;
    assert_eq!(next.bind(&items).indices(b), [4, 1]);
    assert!(next.panel(p).unwrap().collapsed);
    assert_eq!(next.panel(p).unwrap().active, b);
    assert!(next.plan_collection(&items, None, choose).groups.is_empty());
    let mut j = Journal::default();
    assert!(
        j.commit_arrivals(&ws, &next, &items, &plan, |_| Err("busy".into()))
            .is_err()
    );
    assert_eq!(j.history(), History::default());
    let mut commits = 0;
    j.commit_arrivals(&ws, &next, &items, &plan, |_| {
        commits += 1;
        Ok(())
    })?;
    assert_eq!(commits, 1);
    let mut d = desktop(items.clone(), next.clone())?;
    run(&mut j, &mut d, Undo, &[])?;
    let mut restored = codec::decode(&codec::encode(d.board.workspace())?)?;
    assert!(
        restored
            .plan_collection(&items, None, choose)
            .groups
            .is_empty()
    );
    assert_eq!(restored.exemptions(), 2);
    assert_eq!(restored.display_layout().exemptions(), 0);
    restored.clear_exemptions();
    assert_eq!(restored.plan_collection(&items, None, choose), plan);
    run(&mut j, &mut d, Redo, &[])?;
    assert_eq!(d.board.workspace().bind(&items).indices(b), [4, 1]);
    let mut ws = next;
    ws.move_items(&items, &[0], None, 0)?;
    assert!(ws.plan_collection(&items, None, choose).groups.is_empty());
    let mut replaced = items;
    replaced[0] = row(11, "图");
    assert_eq!(
        ws.plan_collection(&replaced, None, choose)
            .indices()
            .collect::<Vec<_>>(),
        [0]
    );
    Ok(())
}

#[test]
fn details_heading_and_extension_sort_survive_history_and_reopen() -> AppResult<()> {
    use crate::model::Sort;
    let (mut ws, panel, tab) = start();
    let mut items = vec![row(1, "a.zip"), row(2, "b.cmd"), row(3, "c")];
    for (item, kind) in items.iter_mut().zip(["2zip", "2cmd", "1"]) {
        item.kind = kind.into();
    }
    ws.move_items(&items, &[0, 1, 2], Some(tab), 0)?;
    let mut d = desktop(items.clone(), ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, Convert(panel, Layout::Details), &[])?;
    run(&mut j, &mut d, SortPage(tab, Some(Sort::Extension)), &[])?;
    run(&mut j, &mut d, Heading(panel, false), &[])?;
    let ws = codec::decode(&codec::encode(d.board.workspace())?)?;
    assert!(ws.panel(panel).unwrap().style.hide_heading);
    assert_eq!(ws.panel(panel).unwrap().style.layout, Layout::Details);
    assert_eq!(ws.bind(&items).indices(tab), [2, 1, 0]);
    run(&mut j, &mut d, Undo, &[])?;
    assert!(!d.board.frames()[0].style.hide_heading);
    run(&mut j, &mut d, Redo, &[])?;
    assert!(d.board.frames()[0].style.hide_heading);
    Ok(())
}

#[test]
fn details_sizes_resort_without_changing_file_facts_or_manual_order() -> AppResult<()> {
    use crate::model::Sort;
    let (mut ws, p, tab) = start();
    let mut items = vec![row(1, "目录"), row(2, "文件"), row(3, "目录2")];
    items[0].kind = "1".into();
    items[1].kind = "2txt".into();
    items[1].size = Some(30);
    items[2].kind = "1".into();
    ws.convert(p, Layout::Details)?;
    ws.move_items(&items, &[0, 1, 2], Some(tab), 0)?;
    let mut d = desktop(items, ws)?;
    let mut j = Journal::default();
    run(&mut j, &mut d, SortPage(tab, Some(Sort::Size)), &[])?;
    d.update_folder_sizes(&[(0, Some(40)), (2, Some(0))]);
    assert_eq!(d.board.page_items(tab), [2, 1, 0]);
    d.update_folder_sizes(&[(0, Some(5))]);
    assert_eq!(d.board.page_items(tab), [2, 0, 1]);
    assert_eq!(d.layout_items()[0].size, None);
    run(
        &mut j,
        &mut d,
        SortPage(tab, Some(Sort::SizeDescending)),
        &[],
    )?;
    assert_eq!(d.board.page_items(tab), [1, 0, 2]);
    run(&mut j, &mut d, SortPage(tab, None), &[])?;
    assert_eq!(d.board.page_items(tab), [0, 1, 2]);
    for (col, _) in crate::shelf::DETAIL_FIELDS.into_iter().skip(1) {
        run(&mut j, &mut d, ToggleColumn(p, col), &[])?;
    }
    assert!(run(&mut j, &mut d, ToggleColumn(p, Sort::Name), &[]).is_err());
    run(&mut j, &mut d, Undo, &[])?;
    assert!(d.board.frames()[0].style.columns.shows(Sort::Size));
    Ok(())
}

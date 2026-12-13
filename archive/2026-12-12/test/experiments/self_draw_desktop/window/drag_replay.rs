//! Live layout and drag with anonymous, physical Explorer anchors from the 144-DPI
//! fixture comparison. This host has no HWND, files, native input, or Shell access.
use super::*;
use crate::{
    desktop::Raster,
    input::{Grid, Limits},
    shell::{MenuAccess, PropertiesCommand},
};
use windows::Win32::{
    Foundation::{COLORREF, RECT},
    UI::Shell::IContextMenu,
};

#[path = "drag_replay/dense.rs"]
mod dense;
#[path = "drag_hwnd_check.rs"]
mod drag_hwnd_check;
#[path = "drag_replay/grid_phase.rs"]
mod grid_phase;
#[path = "drag_replay/ordinary.rs"]
mod ordinary;
#[path = "drag_replay/placement_probe.rs"]
mod placement_probe;

const fn p(x: i32, y: i32) -> Point {
    Point { x, y }
}

// IFolderView positions are icon X anchors and cell Y anchors, not hit boxes.
const A: Point = p(1055, 1052);
const B: Point = p(1170, 1052);
const C: Point = p(1055, 1202);
const STEP: Point = p(115, 150);

struct ReplayHost<S> {
    seeds: S,
    shell_order: bool,
}

impl<S> ReplayHost<S> {
    fn new(seeds: S) -> Self {
        Self {
            seeds,
            shell_order: false,
        }
    }

    fn recorded_shell_order(seeds: S) -> Self {
        Self {
            seeds,
            shell_order: true,
        }
    }
}

impl<S: AsRef<[(Point, bool)]>> Host for ReplayHost<S> {
    fn is_live(&self) -> bool {
        true
    }
    fn profile(&self, area: Area, dpi: u32) -> Result<Profile> {
        assert_eq!(dpi, 144);
        let mut font = LOGFONTW {
            lfHeight: -18,
            ..Default::default()
        };
        for (slot, ch) in font.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *slot = ch;
        }
        Ok(Profile {
            dpi,
            icon: 74,
            inset: p(20, 5),
            grid: Grid {
                bounds: Rect {
                    left: 0,
                    top: 0,
                    right: area.work.right - area.work.left,
                    bottom: area.work.bottom - area.work.top,
                },
                origin: p(0, 2),
                step: STEP,
            },
            limits: Limits {
                double_ms: 500,
                double_width: 4,
                double_height: 4,
                drag_width: 4,
                drag_height: 4,
                single_click: false,
            },
            font,
            text_color: COLORREF(0x00ff_ffff),
            text_shadow: true,
            checkboxes: true,
        })
    }
    fn background(&self, _: Area) -> Result<Background> {
        Ok(Background::transparent())
    }
    fn item_paths(&self) -> Result<Vec<PathBuf>> {
        Ok((0..self.seeds.as_ref().len())
            .map(|id| PathBuf::from(format!("fixture-{id}")))
            .collect())
    }
    fn entries(&self, icons: i32, ids: &mut Ids) -> Result<Vec<Entry>> {
        assert_eq!(icons, 74);
        Ok(self
            .item_paths()?
            .into_iter()
            .zip(self.seeds.as_ref())
            .enumerate()
            .map(|(native_order, (path, &(position, folder)))| Entry {
                id: ids.id(&path),
                identity: crate::host::shell_identity(&path),
                name: path.to_string_lossy().into_owned(),
                path,
                folder,
                icon: Raster {
                    width: icons as u32,
                    height: icons as u32,
                    bytes: vec![255; (4 * icons * icons) as usize],
                },
                native_position: Some(position),
                native_order: self.shell_order.then_some(native_order),
                external: None,
            })
            .collect())
    }
    fn folder_icon(&self, _: &Path, _: i32) -> Result<Raster> {
        unreachable!("drag replay does not load files")
    }
    fn menu(&self, _: HWND, _: Option<&[PathBuf]>) -> Result<shell::MenuContext> {
        unreachable!("drag replay does not call Shell")
    }
    fn menu_access(&self, _: Option<&[PathBuf]>) -> MenuAccess {
        unreachable!("drag replay does not call Shell")
    }
    fn properties(
        &self,
        _: HWND,
        _: &[PathBuf],
        _: &IContextMenu,
        _: PropertiesCommand,
        _: POINT,
    ) -> Result<()> {
        unreachable!("drag replay does not call Shell")
    }
    fn open(&self, _: HWND, _: &[PathBuf]) -> Result<()> {
        unreachable!("drag replay does not call Shell")
    }
    fn drag(&self, _: HWND, _: &[PathBuf], _: &Path) -> Result<FolderDrag> {
        unreachable!("drag replay does not call Shell")
    }
}

fn replay(seeds: &[(Point, bool)], work_x: i32, work_y: i32) -> Model {
    replay_in(
        seeds,
        RECT {
            left: work_x,
            top: work_y,
            right: work_x + 2560,
            bottom: work_y + 1394,
        },
    )
    .unwrap()
}

fn replay_in(seeds: &[(Point, bool)], work: RECT) -> Result<Model> {
    let mut model = Model::new(
        &ReplayHost::new(seeds),
        Area {
            work,
            monitor: work,
        },
        144,
    )?;
    model.send(Event::Focus(true));
    Ok(model)
}

fn start(model: &mut Model, at: Point) {
    assert_eq!(
        model.send(Event::LeftDown(at, Modifiers::default(), 100)),
        None
    );
    assert!(model.input.tracking());
}

fn release(model: &mut Model, at: Point) -> Option<Action> {
    let action = model.send(Event::LeftUp(at, Modifiers::default(), 150));
    if let Some(Action::Reorder(placements)) = &action {
        model.reorder(placements).unwrap();
    }
    assert!(!model.input.tracking());
    assert!(model.input.drag().is_none());
    action
}

#[test]
fn live_drag_lands_in_the_same_blank_cell_no_matter_where_the_icon_is_grabbed() {
    for grab_x in [65, 8] {
        let mut model = replay(&[(A, false)], 0, 0);
        assert_eq!(model.positions[&0], p(1035, 1052));
        assert_eq!(model.visuals[0].icon.left, A.x);
        assert_eq!(model.visuals[0].icon.top, A.y + 5);
        let grab = p(A.x + grab_x, A.y + 40);
        let delta = 65;
        start(&mut model, grab);
        model.send(Event::Move(p(grab.x + delta, grab.y), Modifiers::default()));
        let preview = model.input.drag().unwrap().clone();
        assert_eq!(
            preview.delta,
            p(delta, 0),
            "the image already follows the mouse"
        );
        let action = release(&mut model, p(grab.x + delta, grab.y));
        println!(
            "grab_x={grab_x} delta={:?} release={action:?} cell={:?}",
            preview.delta, model.positions[&0]
        );
        assert_eq!(
            model.positions[&0],
            p(B.x - 20, B.y),
            "grab x = {grab_x}, ghost delta = {:?}, release = {action:?}",
            preview.delta
        );
        assert_eq!(
            preview.placements,
            vec![Placement {
                id: 0,
                cell: p(B.x - 20, B.y)
            }]
        );
    }
}

#[test]
fn live_drag_uses_the_release_point_even_when_the_last_move_predates_the_snap() {
    let mut model = replay(&[(A, false)], 0, 0);
    let grab = p(A.x + 8, A.y + 40);
    let plain = Modifiers::default();
    start(&mut model, grab);
    model.send(Event::Move(p(grab.x + 3, grab.y), plain));
    assert!(model.input.drag().is_none());
    model.send(Event::Move(p(grab.x + 4, grab.y), plain));
    assert_eq!(model.input.drag().unwrap().delta, p(4, 0));
    model.send(Event::Move(p(grab.x + 57, grab.y), plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    // 58 physical pixels is the first whole pixel past the midpoint of a
    // 115-pixel cell. WM_LBUTTONUP can be newer than WM_MOUSEMOVE.
    assert_eq!(
        release(&mut model, p(grab.x + 58, grab.y)),
        Some(Action::Reorder(vec![Placement {
            id: 0,
            cell: p(B.x - 20, B.y)
        }]))
    );
    assert_eq!(model.visuals[0].icon.left, B.x);
}

#[test]
fn live_group_drag_keeps_relative_positions_with_offset_work_area_and_edges() {
    const OFFSET: Point = p(-2560, 47);
    let mut model = replay(
        &[
            (p(A.x + OFFSET.x, A.y + OFFSET.y), false),
            (p(C.x + OFFSET.x, C.y + OFFSET.y), false),
        ],
        OFFSET.x,
        OFFSET.y,
    );
    let a = p(A.x + 8, A.y + 40);
    let c = p(C.x + 8, C.y + 40);
    let plain = Modifiers::default();
    let ctrl = Modifiers {
        ctrl: true,
        ..plain
    };
    for (at, mods, time) in [(a, plain, 0), (c, ctrl, 50)] {
        assert!(model.send(Event::LeftDown(at, mods, time)).is_none());
        assert!(model.send(Event::LeftUp(at, mods, time + 10)).is_none());
    }
    assert_eq!(model.positions[&0], p(1035, 1052));
    assert_eq!(model.positions[&1], p(1035, 1202));
    assert_eq!(model.input.selected().len(), 2);

    start(&mut model, a);
    let edge = p(2559, a.y + 90);
    model.send(Event::Move(edge, plain));
    let preview = model.input.drag().unwrap().clone();
    assert_eq!(preview.delta, p(edge.x - a.x, 90));
    assert_eq!(
        preview.placements,
        vec![
            Placement {
                id: 0,
                cell: p(2415, 1052)
            },
            Placement {
                id: 1,
                cell: p(2415, 1202)
            },
        ]
    );
    assert_eq!(
        release(&mut model, edge),
        Some(Action::Reorder(preview.placements))
    );
    assert_eq!(model.visuals[0].icon.left, 2435);
    assert_eq!(
        model.visuals[1].icon.top - model.visuals[0].icon.top,
        STEP.y
    );
    assert_eq!(model.input.selected().len(), 2);
    let placed = model.positions.clone();

    // Leaving the work-area viewport cannot commit into the neighbor screen.
    let grab = p(2443, a.y);
    start(&mut model, grab);
    let outside = p(2600, a.y);
    model.send(Event::Move(outside, plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, outside), None);
    assert_eq!(model.positions, placed);

    // Returning into the source cell clears the outline and makes release a no-op.
    start(&mut model, grab);
    model.send(Event::Move(p(grab.x - 65, grab.y), plain));
    assert_eq!(model.input.drag().unwrap().placements.len(), 2);
    model.send(Event::Move(grab, plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, grab), None);
    assert_eq!(model.positions, placed);
}

#[test]
fn live_drag_does_not_treat_an_unselected_items_hit_area_as_empty() {
    let mut model = replay(&[(A, false), (B, false)], 0, 0);
    let grab = p(A.x + 8, A.y + 40);
    let over_b = p(grab.x + STEP.x, grab.y);
    start(&mut model, grab);
    model.send(Event::Move(over_b, Modifiers::default()));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, over_b), None);
    assert_eq!(model.positions[&0], p(1035, 1052));
    assert_eq!(model.positions[&1], p(1150, 1052));
}

#[test]
fn live_arrival_cannot_cover_a_session_move_and_deletion_keeps_it() -> Result<()> {
    let mut model = replay(&[(A, false)], 0, 0);
    let from = p(A.x + 18, A.y + 40);
    let to = p(from.x + STEP.x, from.y);
    start(&mut model, from);
    assert!(matches!(release(&mut model, to), Some(Action::Reorder(_))));

    // Explorer still reports A's original anchor and puts the newcomer at B.
    model.reload(&ReplayHost::new(&[(A, false), (B, false)]))?;
    assert_eq!(model.visuals.len(), 2);
    assert_eq!(model.positions[&0], p(B.x - 20, B.y));
    assert_eq!(model.positions[&1], p(A.x - 20, A.y));
    assert_eq!(model.input.hit(&model.hit_layout(), to), Some(0));
    assert_eq!(model.input.hit(&model.hit_layout(), from), Some(1));
    assert_eq!(model.input.selected(), &BTreeSet::from([0]));

    model.reload(&ReplayHost::new(&[(C, false)]))?;
    // The newcomer was deleted, and Explorer's new A anchor does not undo
    // the explicit session edit.
    assert_eq!(model.positions, BTreeMap::from([(0, p(B.x - 20, B.y))]));
    assert_eq!(model.input.selected(), &BTreeSet::from([0]));
    start(&mut model, to);
    assert!(matches!(
        release(&mut model, p(to.x + STEP.x, to.y)),
        Some(Action::Reorder(_))
    ));
    Ok(())
}

#[test]
fn live_unrelated_off_grid_item_does_not_stop_a_one_cell_move() {
    let off_grid = p(C.x + 1, C.y);
    let mut model = replay(&[(A, false), (off_grid, false)], 0, 0);
    let from = p(A.x + 18, A.y + 40);
    let to = p(from.x + STEP.x, from.y);
    start(&mut model, from);
    model.send(Event::Move(to, Modifiers::default()));
    let preview = model.input.drag().unwrap().clone();
    assert_eq!(preview.delta, p(115, 0));
    assert_eq!(
        preview.placements,
        vec![Placement {
            id: 0,
            cell: p(B.x - 20, B.y)
        }]
    );
    assert_eq!(
        release(&mut model, to),
        Some(Action::Reorder(preview.placements))
    );
    assert_eq!(model.positions[&1], p(off_grid.x - 20, off_grid.y));
}

#[test]
fn live_mixed_group_moves_rigidly_and_never_partially_commits_a_collision() {
    let free = p(C.x + 25, C.y + 4);
    let blocker = p(free.x + STEP.x, free.y);
    let mut model = replay(&[(A, false), (free, false), (blocker, false)], 0, 0);
    let a = p(A.x + 18, A.y + 40);
    let b = p(free.x + 18, free.y + 40);
    let plain = Modifiers::default();
    let ctrl = Modifiers {
        ctrl: true,
        ..plain
    };
    start(&mut model, a);
    assert_eq!(release(&mut model, a), None);
    model.send(Event::LeftDown(b, ctrl, 200));
    model.send(Event::LeftUp(b, ctrl, 250));
    assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));

    let original = model.positions.clone();
    start(&mut model, a);
    let blocked = p(a.x + STEP.x, a.y);
    assert!(model.input.hit(&model.hit_layout(), blocked).is_none());
    model.send(Event::Move(blocked, plain));
    assert!(model.input.drag().unwrap().placements.is_empty());
    assert_eq!(release(&mut model, blocked), None);
    assert_eq!(model.positions, original);

    start(&mut model, a);
    let clear = p(a.x + STEP.x * 2, a.y);
    model.send(Event::Move(clear, plain));
    let preview = model.input.drag().unwrap().clone();
    assert_eq!(preview.placements.len(), 2);
    assert_eq!(
        release(&mut model, clear),
        Some(Action::Reorder(preview.placements))
    );
    for id in [0, 1] {
        assert_eq!(
            model.positions[&id],
            p(original[&id].x + STEP.x * 2, original[&id].y)
        );
    }
    assert_eq!(model.positions[&2], original[&2]);
}

#[test]
fn live_free_image_wins_over_a_neighbors_invisible_hit_padding() {
    let free = p(A.x + 75, A.y);
    let mut model = replay(&[(A, false), (free, false)], 0, 0);
    let a = p(A.x + 65, A.y + 40);
    assert!(model.visuals[1].item.icon.contains(a));
    assert!(!model.visuals[1].icon.contains(a));
    assert_eq!(model.input.hit(&model.hit_layout(), a), Some(0));

    let b = p(free.x + 18, free.y + 40);
    start(&mut model, b);
    assert_eq!(
        release(&mut model, p(b.x, b.y + STEP.y)),
        Some(Action::Reorder(vec![Placement {
            id: 1,
            cell: p(free.x - 20, free.y + STEP.y)
        }]))
    );
}

#[test]
fn live_duplicate_native_anchors_are_resolved_without_moving_other_items() {
    let mut model = replay(&[(A, false), (A, false), (C, false)], 0, 0);
    assert_eq!(model.positions[&0], p(A.x - 20, A.y));
    assert_ne!(model.positions[&1], model.positions[&0]);
    assert_eq!(model.positions[&2], p(C.x - 20, C.y));
    let c = p(C.x + 18, C.y + 40);
    start(&mut model, c);
    assert!(matches!(
        release(&mut model, p(c.x + STEP.x, c.y)),
        Some(Action::Reorder(_))
    ));
}

#[test]
fn live_native_free_images_keep_partial_overlap_on_start_and_reload() -> Result<()> {
    let free = p(A.x + 72, A.y);
    let seeds = [(A, false), (free, false), (C, false)];
    let mut model = replay(&seeds, 0, 0);
    let expected = BTreeMap::from([
        (0, p(A.x - 20, A.y)),
        (1, p(free.x - 20, free.y)),
        (2, p(C.x - 20, C.y)),
    ]);
    assert_eq!(model.positions, expected);
    model.reload(&ReplayHost::new(&seeds))?;
    assert_eq!(model.positions, expected);
    assert_eq!(
        model.input.hit(&model.hit_layout(), p(A.x + 40, A.y + 40)),
        Some(0)
    );
    assert_eq!(
        model
            .input
            .hit(&model.hit_layout(), p(free.x + 40, free.y + 40)),
        Some(1)
    );
    Ok(())
}

#[test]
fn live_drag_ignores_free_hit_padding_but_not_painted_images() {
    let free = p(1245, A.y);
    for grab in [8, 70] {
        let mut model = replay(&[(A, false), (free, false)], 0, 0);
        let from = p(A.x + grab, A.y + 40);
        let to = p(from.x + STEP.x, from.y);
        assert_eq!(
            model.input.hit(&model.hit_layout(), to),
            (grab == 70).then_some(1)
        );
        start(&mut model, from);
        assert_eq!(
            release(&mut model, to),
            Some(Action::Reorder(vec![Placement {
                id: 0,
                cell: p(B.x - 20, B.y)
            }]))
        );
        let from = to;
        let on_painted_free_item = p(free.x + 18, free.y + 40);
        start(&mut model, from);
        assert_eq!(release(&mut model, on_painted_free_item), None);
        assert_eq!(model.positions[&1], p(free.x - 20, free.y));
    }
}

#[test]
fn live_edge_clipping_and_cross_monitor_release_are_kept_local() {
    let offset = p(-2560, 47);
    let left_edge = p(-20, offset.y + 160);
    let right_native = p(20, 160);
    let mut left = replay(&[(left_edge, false)], offset.x, offset.y);
    let right = replay(&[(right_native, false)], 0, 0);
    let initial_right = right.positions.clone();
    let grab = p(2548, 204);
    assert_eq!(left.input.hit(&left.hit_layout(), grab), Some(0));
    assert_eq!(left.visuals[0].icon.left, 2540);
    start(&mut left, grab);
    assert_eq!(release(&mut left, p(2580, 200)), None);
    assert_eq!(left.visuals[0].icon.left, 2540);
    start(&mut left, grab);
    assert!(matches!(
        release(&mut left, p(grab.x - STEP.x, grab.y)),
        Some(Action::Reorder(_))
    ));
    assert_eq!(left.visuals[0].icon.left, 2540 - STEP.x);
    assert_eq!(right.positions, initial_right);
}

#[test]
fn live_capacity_error_does_not_drop_or_partially_install_items() -> Result<()> {
    let work = RECT {
        left: 0,
        top: 0,
        right: STEP.x,
        bottom: STEP.y + 2,
    };
    let anchor = p(20, 2);
    let mut model = replay_in(&[(anchor, false)], work)?;
    let grab = p(38, 42);
    start(&mut model, grab);
    assert_eq!(release(&mut model, grab), None);
    let error = model
        .reload(&ReplayHost::new(&[(anchor, false), (anchor, false)]))
        .unwrap_err();
    assert_eq!(error.to_string(), "当前工作区没有可安置全部原生项目的空位");
    assert_eq!(model.entries.len(), 1);
    assert_eq!(model.visuals.len(), 1);
    assert_eq!(model.positions, BTreeMap::from([(0, p(0, 2))]));
    assert_eq!(model.input.hit(&model.hit_layout(), grab), Some(0));
    assert_eq!(model.input.selected(), &BTreeSet::from([0]));
    Ok(())
}

fn organizer_replay(seeds: &[(Point, bool)], store: Option<PathBuf>) -> Result<Model> {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    Model::with_organizer(
        &ReplayHost::new(seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(store),
    )
}

fn model_box(
    model: &mut Model,
    title: &str,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<()> {
    model.commit_organizer(organizer::Command::AddBox {
        title: title.into(),
        bounds: organizer::Bounds {
            x,
            y,
            width,
            height,
        },
    })?;
    Ok(())
}

#[test]
fn an_own_cell_or_same_home_menu_does_not_reorder_but_body_end_does() -> Result<()> {
    use organizer::{BoxId, Command};
    let seeds = [(p(45, 60), false), (p(45, 160), false), (p(45, 260), false)];
    let mut model = organizer_replay(&seeds, None)?;
    model_box(&mut model, "三个项目", 200, 65, 420, 320)?;
    let target = Home::Box(BoxId(1));
    let [a, b, c] = [0, 1, 2].map(|row| model.entries[row].identity.clone());
    for id in [&a, &b, &c] {
        model.commit_organizer(Command::Place {
            item: id.clone(),
            home: target,
        })?;
    }
    let original = model.organizer.as_ref().unwrap().model.snapshot();
    let own = model
        .visuals
        .iter()
        .find(|visual| visual.item.id == 0)
        .unwrap()
        .item
        .cell;
    let released = p(own.x + 20, own.y + 20);
    for selected in [BTreeSet::from([0]), BTreeSet::from([0, 1])] {
        assert!(
            model
                .geometry
                .plan_drop(
                    &model.profile,
                    &model.visuals,
                    &selected,
                    released,
                    p(20, 20)
                )
                .command
                .is_none()
        );
        assert!(
            model
                .geometry
                .selected_moving_home(&model.visuals, &selected, target)
                .is_empty()
        );
        assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), original);
    }
    let body = model.geometry.panels[0].body;
    let command = model
        .geometry
        .plan_drop(
            &model.profile,
            &model.visuals,
            &BTreeSet::from([0]),
            p(body.left + 20, body.bottom - 10),
            p(20, 20),
        )
        .command
        .ok_or("末尾没有接收拖动")?;
    model.commit_organizer(command)?;
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().boxes[0].members,
        [b, c, a]
    );
    Ok(())
}

#[test]
fn box_marquee_is_clipped_and_routes_the_same_selection_to_keyboard_and_menu() -> Result<()> {
    use organizer::{BoxBackground, BoxId, Command};
    let seeds = [
        (p(45, 60), false),
        (p(45, 160), false),
        (p(45, 260), false),
        (p(520, 420), false),
        (p(716, 560), false),
    ];
    let route = |model: &mut Model, event| {
        if model.organize_input(event).is_some() {
            None
        } else {
            model.send(event)
        }
    };
    for background in [BoxBackground::Opaque, BoxBackground::Transparent] {
        let mut model = organizer_replay(&seeds, None)?;
        model_box(&mut model, "框选", 45, 65, 350, 320)?;
        model_box(&mut model, "邻盒", 430, 65, 320, 280)?;
        model.commit_organizer(Command::SetBoxBackground {
            id: BoxId(1),
            background,
        })?;
        for (i, id) in [(0, 1), (1, 1), (2, 2)] {
            model.commit_organizer(Command::Place {
                item: model.entries[i].identity.clone(),
                home: Home::Box(BoxId(id)),
            })?;
        }
        model.commit_organizer(Command::AddSeparator {
            id: BoxId(1),
            before: None,
        })?;
        let body = model.geometry.panels[0].body;
        let origin = p(body.left + 4, body.top + 2);
        let outside = p(790, 618);
        let plain = Modifiers::default();
        let inside = |model: &Model, id| {
            let icon = model
                .visuals
                .iter()
                .find(|v| v.item.id == id)
                .unwrap()
                .item
                .image;
            p((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2)
        };
        if background == BoxBackground::Transparent {
            let loose = inside(&model, 3);
            assert!(body.contains(loose));
            assert_eq!(model.input.hit(&model.hit_layout(), loose), Some(3));
        }
        assert!(model.input.hit(&model.hit_layout(), origin).is_none());
        let before = model.organizer.as_ref().unwrap().model.snapshot();
        model.send(Event::Focus(true));
        let previous = inside(&model, 4);
        route(&mut model, Event::LeftDown(previous, plain, 50));
        route(&mut model, Event::LeftUp(previous, plain, 60));
        assert_eq!(model.input.focus(), Some(4));
        assert_eq!(route(&mut model, Event::LeftDown(origin, plain, 100)), None);
        assert!(model.input.box_marquee());
        route(&mut model, Event::Move(outside, plain));
        let frame = model.input.marquee().unwrap();
        assert_eq!(frame.left, origin.x);
        assert_eq!(frame.top, origin.y);
        assert_eq!(frame.right, body.right - model.profile.px(2));
        assert_eq!(frame.bottom, body.bottom - model.profile.px(2));
        assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
        assert_eq!(route(&mut model, Event::LeftUp(outside, plain, 130)), None);
        assert!(model.input.marquee().is_none());
        assert!(
            matches!(route(&mut model, Event::Key(Key::Menu, plain)), Some(Action::Context { target: ContextTarget::Items(ids), .. }) if ids == [0, 1])
        );
        assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), before);
        assert_eq!(
            route(&mut model, Event::Key(Key::Enter, plain)),
            Some(Action::Open(vec![0, 1]))
        );

        let ctrl = Modifiers {
            ctrl: true,
            ..plain
        };
        route(&mut model, Event::LeftDown(origin, ctrl, 200));
        route(&mut model, Event::Move(outside, ctrl));
        assert!(model.input.selected().is_empty());
        route(&mut model, Event::Key(Key::Escape, plain));
        assert!(model.input.marquee().is_none());
        assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
        let a = inside(&model, 0);
        assert_eq!(route(&mut model, Event::RightDown(a)), None);
        assert_eq!(
            route(&mut model, Event::RightUp(a)),
            Some(Action::Context {
                target: ContextTarget::Items(vec![0, 1]),
                point: a,
            })
        );
        route(&mut model, Event::LeftDown(a, plain, 500));
        let other_body = model.geometry.panels[1].body;
        let drop = p(other_body.right - 32, other_body.bottom - 28);
        route(&mut model, Event::Move(drop, plain));
        let Some(Some(organization::Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(drop, plain, 550))
        else {
            return Err("框选组未进入常规盒拖动".into());
        };
        model.commit_organizer(command)?;
        let after = model.organizer.as_ref().unwrap().model.snapshot();
        assert!(after.boxes[0].members.is_empty());
        assert_eq!(
            after.boxes[1].members,
            [2, 0, 1].map(|i| model.entries[i].identity.clone())
        );
        assert_eq!(after.revision, before.revision + 1);
    }
    Ok(())
}

#[test]
fn box_marquee_moves_reference_instances_but_not_their_primary_owners() -> Result<()> {
    use organizer::{BoxId, Command, ContainerForm};
    let seeds = [
        (p(45, 60), false),
        (p(45, 160), false),
        (p(45, 260), false),
        (p(45, 430), false),
        (p(1030, 560), true),
    ];
    for mixed in [false, true] {
        let mut model = organizer_replay(&seeds, None)?;
        model_box(&mut model, "来源", 72, 44, 300, 262)?;
        model_box(&mut model, "目标", 425, 44, 270, 262)?;
        model_box(&mut model, "主归属", 72, 360, 310, 140)?;
        let [member, other_box, desktop, target] =
            [0, 1, 2, 3].map(|i| model.entries[i].identity.clone());
        model.commit_organizer(Command::Place {
            item: other_box.clone(),
            home: Home::Box(BoxId(3)),
        })?;
        model.commit_organizer(Command::Place {
            item: target.clone(),
            home: Home::Box(BoxId(2)),
        })?;
        if mixed {
            model.commit_organizer(Command::Place {
                item: member.clone(),
                home: Home::Box(BoxId(1)),
            })?;
        }
        model.commit_organizer(Command::SetContainerForm {
            id: BoxId(1),
            form: ContainerForm::Dock,
            first_box_bounds: None,
        })?;
        model.commit_organizer(Command::PinItems {
            id: BoxId(1),
            items: vec![other_box.clone(), desktop.clone()],
            sources: Vec::new(),
            before: None,
        })?;
        model.commit_organizer(Command::SetContainerForm {
            id: BoxId(1),
            form: ContainerForm::Box,
            first_box_bounds: None,
        })?;
        let panel = &model.geometry.panels[0];
        let refs: Vec<_> = panel
            .decorations
            .iter()
            .filter_map(|d| d.instance)
            .collect();
        assert_eq!(refs.len(), 2);
        let mut wanted: BTreeSet<_> = refs.iter().copied().collect();
        if mixed {
            wanted.insert(0);
        }
        let origin = p(panel.body.left + 4, panel.body.top + 2);
        let end = p(panel.body.right - 5, panel.body.bottom - 6);
        let plain = Modifiers::default();
        model.send(Event::Focus(true));
        assert!(
            model
                .dock_input(Event::LeftDown(origin, plain, 100))
                .is_none()
        );
        assert!(matches!(
            model.organize_input(Event::LeftDown(origin, plain, 100)),
            Some(None)
        ));
        model.send(Event::Move(end, plain));
        model.send(Event::LeftUp(end, plain, 150));
        assert_eq!(model.input.selected(), &wanted);
        let expected_sources = if mixed { vec![0, 1, 2] } else { vec![1, 2] };
        assert!(
            matches!(model.send(Event::Key(Key::Menu, plain)), Some(Action::Context { target: ContextTarget::Items(ids), .. }) if model.source_ids(&ids) == expected_sources)
        );
        let pin = model.geometry.references[&refs[0]].hit.image;
        let grab = p((pin.left + pin.right) / 2, (pin.top + pin.bottom) / 2);
        if !mixed {
            // Only the normal fixture PreviewHost has this Shell drop path.
            model.live = false;
            let f = model
                .visuals
                .iter()
                .find(|v| v.item.id == 4)
                .unwrap()
                .item
                .image;
            let folder = p((f.left + f.right) / 2, (f.top + f.bottom) / 2);
            assert_eq!(model.input.hit(&model.hit_layout(), folder), Some(4));
            assert!(
                !model.use_shell_folder(folder),
                "pure references must not negotiate a physical folder drop"
            );
            assert_eq!(model.shell_folder_at(folder, &BTreeSet::from([0])), Some(4));
            model.send(Event::LeftDown(grab, plain, 200));
            model.send(Event::Move(folder, plain));
            assert_eq!(model.input.drag().unwrap().target, Some(4));
            assert!(matches!(
                model.organize_input(Event::LeftUp(folder, plain, 220)),
                Some(None)
            ));
            model.live = true;
        }
        assert!(model.dock_input(Event::RightDown(grab)).is_none());
        assert!(model.organize_input(Event::RightDown(grab)).is_none());
        model.send(Event::RightDown(grab));
        assert!(
            matches!(model.send(Event::RightUp(grab)), Some(Action::Context { target: ContextTarget::Items(ids), .. }) if model.source_ids(&ids) == expected_sources)
        );
        let before = model.organizer.as_ref().unwrap().model.snapshot();
        assert!(model.selection_into_box(BoxId(1)).is_none());
        let menu_plan = model
            .selection_into_box(BoxId(2))
            .expect("enable whole box selection");
        let old_loose = model
            .visuals
            .iter()
            .find(|v| v.item.id == 2)
            .unwrap()
            .item
            .cell;
        assert!(
            model
                .dock_input(Event::LeftDown(grab, plain, 250))
                .is_none()
        );
        model.send(Event::LeftDown(grab, plain, 250));
        let target_box = model.geometry.panels[1].body;
        let drop = p(target_box.right - 28, target_box.bottom - 28);
        model.send(Event::Move(drop, plain));
        let Some(Some(organization::Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(drop, plain, 300))
        else {
            return Err("没有提交所选引用组".into());
        };
        assert_eq!(command, menu_plan);
        model.commit_organizer(command)?;
        let after = model.organizer.as_ref().unwrap().model.snapshot();
        assert_eq!(after.revision, before.revision + 1);
        assert!(after.boxes[0].tiles.is_empty());
        let mut expected = vec![target];
        if mixed {
            expected.push(member);
        }
        assert_eq!(after.boxes[1].members, expected);
        assert_eq!(
            model
                .source_ids(&model.input.selected().iter().copied().collect::<Vec<_>>())
                .into_iter()
                .collect::<BTreeSet<_>>(),
            expected_sources.into_iter().collect()
        );
        expected.extend([other_box.clone(), desktop.clone()]);
        assert_eq!(
            after.boxes[1]
                .tiles
                .iter()
                .filter_map(organizer::ContainerTile::item)
                .cloned()
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(after.boxes[2].members, [other_box]);
        assert_eq!(
            after
                .items
                .iter()
                .find(|row| row.item.id == desktop)
                .unwrap()
                .home,
            Home::Desktop
        );
        assert_eq!(
            model
                .visuals
                .iter()
                .find(|v| v.item.id == 2)
                .unwrap()
                .item
                .cell,
            old_loose
        );
        model.commit_organizer(Command::Undo)?;
        assert_eq!(
            model.organizer.as_ref().unwrap().model.snapshot().boxes,
            before.boxes
        );
    }
    Ok(())
}

#[test]
fn a_pending_catalogue_waits_for_box_move_and_resize_then_includes_arrival() -> Result<()> {
    use organization::Intent;
    let before = [(p(45, 60), false)];
    let after = [(p(45, 60), false), (p(45, 160), false)];
    let mut model = organizer_replay(&before, None)?;
    model_box(&mut model, "拖动期间", 210, 65, 320, 280)?;
    for resize in [false, true] {
        let panel = &model.geometry.panels[0];
        let initial = panel.logical;
        let r = if resize { panel.resize } else { panel.header };
        let start = p(r.left + 4, r.top + 4);
        model.organize_input(Event::LeftDown(start, Modifiers::default(), 1));
        let end = p(start.x + 40, start.y + 40);
        model.organize_input(Event::Move(end, Modifiers::default()));
        assert!(model.tracking() && !model.input.tracking());
        let next_catalog = ReplayHost::new(&after);
        // Same tracking gate as the attached health and preview refresh.
        if !model.tracking() {
            model.reload(&next_catalog)?;
        }
        assert!(model.organizer_press.is_some());
        let Some(Some(Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(end, Modifiers::default(), 2))
        else {
            return Err("刷新前未提交形状拖动".into());
        };
        model.commit_organizer(command)?;
        assert!(!model.tracking());
        model.reload(&next_catalog)?;
        assert_eq!(model.entries.len(), 2);
        let final_bounds = model.geometry.panels[0].logical;
        if resize {
            assert!(final_bounds.width > initial.width);
        } else {
            assert!(final_bounds.x > initial.x);
        }
    }
    Ok(())
}

#[test]
fn a_saturated_primary_retains_every_project_through_refresh_and_restart() -> Result<()> {
    use organizer::BoxId;
    use std::time::{SystemTime, UNIX_EPOCH};
    let name = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let store = std::env::temp_dir().join(format!(
        "desktop-saturation-{}-{name}.json",
        std::process::id()
    ));
    // Saturate the desktop layer itself. A large independent box is no
    // longer allowed to manufacture a shortage in the lower layer.
    let seeds = [(p(45, 60), false); 120];
    let mut model = organizer_replay(&seeds[..3], Some(store.clone()))?;
    model_box(&mut model, "大盒", 0, 0, 720, 480)?;
    model.reload(&ReplayHost::new(&seeds))?;
    assert!(!model.geometry.overflow.is_empty());
    assert_eq!(
        model.visuals.len() + model.geometry.overflow.len(),
        seeds.len()
    );
    assert_eq!(
        model
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot()
            .items
            .len(),
        seeds.len()
    );
    let overflow: Vec<_> = model
        .geometry
        .overflow
        .iter()
        .map(|id| model.paths(&[*id]).unwrap().remove(0))
        .collect();
    assert!(overflow.iter().all(|path| !path.as_os_str().is_empty()));
    let current = model.organizer.as_ref().unwrap().model.snapshot();
    drop(model);
    let mut restarted = organizer_replay(&seeds, Some(store.clone()))?;
    assert!(!restarted.geometry.overflow.is_empty());
    assert_eq!(
        restarted.organizer.as_ref().unwrap().model.snapshot(),
        current
    );
    restarted.reload(&ReplayHost::new(&seeds[..3]))?;
    assert!(restarted.geometry.overflow.is_empty());
    assert_eq!(restarted.visuals.len(), 3);
    assert_eq!(restarted.geometry.panels[0].id, BoxId(1));
    drop(restarted);
    fs::remove_file(store.with_extension("lock"))?;
    fs::remove_file(store)?;
    Ok(())
}

#[test]
fn legacy_agent_exact_placement_keeps_its_strict_occupancy_and_bounds_contract() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, ItemPlacement, Position};
    let seeds = [(p(44, 60), false), (p(44, 180), false)];
    let mut model = organizer_replay(&seeds, None)?;
    let before = model.organizer.as_ref().unwrap().model.snapshot();
    for (moving, stopped) in [(0, 1), (1, 0)] {
        let to = model
            .visuals
            .iter()
            .find(|v| v.item.id == stopped)
            .unwrap()
            .item
            .cell;
        let item = model
            .entries
            .iter()
            .find(|entry| entry.id == moving)
            .unwrap()
            .identity
            .clone();
        assert!(
            model
                .commit_organizer(Command::PlaceItems {
                    items: vec![ItemPlacement {
                        item,
                        position: Some(Position {
                            x: to.x * 2 / 3,
                            y: to.y * 2 / 3
                        })
                    }],
                    home: Home::Desktop,
                    before: None,
                })
                .is_err()
        );
        assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), before);
    }
    model_box(&mut model, "边界", 222, 88, 240, 220)?;
    let outside = Bounds {
        x: 1200,
        y: 750,
        width: 240,
        height: 220,
    };
    model.commit_organizer(Command::SetBoxBounds {
        id: BoxId(1),
        bounds: outside,
    })?;
    let saved = model.organizer.as_ref().unwrap().model.snapshot().boxes[0].bounds;
    assert_ne!(saved, outside);
    assert_eq!(saved, model.geometry.panels[0].logical);
    Ok(())
}

#[test]
fn an_off_grid_desktop_grab_can_return_exactly_to_its_original_cell() -> Result<()> {
    let rows = [(p(45, 152), false), (p(45, 302), false)];
    let mut model = organizer_replay(&rows, None)?;
    let a = model.visuals.iter().find(|v| v.item.id == 0).unwrap().item;
    let grab = p(a.image.left + 22, a.image.top + 30);
    start(&mut model, grab);
    model.send(Event::Move(
        p(grab.x + 100, grab.y + 100),
        Modifiers::default(),
    ));
    model.pointer = Some(grab);
    model.send(Event::Move(grab, Modifiers::default()));
    let plan = model.organizer_placement_preview().unwrap();
    assert!(plan.displaced.is_empty());
    let target = plan.frames[0];
    assert_eq!(p(target.left, target.top), a.cell);
    assert!(matches!(
        model.organize_input(Event::LeftUp(grab, Modifiers::default(), 160)),
        Some(None)
    ));
    assert_eq!(model.organizer.as_ref().unwrap().model.revision(), 0);
    Ok(())
}

#[test]
fn desktop_grid_resolves_pointer_artwork_and_agent_cell_against_the_same_phase() -> Result<()> {
    use organizer::{Command, Position};

    let rows = [(p(45, 152), false), (p(701, 577), false)];
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    let initial = p(25, 152);
    let next = p(140, 302);
    for mouse in [true, false] {
        let mut model = organizer_replay(&rows, None)?;
        model.profile.grid.origin = p(25, 2);
        assert_eq!(
            model.organizer_ui()["desktop_grid"],
            json!({"origin":[25,2],"spacing":[115,150]})
        );
        let a = at(&model, 0);
        assert_eq!(a.cell, initial);
        let other = at(&model, 1).cell;
        let item = model.entries[0].identity.clone();
        let before = model.organizer.as_ref().unwrap().model.revision();
        let command = if mouse {
            let grab = p(a.image.left + 10, a.image.top + 54);
            let aimed = |seat: Point| p(grab.x + seat.x - initial.x, grab.y + seat.y - initial.y);
            let mods = Modifiers::default();
            start(&mut model, grab);
            // Column changes when the painted midpoint enters the next
            // column; row changes when its top reaches the row midpoint.
            let hover = aimed(p(83, 221));
            model.pointer = Some(hover);
            model.send(Event::Move(hover, mods));
            let preview = model.organizer_placement_preview().unwrap();
            assert_eq!(
                preview.frames.first().map(|r| p(r.left, r.top)),
                Some(initial)
            );
            let hover = aimed(p(84, 221));
            model.pointer = Some(hover);
            model.send(Event::Move(hover, mods));
            let preview = model.organizer_placement_preview().unwrap();
            assert_eq!(
                preview.frames.first().map(|r| p(r.left, r.top)),
                Some(p(next.x, initial.y))
            );
            // The button-up can be newer than the last move, and crosses the Y midpoint.
            let release = aimed(p(84, 222));
            let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(release, mods, 150))
            else {
                return Err("没有提交跨越原生格距的最终落点".into());
            };
            command
        } else {
            // IPC positions address cell origins, not image pixels.
            let no_move = model.commit_organizer(Command::MoveDesktopItems {
                items: vec![item.clone()],
                position: Position { x: 54, y: 150 },
            })?;
            assert!(no_move.change.is_none());
            Command::MoveDesktopItems {
                items: vec![item],
                position: Position { x: 55, y: 151 }, // rounds to (83, 227) at 144 DPI
            }
        };
        assert_eq!(model.commit_organizer(command)?.revision, before + 1);
        assert_eq!(at(&model, 0).cell, next);
        assert_eq!(at(&model, 1).cell, other);
        model.commit_organizer(Command::Undo)?;
        assert_eq!(at(&model, 0).cell, initial);
        assert_eq!(at(&model, 1).cell, other);
    }
    Ok(())
}

#[test]
fn desktop_grid_clamps_within_the_last_whole_cell_not_to_the_work_area_edge() -> Result<()> {
    let mut model = organizer_replay(&[(p(45, 152), false)], None)?;
    model.profile.grid.origin = p(25, 2);
    let a = model.visuals[0].item;
    let at = p(a.image.left + 28, a.image.top + 32);
    let release = p(1198, 798);
    let mods = Modifiers::default();
    start(&mut model, at);
    model.pointer = Some(release);
    model.send(Event::Move(release, mods));
    let preview = model.organizer_placement_preview().unwrap();
    let frame = preview.frames[0];
    assert_eq!(p(frame.left, frame.top), p(1060, 602));
    assert_eq!(frame.intersection(model.profile.grid.bounds), Some(frame));
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(release, mods, 150))
    else {
        return Err("没有提交末端整格".into());
    };
    model.commit_organizer(command)?;
    assert_eq!(model.visuals[0].item.cell, p(frame.left, frame.top));
    Ok(())
}

#[test]
fn a_second_drag_restores_the_native_pixel_even_at_150_percent() -> Result<()> {
    use organizer::DesktopPlacementMode;
    let rows = [(p(45, 152), false), (p(45, 302), false)];
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    for mode in [DesktopPlacementMode::Grid, DesktopPlacementMode::Free] {
        let store = std::env::temp_dir().join(format!(
            "desktop-native-return-{}-{stamp}-{mode:?}.json",
            std::process::id()
        ));
        let mut model = organizer_replay(&rows, Some(store.clone()))?;
        model.commit_organizer(organizer::Command::SetDesktopPlacementMode { mode })?;
        let at = |model: &Model, id| {
            model
                .visuals
                .iter()
                .find(|row| row.item.id == id)
                .unwrap()
                .item
        };
        let initial = at(&model, 0).cell;
        let neighbor = at(&model, 1).cell;
        assert_eq!(initial, p(25, 152));
        for (intended, bias) in [(p(399, 379), p(22, 32)), (initial, p(29, 38))] {
            let source = at(&model, 0);
            let grab = p(source.image.left + bias.x, source.image.top + bias.y);
            let drop = p(
                grab.x + intended.x - source.cell.x,
                grab.y + intended.y - source.cell.y,
            );
            start(&mut model, grab);
            model.pointer = Some(drop);
            model.send(Event::Move(drop, Modifiers::default()));
            let preview = model.organizer_placement_preview().unwrap();
            assert!(preview.displaced.is_empty());
            let target = p(preview.frames[0].left, preview.frames[0].top);
            if intended == initial || mode == DesktopPlacementMode::Free {
                assert_eq!(target, intended);
            }
            let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(drop, Modifiers::default(), 150))
            else {
                return Err("没有提交散放目标".into());
            };
            model.commit_organizer(command)?;
            assert_eq!(at(&model, 0).cell, target);
            assert_eq!(at(&model, 1).cell, neighbor);
        }
        drop(model);
        let cold = organizer_replay(&rows, Some(store.clone()))?;
        assert_eq!(at(&cold, 0).cell, initial);
        assert_eq!(at(&cold, 1).cell, neighbor);
        assert_eq!(cold.geometry.desktop_mode, mode);
        drop(cold);
        fs::remove_file(store.with_extension("lock"))?;
        fs::remove_file(store)?;
    }
    Ok(())
}

#[test]
fn explorer_occupied_cell_replay_keeps_center_and_corner_in_the_same_queue() -> Result<()> {
    use organizer::Command;

    // Anonymized anchors and pointer points from the Windows 10 19045
    // desktop at 144 DPI, Auto Arrange off and Align to grid on. The Shell
    // anchors are icon-left X; the app's cells start 20 px to their left.
    let seeds = [
        (p(1055, 1052), false),
        (p(1170, 1052), false),
        (p(1170, 1202), false),
        (p(940, 902), false),
    ];
    let work = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 1394,
    };
    let to_cell = |anchor: Point| p(anchor.x - 20, anchor.y);
    let before = seeds.map(|(anchor, _)| to_cell(anchor));
    let blank = [p(1055, 1202), seeds[1].0, seeds[2].0, seeds[3].0];
    let occupied = [p(1170, 1052), p(1170, 1202), p(1285, 2), seeds[3].0];
    for (case, press, release, native_after, shifted) in [
        ("blank", p(1091, 1092), p(1091, 1242), blank, &[][..]),
        (
            "occupied center",
            p(1091, 1092),
            p(1206, 1092),
            occupied,
            &[1, 2][..],
        ),
        (
            "occupied corner",
            p(1057, 1127),
            p(1155, 1194),
            occupied,
            &[1, 2][..],
        ),
    ] {
        let mut model = Model::with_organizer(
            &ReplayHost::new(&seeds),
            Area {
                work,
                monitor: work,
            },
            144,
            Some(None),
        )?;
        let cells = |model: &Model| {
            [0, 1, 2, 3].map(|id| {
                model
                    .visuals
                    .iter()
                    .find(|v| v.item.id == id)
                    .unwrap()
                    .item
                    .cell
            })
        };
        assert_eq!(model.profile.grid.step, p(115, 150));
        assert_eq!(model.profile.grid.origin, p(0, 2));
        assert_eq!(cells(&model), before, "{case}: native starting positions");
        let wanted = native_after.map(to_cell);
        let revision = model.organizer.as_ref().unwrap().model.revision();
        let mods = Modifiers::default();
        model.send(Event::Focus(true));
        start(&mut model, press);
        assert_eq!(model.input.selected(), &BTreeSet::from([0]), "{case}");
        model.pointer = Some(release);
        model.send(Event::Move(release, mods));
        let preview = model.organizer_placement_preview().unwrap();
        assert_eq!(preview.dragged_ids, [0], "{case}: preview source");
        assert_eq!(
            preview
                .frames
                .iter()
                .map(|r| p(r.left, r.top))
                .collect::<Vec<_>>(),
            [wanted[0]],
            "{case}: preview cell"
        );
        assert_eq!(
            preview
                .displaced
                .iter()
                .map(|row| (&row.item, p(row.rect.left, row.rect.top)))
                .collect::<Vec<_>>(),
            shifted
                .iter()
                .map(|&id| (&model.entries[id].identity, wanted[id]))
                .collect::<Vec<_>>(),
            "{case}: only the native queue is displaced"
        );
        assert_eq!(cells(&model), before, "{case}: preview does not edit");
        let Some(Some(organization::Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(release, mods, 150))
        else {
            return Err(format!("{case}: no desktop placement").into());
        };
        assert_eq!(model.commit_organizer(command)?.revision, revision + 1);
        assert_eq!(cells(&model), wanted, "{case}: matches Explorer");
        assert!(model.organizer_placement_preview().is_none(), "{case}");
        model.commit_organizer(Command::Undo)?;
        assert_eq!(cells(&model), before, "{case}: one atomic undo");
    }
    Ok(())
}

#[test]
fn grid_displaces_the_whole_queue_into_the_draggers_vacated_seat_in_one_move() -> Result<()> {
    use organizer::{Command, Position};
    let seeds = [(p(20, 2), false), (p(135, 2), false), (p(250, 2), false)];
    let work = RECT {
        left: 0,
        top: 0,
        right: 345,
        bottom: 152,
    };
    let mut model = Model::with_organizer(
        &ReplayHost::new(&seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(None),
    )?;
    let at = |model: &Model, id| {
        model
            .visuals
            .iter()
            .find(|row| row.item.id == id)
            .unwrap()
            .item
    };
    let saved = model.organizer.as_ref().unwrap().model.snapshot();
    let source = at(&model, 2);
    let origin = p(source.image.left + 30, source.image.top + 28);
    let drop = p(origin.x - 230, origin.y);
    start(&mut model, origin);
    model.pointer = Some(drop);
    model.send(Event::Move(drop, Modifiers::default()));
    let preview = model.organizer_placement_preview().unwrap();
    assert_eq!(preview.frames[0].left, 0);
    assert_eq!(
        preview
            .displaced
            .iter()
            .map(|shift| shift.rect.left)
            .collect::<Vec<_>>(),
        [115, 230]
    );
    assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), saved);
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(drop, Modifiers::default(), 150))
    else {
        return Err("网格推位未提交".into());
    };
    let commit = model.commit_organizer(command)?;
    assert_eq!(commit.revision, saved.revision + 1);
    assert_eq!(
        [
            at(&model, 0).cell.x,
            at(&model, 1).cell.x,
            at(&model, 2).cell.x
        ],
        [115, 230, 0]
    );
    model.commit_organizer(Command::Undo)?;
    assert_eq!(
        [
            at(&model, 0).cell.x,
            at(&model, 1).cell.x,
            at(&model, 2).cell.x
        ],
        [0, 115, 230]
    );
    model.commit_organizer(Command::MoveDesktopItems {
        items: vec![model.entries[2].identity.clone()],
        position: Position { x: 0, y: 1 },
    })?;
    assert_eq!(
        [
            at(&model, 0).cell.x,
            at(&model, 1).cell.x,
            at(&model, 2).cell.x
        ],
        [115, 230, 0]
    );
    Ok(())
}

#[test]
fn a_full_grid_accepts_a_box_member_without_losing_its_terminal_item() -> Result<()> {
    use organizer::{BoxId, Command, Position};
    let seats = [
        p(0, 2),
        p(0, 152),
        p(115, 2),
        p(115, 152),
        p(230, 2),
        p(230, 152),
    ];
    let seeds: Vec<_> = seats
        .into_iter()
        .chain([seats[0]])
        .map(|cell| (p(cell.x + 20, cell.y), false))
        .collect();
    let work = RECT {
        left: 0,
        top: 0,
        right: 345,
        bottom: 302,
    };
    let mut model = Model::with_organizer(
        &ReplayHost::new(&seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(None),
    )?;
    model_box(&mut model, "满桌面", 36, 0, 190, 200)?;
    let item = model.entries[6].identity.clone();
    model.commit_organizer(Command::Place {
        item: item.clone(),
        home: Home::Box(BoxId(1)),
    })?;
    let organizer = |model: &Model| model.organizer.as_ref().unwrap().model.snapshot();
    let before = organizer(&model);
    model.commit_organizer(Command::MoveDesktopItems {
        items: vec![item.clone()],
        position: Position { x: 0, y: 1 },
    })?;
    let after = organizer(&model);
    assert_eq!(after.revision, before.revision + 1);
    assert!(after.boxes[0].members.is_empty());
    assert_eq!(model.visuals.len(), seeds.len());
    let placed = |entry: usize| {
        model
            .visuals
            .iter()
            .find(|visual| visual.item.id == model.entries[entry].id)
            .unwrap()
            .item
            .cell
    };
    assert_eq!(placed(6), seats[0]);
    for (entry, cell) in seats.iter().copied().skip(1).enumerate() {
        assert_eq!(placed(entry), cell);
    }
    assert_eq!(placed(5), seats[5]);
    let lower = model.entries[5].identity.clone();
    assert_eq!(
        model.geometry.inspect()["grid_stack_hidden"],
        json!([lower])
    );
    assert!(model.geometry.overflow_control.is_some());
    model.commit_organizer(Command::Undo)?;
    let undone = organizer(&model);
    assert_eq!(undone.items, before.items);
    assert_eq!(undone.boxes[0].members, [item]);
    assert_eq!(model.geometry.inspect()["grid_stack_hidden"], json!([]));
    assert!(model.geometry.overflow_control.is_none());
    Ok(())
}

#[test]
fn moving_an_existing_grid_stack_keeps_the_lower_item_reachable_until_unstacked() -> Result<()> {
    use organizer::{Command, DesktopPixels, DesktopPlacement, Position};
    let mut model = organizer_replay(&[(p(20, 2), false), (p(135, 152), false)], None)?;
    let [lower, upper] = [0, 1].map(|id| model.entries[id].identity.clone());
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    model.commit_organizer(Command::PlaceDesktopItems {
        items: [&lower, &upper]
            .into_iter()
            .map(|item| DesktopPlacement {
                item: item.clone(),
                pixels: DesktopPixels {
                    x: 115,
                    y: 152,
                    dpi: 144,
                },
            })
            .collect(),
        grid_stack: BTreeSet::from([lower.clone(), upper.clone()]),
    })?;
    assert_eq!(
        model.geometry.inspect()["grid_stack_hidden"],
        json!([lower])
    );
    model.commit_organizer(Command::MoveDesktopItems {
        items: vec![upper.clone(), lower.clone()],
        position: Position { x: 460, y: 301 },
    })?;
    assert_eq!(at(&model, 0).cell, p(690, 452));
    assert_eq!(at(&model, 1).cell, p(690, 452));
    assert_eq!(
        model.geometry.inspect()["grid_stack_hidden"],
        json!([lower])
    );
    assert_eq!(model.input.hit(&model.hit_layout(), p(730, 480)), Some(1));
    model.commit_organizer(Command::MoveDesktopItems {
        items: vec![upper],
        position: Position { x: 537, y: 301 },
    })?;
    assert_eq!(at(&model, 0).cell, p(690, 452));
    assert_eq!(at(&model, 1).cell, p(805, 452));
    assert_eq!(model.geometry.inspect()["grid_stack_hidden"], json!([]));
    assert_eq!(model.input.hit(&model.hit_layout(), p(730, 480)), Some(0));
    Ok(())
}

#[test]
fn at_opposite_edges_a_drag_cannot_hide_a_clipped_member() -> Result<()> {
    let seeds = [(p(20, 152), false), (p(2520, 152), false)];
    let work = RECT {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 720,
    };
    let mut model = Model::with_organizer(
        &ReplayHost::new(&seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(None),
    )?;
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    assert_eq!(
        (at(&model, 0).cell, at(&model, 1).cell),
        (p(0, 152), p(2500, 152))
    );
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let plain = Modifiers::default();
    let grab = p(32, 180);
    model.send(Event::Focus(true));
    model.send(Event::Key(Key::A, ctrl));
    assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
    for (drop, dy) in [(p(92, 180), 0), (p(92, 270), STEP.y)] {
        // A blocked horizontal gesture changes nothing. Once the group
        // actually moves, its clipped member uses the last whole grid cell.
        let far = if dy == 0 { 2500 } else { 2415 };
        start(&mut model, grab);
        model.pointer = Some(drop);
        model.send(Event::Move(drop, plain));
        let preview = model.organizer_placement_preview().unwrap();
        assert_eq!(
            preview
                .frames
                .iter()
                .map(|frame| p(frame.left, frame.top))
                .collect::<Vec<_>>(),
            [p(0, 152 + dy), p(far, 152 + dy)]
        );
        let intent = model
            .organize_input(Event::LeftUp(drop, plain, 150))
            .expect("drag release");
        if let Some(organization::Intent::Commit(command)) = intent {
            assert_ne!(dy, 0);
            model.commit_organizer(command)?;
        } else {
            assert_eq!(dy, 0);
            assert_eq!(model.organizer.as_ref().unwrap().model.revision(), 0);
        }
        assert_eq!(at(&model, 1).cell, p(far, 152 + dy));
        assert_eq!(
            model.input.hit(&model.hit_layout(), p(far + 40, 180 + dy)),
            Some(1)
        );
    }
    Ok(())
}

#[test]
fn a_grid_group_snaps_the_grabbed_icon_not_the_first_painted_one() -> Result<()> {
    use organizer::{Command, Position};
    let seeds = [
        (p(120, 120), false), // A: painted first, not the placement anchor.
        (p(325, 300), false), // B: grabbed / first Agent item.
        (p(617, 300), false), // C: occupied target for B.
        // D used to meet A's off-grid landing only at its edge. The aligned
        // landing overlaps D, so it now participates in the queue.
        (p(297, 120), false),
    ];
    let cell = |model: &Model, id| {
        model
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .unwrap()
            .item
            .cell
    };
    for mouse in [false, true] {
        let mut model = organizer_replay(&seeds, None)?;
        let ids = [0, 1, 2, 3].map(|i| model.entries[i].identity.clone());
        let before = model.organizer.as_ref().unwrap().model.snapshot();
        let command = if mouse {
            model.send(Event::Focus(true));
            let plain = Modifiers::default();
            let ctrl = Modifiers {
                ctrl: true,
                ..plain
            };
            start(&mut model, p(130, 155));
            model.send(Event::LeftUp(p(130, 155), plain, 150));
            let grab = p(335, 335);
            model.send(Event::LeftDown(grab, ctrl, 300));
            model.send(Event::LeftUp(grab, ctrl, 350));
            assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
            let drop = p(grab.x + 292, grab.y);
            start(&mut model, grab);
            model.pointer = Some(drop);
            model.send(Event::Move(drop, plain));
            let preview = model.organizer_placement_preview().unwrap();
            assert_eq!(preview.dragged_ids, [0, 1]);
            assert_eq!(
                preview
                    .frames
                    .iter()
                    .map(|r| p(r.left, r.top))
                    .collect::<Vec<_>>(),
                [p(345, 152), p(575, 302)]
            );
            assert_eq!(
                preview
                    .displaced
                    .iter()
                    .map(|s| (&s.item, p(s.rect.left, s.rect.top)))
                    .collect::<Vec<_>>(),
                [(&ids[3], p(230, 152)), (&ids[2], p(575, 452))]
            );
            let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(drop, plain, 450))
            else {
                return Err("网格组合拖动未提交".into());
            };
            command
        } else {
            Command::MoveDesktopItems {
                items: vec![ids[1].clone(), ids[0].clone()],
                position: Position { x: 398, y: 200 },
            }
        };
        assert_eq!(
            model.commit_organizer(command)?.revision,
            before.revision + 1
        );
        assert_eq!(
            [0, 1, 2, 3].map(|id| cell(&model, id)),
            [p(345, 152), p(575, 302), p(575, 452), p(230, 152)],
            "mouse={mouse}: same grid and relative group translation"
        );
        model.commit_organizer(Command::Undo)?;
        assert_eq!(
            [
                cell(&model, 0),
                cell(&model, 1),
                cell(&model, 2),
                cell(&model, 3)
            ],
            [p(100, 120), p(305, 300), p(597, 300), p(277, 120)]
        );
    }
    Ok(())
}

#[test]
fn an_overlapped_group_keeps_its_front_icon_for_every_grip_and_agent_anchor() -> Result<()> {
    use organizer::{Command, DesktopPlacementMode, Position};
    let seeds = [(p(45, 152), false), (p(125, 300), false)];
    let ctrl = Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let plain = Modifiers::default();
    for (mouse, anchor) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
        let mut model = organizer_replay(&seeds, None)?;
        let ids = [0, 1].map(|i| model.entries[i].identity.clone());
        model.commit_organizer(Command::SetDesktopPlacementMode {
            mode: DesktopPlacementMode::Free,
        })?;
        model.commit_organizer(Command::MoveDesktopItems {
            items: vec![ids[0].clone()],
            position: Position { x: 60, y: 200 },
        })?;
        assert_eq!(model.input.hit(&model.hit_layout(), p(150, 330)), Some(0));
        if mouse {
            model.send(Event::Focus(true));
            model.send(Event::Key(Key::A, ctrl));
            assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
            let grab = p([115, 193][anchor], 330);
            assert_eq!(model.input.hit(&model.hit_layout(), grab), Some(anchor));
            let dest = p(grab.x + 60, grab.y + 90);
            start(&mut model, grab);
            model.pointer = Some(dest);
            model.send(Event::Move(dest, plain));
            assert_eq!(
                model.organizer_placement_preview().unwrap().dragged_ids,
                [1, 0]
            );
            let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(dest, plain, 150))
            else {
                return Err("组合拖动未提交".into());
            };
            model.commit_organizer(command)?;
        } else {
            model.commit_organizer(Command::MoveDesktopItems {
                items: vec![ids[anchor].clone(), ids[1 - anchor].clone()],
                position: Position {
                    x: [100, 110][anchor],
                    y: 260,
                },
            })?;
        }
        assert_eq!(model.input.hit(&model.hit_layout(), p(210, 420)), Some(0));
        assert_eq!(model.input.hit(&model.hit_layout(), p(253, 420)), Some(1));
        let snapshot = model.organizer.as_ref().unwrap().model.snapshot();
        assert_eq!(snapshot.desktop_stack, [ids[1].clone(), ids[0].clone()]);
        assert!(snapshot.desktop_grid_stack.is_empty());
        assert!(model.geometry.overflow_control.is_none());
    }
    Ok(())
}

#[test]
fn free_overlap_keeps_the_new_top_item_hittable_after_cold_read_and_mode_change() -> Result<()> {
    use organizer::{Command, DesktopPlacementMode, Position};
    let seeds = [(p(45, 152), false), (p(45, 302), false)];
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let store = std::env::temp_dir().join(format!(
        "desktop-free-stack-{}-{stamp}.json",
        std::process::id()
    ));
    let mut model = organizer_replay(&seeds, Some(store.clone()))?;
    let at = |model: &Model, id| {
        model
            .visuals
            .iter()
            .find(|row| row.item.id == id)
            .unwrap()
            .item
    };
    // Select the lower render ID so legacy reverse row order cannot make the
    // assertion pass accidentally once the two icons share a cell.
    let a = model.entries[0].identity.clone();
    let b = at(&model, 1);
    model.commit_organizer(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Free,
    })?;
    assert!(!model.organizer.as_ref().unwrap().model.can_undo());
    let a_before = at(&model, 0);
    let grab = p(a_before.image.left + 22, a_before.image.top + 33);
    let dest = p(
        grab.x + b.cell.x - a_before.cell.x,
        grab.y + b.cell.y - a_before.cell.y,
    );
    start(&mut model, grab);
    model.pointer = Some(dest);
    model.send(Event::Move(dest, Modifiers::default()));
    let preview = model.organizer_placement_preview().unwrap();
    assert!(preview.displaced.is_empty());
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(dest, Modifiers::default(), 150))
    else {
        return Err("任意位置未提交".into());
    };
    model.commit_organizer(command)?;
    let same = p(b.image.left + 28, b.image.top + 32);
    let matches = |model: &Model| model.input.hit(&model.hit_layout(), same);
    assert_eq!(matches(&model), Some(0));
    assert_eq!(at(&model, 1).cell, b.cell);
    let next_store = store.with_extension("preview.json");
    fs::copy(&store, &next_store)?;
    let cold = organizer_replay(&seeds, Some(next_store.clone()))?;
    assert_eq!(matches(&cold), Some(0));
    assert_eq!(cold.geometry.desktop_mode, DesktopPlacementMode::Free);
    assert_eq!(at(&cold, 0).cell, b.cell);
    drop(cold);
    model.commit_organizer(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Grid,
    })?;
    assert_eq!(matches(&model), Some(0));
    model.commit_organizer(Command::Undo)?;
    assert_eq!(model.geometry.desktop_mode, DesktopPlacementMode::Grid);
    assert_eq!(matches(&model), Some(1));
    model.commit_organizer(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Free,
    })?;
    model.commit_organizer(Command::MoveDesktopItems {
        items: vec![a],
        position: Position { x: 130, y: 117 },
    })?;
    assert_eq!(at(&model, 0).cell, p(195, 176));
    drop(model);
    for file in [store, next_store] {
        fs::remove_file(file.with_extension("lock"))?;
        fs::remove_file(file)?;
    }
    Ok(())
}

#[test]
fn taking_the_first_box_item_to_an_empty_desktop_cell_compacts_only_its_box() -> Result<()> {
    use organization::{Intent, PlacementError};
    use organizer::{BoxId, Command, ItemPlacement, Position};
    let seeds = [(p(45, 60), false), (p(45, 160), false), (p(45, 300), false)];
    let mut model = organizer_replay(&seeds, None)?;
    model_box(&mut model, "移动回桌面", 200, 65, 420, 320)?;
    let [a, b] = [0, 1].map(|row| model.entries[row].identity.clone());
    for item in [&a, &b] {
        model.commit_organizer(Command::Place {
            item: item.clone(),
            home: Home::Box(BoxId(1)),
        })?;
    }
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    let first = at(&model, 0);
    let next = at(&model, 1).cell;
    let neighbor = at(&model, 2).cell;
    let initial = model.organizer.as_ref().unwrap().model.snapshot();
    let desired = p(720, 612);
    let target = p(690, 602);
    let grab = p(
        (first.image.left + first.image.right) / 2,
        (first.image.top + first.image.bottom) / 2,
    );
    let move_to = |cell: Point| {
        p(
            grab.x + cell.x - first.cell.x,
            grab.y + cell.y - first.cell.y,
        )
    };
    let blocked = move_to(neighbor);
    start(&mut model, grab);
    model.pointer = Some(blocked);
    model.send(Event::Move(blocked, Modifiers::default()));
    let preview = model.organizer_placement_preview().unwrap();
    assert_eq!(preview.displaced.len(), 1);
    assert_eq!(preview.frames.len(), 1);
    model.send(Event::Cancel);
    let error = model
        .commit_organizer(Command::PlaceItems {
            items: vec![ItemPlacement {
                item: a.clone(),
                position: Some(Position {
                    x: preview.frames[0].left * 2 / 3,
                    y: preview.frames[0].top * 2 / 3,
                }),
            }],
            home: Home::Desktop,
            before: None,
        })
        .unwrap_err();
    assert!(error.is::<PlacementError>());
    assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), initial);
    assert_eq!(at(&model, 2).cell, neighbor);

    let release = move_to(desired);
    assert!(model.geometry.panel_at(release).is_none());
    start(&mut model, grab);
    model.pointer = Some(release);
    model.send(Event::Move(release, Modifiers::default()));
    let preview = model.organizer_placement_preview().unwrap();
    assert!(preview.displaced.is_empty());
    assert_eq!(preview.frames.len(), 1);
    assert_eq!(p(preview.frames[0].left, preview.frames[0].top), target);

    model.send(Event::Cancel);
    assert!(model.organizer_placement_preview().is_none());
    assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), initial);
    start(&mut model, grab);
    model.send(Event::Move(release, Modifiers::default()));
    let Some(Some(Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(release, Modifiers::default(), 150))
    else {
        return Err("没有提交桌面落点".into());
    };
    model.commit_organizer(command)?;
    let snapshot = model.organizer.as_ref().unwrap().model.snapshot();
    assert_eq!(snapshot.boxes[0].members, [b]);
    assert_eq!(
        snapshot
            .items
            .iter()
            .find(|row| row.item.id == a)
            .unwrap()
            .home,
        Home::Desktop
    );
    assert_eq!(at(&model, 0).cell, target);
    assert_eq!(at(&model, 1).cell, first.cell);
    assert_ne!(at(&model, 1).cell, next);
    assert_eq!(at(&model, 2).cell, neighbor);
    model.commit_organizer(Command::Undo)?;
    let undone = model.organizer.as_ref().unwrap().model.snapshot();
    assert_eq!(undone.boxes, initial.boxes);
    assert_eq!(undone.items, initial.items);
    assert_eq!(at(&model, 0).cell, first.cell);
    assert_eq!(at(&model, 1).cell, next);
    assert_eq!(at(&model, 2).cell, neighbor);
    Ok(())
}

#[test]
fn a_new_desktop_item_keeps_its_alternate_cell_after_release_undo_and_restart() -> Result<()> {
    use organizer::{BoxId, Command, ItemPlacement, Position};
    let seeds = [
        (p(45, 60), false),
        (p(260, 300), false),
        (p(45, 500), false),
        (p(90, 680), false),
    ];
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    let center = |image: Rect| {
        p(
            (image.left + image.right) / 2,
            (image.top + image.bottom) / 2,
        )
    };
    for mixed in [false, true] {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let store = std::env::temp_dir().join(format!(
            "desktop-displaced-{}-{stamp}.json",
            std::process::id()
        ));
        let mut model = organizer_replay(&seeds[..1], Some(store.clone()))?;
        let a = model.entries[0].identity.clone();
        model.commit_organizer(Command::PlaceItems {
            items: vec![ItemPlacement {
                item: a,
                position: Some(Position { x: 160, y: 200 }),
            }],
            home: Home::Desktop,
            before: None,
        })?;
        model.reload(&ReplayHost::new(&seeds))?;
        let other = model.entries[2].identity.clone();
        let ordinary = model.entries[3].identity.clone();
        if mixed {
            model_box(&mut model, "混合拖动", 390, 10, 240, 220)?;
            model.commit_organizer(Command::Place {
                item: other.clone(),
                home: Home::Box(BoxId(1)),
            })?;
        }
        let previous = model.organizer.as_ref().unwrap().model.revision();
        assert_eq!(at(&model, 0).cell, p(240, 300));
        let displaced = at(&model, 1).cell;
        let unrelated = at(&model, 3).cell;
        assert_ne!(displaced, p(240, 300));
        let grab = center(at(&model, 0).image);
        let first = if mixed { at(&model, 2) } else { at(&model, 0) };
        let target = if mixed { p(720, 408) } else { p(720, 612) };
        let end = p(
            grab.x + target.x - first.cell.x,
            grab.y + target.y - first.cell.y,
        );
        if mixed {
            let ctrl = Modifiers {
                ctrl: true,
                ..Modifiers::default()
            };
            let boxed = center(first.image);
            model.send(Event::LeftDown(boxed, ctrl, 30));
            model.send(Event::LeftUp(boxed, ctrl, 31));
            model.send(Event::LeftDown(grab, ctrl, 100));
        } else {
            start(&mut model, grab);
        }
        model.pointer = Some(end);
        model.send(Event::Move(end, Modifiers::default()));
        let preview = model.organizer_placement_preview().unwrap();
        assert!(preview.displaced.is_empty());
        assert_eq!(preview.frames.len(), if mixed { 2 } else { 1 });
        let promised: Vec<_> = preview.frames.iter().map(|r| p(r.left, r.top)).collect();
        let Some(Some(organization::Intent::Commit(command))) =
            model.organize_input(Event::LeftUp(end, Modifiers::default(), 150))
        else {
            return Err("未生成预览的空白格命令".into());
        };
        let commit = model.commit_organizer(command)?;
        assert_eq!(commit.revision, previous + 1);
        assert!(
            matches!(commit.change, Some(organizer::Change::ItemsPlaced { items, .. }) if items.len() == promised.len())
        );
        assert_eq!(at(&model, 1).cell, displaced);
        assert_eq!(at(&model, 3).cell, unrelated);
        assert!(promised.contains(&at(&model, 0).cell));
        if mixed {
            assert!(promised.contains(&at(&model, 2).cell));
        }
        let snapshot = model.organizer.as_ref().unwrap().model.snapshot();
        assert_eq!(
            snapshot
                .items
                .iter()
                .find(|v| v.item.id == ordinary)
                .unwrap()
                .position,
            None
        );
        model.reload(&ReplayHost::new(&seeds))?;
        assert_eq!(at(&model, 1).cell, displaced);
        assert_eq!(at(&model, 3).cell, unrelated);
        let published = store.with_extension("moved.json");
        fs::copy(&store, &published)?;
        let cold = organizer_replay(&seeds, Some(published.clone()))?;
        assert!(promised.contains(&at(&cold, 0).cell));
        assert_eq!(at(&cold, 1).cell, displaced);
        assert_eq!(at(&cold, 3).cell, unrelated);
        if mixed {
            assert!(promised.contains(&at(&cold, 2).cell));
        }
        drop(cold);
        fs::remove_file(published.with_extension("lock"))?;
        fs::remove_file(published)?;
        model.commit_organizer(Command::Undo)?;
        assert_eq!(at(&model, 0).cell, p(240, 300));
        assert_eq!(at(&model, 1).cell, displaced);
        if mixed {
            assert_eq!(
                model.organizer.as_ref().unwrap().model.snapshot().boxes[0].members,
                [other]
            );
        }
        drop(model);
        let cold = organizer_replay(&seeds, Some(store.clone()))?;
        assert_eq!(at(&cold, 0).cell, p(240, 300));
        assert_eq!(at(&cold, 1).cell, displaced);
        assert_eq!(at(&cold, 3).cell, unrelated);
        drop(cold);
        fs::remove_file(store.with_extension("lock"))?;
        fs::remove_file(store)?;
    }
    Ok(())
}

#[test]
fn placing_a_loose_item_in_a_box_does_not_return_its_neighbor_to_the_vacated_native_cell()
-> Result<()> {
    use organizer::{BoxId, Command, ItemPlacement, Position};
    let seeds = [(p(45, 60), false), (p(260, 300), false)];
    let mut model = organizer_replay(&seeds[..1], None)?;
    model_box(&mut model, "移入目标", 370, 45, 220, 220)?;
    let a = model.entries[0].identity.clone();
    model.commit_organizer(Command::PlaceItems {
        items: vec![ItemPlacement {
            item: a,
            position: Some(Position { x: 160, y: 200 }),
        }],
        home: Home::Desktop,
        before: None,
    })?;
    model.reload(&ReplayHost::new(&seeds))?;
    let cell = |model: &Model, id| {
        model
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .unwrap()
            .item
            .cell
    };
    let prior = cell(&model, 1);
    assert_ne!(prior, p(240, 300));
    let source = model.visuals.iter().find(|v| v.item.id == 0).unwrap().icon;
    let start_point = p(
        (source.left + source.right) / 2,
        (source.top + source.bottom) / 2,
    );
    let body = model.geometry.panels[0].body;
    let dest = p(body.left + 30, body.top + 30);
    start(&mut model, start_point);
    model.pointer = Some(dest);
    model.send(Event::Move(dest, Modifiers::default()));
    assert_eq!(
        model
            .organizer_placement_preview()
            .unwrap()
            .box_insertion
            .unwrap()
            .id,
        BoxId(1)
    );
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(dest, Modifiers::default(), 150))
    else {
        return Err("未提交移入盒子".into());
    };
    model.commit_organizer(command)?;
    assert_eq!(cell(&model, 1), prior);
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().boxes[0].members,
        [model.entries[0].identity.clone()]
    );
    model.commit_organizer(Command::Undo)?;
    assert_eq!(cell(&model, 0), p(240, 300));
    assert_eq!(cell(&model, 1), prior);
    Ok(())
}

#[test]
fn a_full_box_page_inserts_before_the_next_page_and_reveals_the_arrival() -> Result<()> {
    use organizer::{BoxId, Command, TileKey};
    let seeds = [
        (p(45, 50), false),
        (p(45, 250), false),
        (p(45, 450), false),
        (p(45, 650), false),
    ];
    let mut model = organizer_replay(&seeds, None)?;
    model_box(&mut model, "两格", 260, 50, 200, 180)?;
    let id = BoxId(1);
    let [a, b, c, d] = [0, 1, 2, 3].map(|i| model.entries[i].identity.clone());
    for item in [&a, &b, &c] {
        model.commit_organizer(Command::Place {
            item: item.clone(),
            home: Home::Box(id),
        })?;
    }
    let panel = &model.geometry.panels[0];
    assert_eq!(
        (panel.page_capacity, panel.page, panel.last_page),
        (2, 0, 1)
    );
    let source = model.visuals.iter().find(|v| v.item.id == 3).unwrap().icon;
    let last_visible = model.visuals.iter().find(|v| v.item.id == 1).unwrap().item;
    let grab = p(
        (source.left + source.right) / 2,
        (source.top + source.bottom) / 2,
    );
    let insertion = p(
        last_visible.cell.x + (3 * model.profile.grid.step.x) / 4,
        last_visible.image.top + 20,
    );
    start(&mut model, grab);
    model.pointer = Some(insertion);
    model.send(Event::Move(insertion, Modifiers::default()));
    let preview = model
        .organizer_placement_preview()
        .unwrap()
        .box_insertion
        .unwrap();
    assert_eq!(preview.before, Some(TileKey::Item { item: c.clone() }));
    assert!(preview.rect.left > insertion.x);
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(insertion, Modifiers::default(), 150))
    else {
        return Err("分页插入未提交".into());
    };
    model.commit_organizer(command)?;
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().boxes[0].members,
        [a.clone(), b.clone(), d, c.clone()]
    );
    assert_eq!(model.geometry.panels[0].page, 1);
    assert!(model.visuals.iter().any(|v| v.item.id == 3));
    model.commit_organizer(Command::Undo)?;
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().boxes[0].members,
        [a, b, c]
    );
    Ok(())
}

#[test]
fn a_drag_retained_by_the_wheel_still_cancels_on_escape_or_source_refresh() -> Result<()> {
    use organizer::{BoxId, Command};
    let rows = [(p(45, 60), false), (p(45, 260), false), (p(45, 460), false)];
    for refresh in [false, true] {
        let mut model = organizer_replay(&rows, None)?;
        model_box(&mut model, "换页时取消", 260, 50, 200, 180)?;
        let box_id = BoxId(1);
        for i in [2, 0, 1] {
            model.commit_organizer(Command::Place {
                item: model.entries[i].identity.clone(),
                home: Home::Box(box_id),
            })?;
        }
        let source = model.visuals.iter().find(|v| v.item.id == 2).unwrap().icon;
        let from = p(
            (source.left + source.right) / 2,
            (source.top + source.bottom) / 2,
        );
        let to = p(from.x + 100, from.y + 4);
        start(&mut model, from);
        model.send(Event::Move(to, Modifiers::default()));
        model.turn_box_page(box_id, true, Some(to))?;
        assert_eq!(model.geometry.panels[0].page, 1);
        assert!(!model.visuals.iter().any(|v| v.item.id == 2));
        assert!(model.input.drag().is_some());
        if refresh {
            model.reload(&ReplayHost::new(&rows[..2]))?;
        } else {
            model.send(Event::Key(Key::Escape, Modifiers::default()));
        }
        assert!(!model.input.tracking());
        assert!(model.page_drag.is_none());
        assert!(!model.input.selected().contains(&2));
        let before = model.organizer.as_ref().unwrap().model.snapshot();
        assert!(
            model
                .organize_input(Event::LeftUp(to, Modifiers::default(), 100))
                .is_none()
        );
        assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), before);
    }
    Ok(())
}

#[test]
fn a_pure_box_reference_uses_the_visible_insert_mark_without_changing_primary_home() -> Result<()> {
    use organizer::{BoxId, Command, TileKey};
    let seeds = [(p(45, 50), false), (p(45, 250), false), (p(45, 450), false)];
    let mut model = organizer_replay(&seeds, None)?;
    for (title, x) in [("归属", 20), ("引用", 270), ("目标", 520)] {
        model_box(&mut model, title, x, 40, 190, 200)?;
    }
    let [owner, source, target] = [BoxId(1), BoxId(2), BoxId(3)];
    let a = model.entries[0].identity.clone();
    let b = model.entries[1].identity.clone();
    model.commit_organizer(Command::Place {
        item: a.clone(),
        home: Home::Box(owner),
    })?;
    model.commit_organizer(Command::Place {
        item: b.clone(),
        home: Home::Box(target),
    })?;
    model.commit_organizer(Command::PinItems {
        id: source,
        items: vec![a.clone()],
        sources: Vec::new(),
        before: None,
    })?;
    model.commit_organizer(Command::AddSeparator {
        id: target,
        before: Some(TileKey::Item { item: b.clone() }),
    })?;
    let initial = model.organizer.as_ref().unwrap().model.snapshot();
    let icon = model.geometry.panels[1].decorations[0]
        .visual
        .as_ref()
        .unwrap()
        .icon;
    let grab = p((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
    let to = model.visuals.iter().find(|v| v.item.id == 1).unwrap().item;
    let hit = p(to.cell.x + model.profile.grid.step.x / 4, to.image.top + 20);
    let desktop = p(660, 630);
    let mods = Modifiers::default();
    assert!(matches!(
        model.dock_input(Event::LeftDown(grab, mods, 100)),
        Some(None)
    ));
    model.pointer = Some(desktop);
    model.dock_input(Event::Move(desktop, mods));
    assert!(model.organizer_placement_preview().is_none());
    assert!(matches!(
        model.dock_input(Event::LeftUp(desktop, mods, 150)),
        Some(None)
    ));
    assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), initial);

    assert!(matches!(
        model.dock_input(Event::LeftDown(grab, mods, 200)),
        Some(None)
    ));
    model.pointer = Some(hit);
    model.dock_input(Event::Move(hit, mods));
    let marker = model
        .organizer_placement_preview()
        .unwrap()
        .box_insertion
        .unwrap();
    assert_eq!(marker.id, target);
    assert_eq!(marker.before, Some(TileKey::Item { item: b.clone() }));
    let Some(Some(dock::Intent::Commit(command))) = model.dock_input(Event::LeftUp(hit, mods, 250))
    else {
        return Err("未提交盒引用移动".into());
    };
    let result = model.commit_organizer(command)?;
    assert_eq!(result.revision, initial.revision + 1);
    let snapshot = model.organizer.as_ref().unwrap().model.snapshot();
    assert!(snapshot.boxes[1].tiles.is_empty());
    assert_eq!(snapshot.boxes[0].members, std::slice::from_ref(&a));
    assert_eq!(snapshot.boxes[2].members, std::slice::from_ref(&b));
    assert_eq!(
        snapshot.boxes[2]
            .tiles
            .iter()
            .filter_map(organizer::ContainerTile::item)
            .cloned()
            .collect::<Vec<_>>(),
        [a, b]
    );
    assert!(matches!(
        snapshot.boxes[2].tiles[0],
        organizer::ContainerTile::Separator { .. }
    ));
    model.commit_organizer(Command::Undo)?;
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().boxes,
        initial.boxes
    );
    Ok(())
}

#[test]
fn a_transient_rename_roster_keeps_selection_and_rebinds_only_after_converging() -> Result<()> {
    use organizer::{BoxId, Command, ModelError};
    let seeds = [(p(45, 60), false)];
    let host = ReplayHost::new(&seeds);
    let mut model = organizer_replay(&seeds, None)?;
    model_box(&mut model, "引用", 210, 65, 320, 280)?;
    let item = model.entries[0].identity.clone();
    let initial_id = model.entries[0].id;
    model.commit_organizer(Command::Place {
        item: item.clone(),
        home: Home::Box(BoxId(1)),
    })?;
    let hot = model.visuals[0].icon;
    let at = p(hot.left + 8, hot.top + 8);
    model.send(Event::Focus(true));
    model.send(Event::LeftDown(at, Modifiers::default(), 1));
    model.send(Event::LeftUp(at, Modifiers::default(), 2));
    assert_eq!(model.input.selected(), &BTreeSet::from([initial_id]));
    let retained = model.organizer.as_ref().unwrap().model.snapshot();
    let new_path = PathBuf::from("renamed-B");
    let trouble = model.prepare_reload(|size, ids| {
        let mut rows = host.entries(size, ids)?;
        let mut new = host.entries(size, ids)?.remove(0);
        new.id = ids.id(&new_path);
        new.path = new_path.clone();
        rows.push(new);
        Ok(rows)
    });
    assert!(
        matches!(trouble, Err(error) if matches!(error.downcast_ref::<ModelError>(), Some(ModelError::DuplicateItem(id)) if id == &item))
    );
    assert_eq!(model.input.selected(), &BTreeSet::from([initial_id]));
    assert_eq!(model.organizer.as_ref().unwrap().model.snapshot(), retained);
    let next = model.prepare_reload(|size, ids| {
        let mut replacement = host.entries(size, ids)?.remove(0);
        replacement.id = ids.id(&new_path);
        replacement.path = new_path.clone();
        Ok(vec![replacement])
    })?;
    model.commit_reload(next);
    assert_eq!(model.entries[0].path, new_path);
    assert_eq!(model.entries[0].id, initial_id);
    assert_eq!(model.input.selected(), &BTreeSet::from([initial_id]));
    assert_eq!(
        model.organizer.as_ref().unwrap().model.snapshot().items[0].home,
        Home::Box(BoxId(1))
    );
    Ok(())
}

#[test]
fn confirmed_view_omission_round_trips_original_organizer_placement() -> Result<()> {
    use organizer::{BoxId, Command};
    let seeds = [(p(45, 60), false), (p(45, 160), false), (p(45, 260), false)];
    let host = ReplayHost::new(&seeds);
    let mut model = organizer_replay(&seeds[..2], None)?;
    model_box(&mut model, "配置保持", 210, 65, 320, 280)?;
    let a = model.entries[0].identity.clone();
    let id = model.entries[0].id;
    model.commit_organizer(Command::Place {
        item: a.clone(),
        home: Home::Box(BoxId(1)),
    })?;
    let cell = model
        .visuals
        .iter()
        .find(|v| v.item.id == id)
        .unwrap()
        .item
        .cell;
    let saved = model.organizer.as_ref().unwrap().model.layout().clone();
    for visible_rows in [
        [false, true, true],
        [false, true, false],
        [true, true, false],
    ] {
        let staged = model.prepare_reload(|size, ids| {
            Ok(host
                .entries(size, ids)?
                .into_iter()
                .zip(visible_rows)
                .filter_map(|(row, visible)| visible.then_some(row))
                .collect())
        })?;
        model.persist_reload(&staged)?;
        model.commit_reload(staged);
        assert_eq!(model.organizer.as_ref().unwrap().model.layout(), &saved);
        assert_eq!(
            model.entries.iter().any(|row| row.identity == a),
            visible_rows[0]
        );
        assert_eq!(
            model
                .entries
                .iter()
                .any(|row| row.path == Path::new("fixture-2")),
            visible_rows[2]
        );
    }
    assert_eq!(
        model
            .visuals
            .iter()
            .find(|v| v.item.id == id)
            .unwrap()
            .item
            .cell,
        cell
    );
    assert_eq!(model.geometry.homes[&id].1, Home::Box(BoxId(1)));
    Ok(())
}

#[test]
fn narrow_restart_preserves_pending_box_and_restores_without_a_layout_reset() -> Result<()> {
    use organizer::{BoxId, Command};
    use std::time::{SystemTime, UNIX_EPOCH};
    let name = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let store =
        std::env::temp_dir().join(format!("desktop-narrow-{}-{name}.json", std::process::id()));
    let seeds = [(p(45, 430), false)];
    let mut model = organizer_replay(&seeds, Some(store.clone()))?;
    model_box(&mut model, "左边", 16, 80, 320, 240)?;
    model_box(&mut model, "右边", 380, 80, 320, 240)?;
    let item = model.entries[0].identity.clone();
    model.commit_organizer(Command::Place {
        item: item.clone(),
        home: Home::Box(BoxId(2)),
    })?;
    let journal = model.organizer.as_ref().unwrap().model.snapshot();
    drop(model);

    let frame = RECT {
        left: 0,
        top: 0,
        right: 620,
        bottom: 800,
    };
    let host = ReplayHost::new(&seeds);
    let mut narrow = Model::with_organizer(
        &host,
        Area {
            work: frame,
            monitor: frame,
        },
        144,
        Some(Some(store.clone())),
    )?;
    assert_eq!(narrow.organizer.as_ref().unwrap().model.snapshot(), journal);
    assert_eq!(narrow.geometry.inspect()["pending_boxes"], json!([2]));
    assert_eq!(narrow.geometry.inspect()["overflow"], json!([item]));
    assert!(
        narrow
            .geometry
            .overflow
            .iter()
            .any(|id| narrow.paths(&[*id]).is_ok())
    );
    narrow.commit_organizer(Command::DissolveBox { id: BoxId(2) })?;
    assert_eq!(narrow.geometry.inspect()["pending_boxes"], json!([]));
    assert_eq!(narrow.visuals.len() + narrow.geometry.overflow.len(), 1);
    drop(narrow);
    fs::remove_file(store.with_extension("lock"))?;
    fs::remove_file(store)?;
    Ok(())
}

#[test]
fn stable_reload_saves_first_file_witness_and_retires_confirmed_absent_names_without_undo()
-> Result<()> {
    use crate::host::observe_file;
    use organizer::{BoxId, Command};
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("desktop-witness-{}-{stamp}", std::process::id()));
    fs::create_dir(&root)?;
    let seeds = [(p(45, 60), false)];
    let host = ReplayHost::new(&seeds);
    let stage = |model: &Model, path: &Path, known: bool| {
        model.prepare_reload(|size, ids| {
            let mut row = host.entries(size, ids)?.remove(0);
            row.path = path.to_owned();
            row.id = ids.id(path);
            row.identity = ids.identity(path, known.then(|| observe_file(path)).flatten());
            Ok(vec![row])
        })
    };
    for (label, confirm_attributes) in [("confirmed", true), ("disappeared", false)] {
        let path = root.join(format!("{label}.txt"));
        let old = root.join(format!("{label}.old"));
        let store = root.join(format!("{label}.json"));
        fs::write(&path, "original physical file")?;
        let mut model = organizer_replay(&seeds, Some(store.clone()))?;
        let staged = stage(&model, &path, false)?;
        model.persist_reload(&staged)?;
        model.commit_reload(staged);
        model_box(&mut model, "原项", 210, 65, 320, 280)?;
        let original = model.entries[0].identity.clone();
        model.commit_organizer(Command::Place {
            item: original.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        let revision = model.organizer.as_ref().unwrap().model.revision();
        if confirm_attributes {
            let staged = stage(&model, &path, true)?;
            model.persist_reload(&staged)?;
            model.commit_reload(staged);
            assert_eq!(model.entries[0].identity, original);
            assert_eq!(model.organizer.as_ref().unwrap().model.revision(), revision);
            fs::rename(&path, &old)?;
        } else {
            // Omission while the original file still exists is not a
            // confirmation of death, even if no file attributes had arrived.
            let partial = model.prepare_reload(|_, _| Ok(Vec::new()))?;
            assert_eq!(
                partial.organizer.as_ref().unwrap().layout(),
                model.organizer.as_ref().unwrap().model.layout()
            );
            fs::rename(&path, &old)?;
            let staged = model.prepare_reload(|_, _| Ok(Vec::new()))?;
            model.persist_reload(&staged)?;
            model.commit_reload(staged);
            assert_eq!(model.organizer.as_ref().unwrap().model.revision(), revision);
        }
        drop(model);
        fs::write(&path, "replacement at original name")?;
        let mut restarted = organizer_replay(&seeds, Some(store.clone()))?;
        let probed = stage(&restarted, &path, confirm_attributes)?;
        restarted.persist_reload(&probed)?;
        restarted.commit_reload(probed);
        let checkpoint = restarted.organizer.as_ref().unwrap().model.snapshot();
        assert_eq!(checkpoint.revision, revision);
        assert_eq!(checkpoint.boxes[0].members, std::slice::from_ref(&original));
        assert_ne!(checkpoint.items[0].item.id, original);
        assert_eq!(checkpoint.items[0].home, Home::Desktop);
        assert!(!restarted.organizer.as_ref().unwrap().model.can_undo());
        drop(restarted);
        fs::remove_file(&path)?;
        fs::remove_file(&old)?;
        fs::remove_file(store.with_extension("lock"))?;
        fs::remove_file(&store)?;
    }
    fs::remove_dir(root)?;
    Ok(())
}

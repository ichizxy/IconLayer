//! Live layout and drag with anonymous, physical Explorer anchors from the 144-DPI
//! fixture comparison. This host has no HWND, files, native input, or Shell access.
use super::*;
use crate::{
    desktop::Raster,
    input::{Grid, Limits},
    shell::{MenuPolicy, PropertiesCommand},
};
use windows::Win32::{
    Foundation::{COLORREF, RECT},
    UI::Shell::IContextMenu,
};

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
}

impl<S> ReplayHost<S> {
    fn new(seeds: S) -> Self {
        Self { seeds }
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
            .map(|(path, &(position, folder))| Entry {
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
                native_order: None,
            })
            .collect())
    }
    fn folder_icon(&self, _: &Path, _: i32) -> Result<Raster> {
        unreachable!("drag replay does not load files")
    }
    fn menu(&self, _: HWND, _: Option<&[PathBuf]>) -> Result<shell::MenuContext> {
        unreachable!("drag replay does not call Shell")
    }
    fn menu_policy(&self, _: Option<&[PathBuf]>) -> MenuPolicy {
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

fn desktop_replay(seeds: &[(Point, bool)], store: Option<PathBuf>) -> Result<Model> {
    let work = RECT {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    Model::with_layout(
        &ReplayHost::new(seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(store),
        None,
    )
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
fn an_off_grid_desktop_grab_can_return_exactly_to_its_original_cell() -> Result<()> {
    let rows = [(p(45, 152), false), (p(45, 302), false)];
    let mut model = desktop_replay(&rows, None)?;
    let a = model.visuals.iter().find(|v| v.item.id == 0).unwrap().item;
    let grab = p(a.image.left + 22, a.image.top + 30);
    start(&mut model, grab);
    model.send(Event::Move(
        p(grab.x + 100, grab.y + 100),
        Modifiers::default(),
    ));
    model.pointer = Some(grab);
    model.send(Event::Move(grab, Modifiers::default()));
    let plan = model.placement_preview().unwrap();
    assert!(plan.displaced.is_empty());
    let target = plan.frames[0];
    assert_eq!(p(target.left, target.top), a.cell);
    assert!(matches!(
        model.placement_input(Event::LeftUp(grab, Modifiers::default(), 160)),
        Some(None)
    ));
    assert_eq!(model.workspace.as_ref().unwrap().model.revision(), 0);
    Ok(())
}

#[test]
fn desktop_grid_clamps_within_the_last_whole_cell_not_to_the_work_area_edge() -> Result<()> {
    let mut model = desktop_replay(&[(p(45, 152), false)], None)?;
    model.profile.grid.origin = p(25, 2);
    let a = model.visuals[0].item;
    let at = p(a.image.left + 28, a.image.top + 32);
    let release = p(1198, 798);
    let mods = Modifiers::default();
    start(&mut model, at);
    model.pointer = Some(release);
    model.send(Event::Move(release, mods));
    let preview = model.placement_preview().unwrap();
    let frame = preview.frames[0];
    assert_eq!(p(frame.left, frame.top), p(1060, 602));
    assert_eq!(frame.intersection(model.profile.grid.bounds), Some(frame));
    let Some(Some(desktop_layout::Intent::Commit(command))) =
        model.placement_input(Event::LeftUp(release, mods, 150))
    else {
        return Err("没有提交末端整格".into());
    };
    model.commit_layout(command)?;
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
        let mut model = desktop_replay(&rows, Some(store.clone()))?;
        model.commit_layout(organizer::Command::SetDesktopPlacementMode { mode })?;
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
            let preview = model.placement_preview().unwrap();
            assert!(preview.displaced.is_empty());
            let target = p(preview.frames[0].left, preview.frames[0].top);
            if intended == initial || mode == DesktopPlacementMode::Free {
                assert_eq!(target, intended);
            }
            let Some(Some(desktop_layout::Intent::Commit(command))) =
                model.placement_input(Event::LeftUp(drop, Modifiers::default(), 150))
            else {
                return Err("没有提交散放目标".into());
            };
            model.commit_layout(command)?;
            assert_eq!(at(&model, 0).cell, target);
            assert_eq!(at(&model, 1).cell, neighbor);
        }
        drop(model);
        let cold = desktop_replay(&rows, Some(store.clone()))?;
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
        let mut model = Model::with_layout(
            &ReplayHost::new(&seeds),
            Area {
                work,
                monitor: work,
            },
            144,
            Some(None),
            None,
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
        let revision = model.workspace.as_ref().unwrap().model.revision();
        let mods = Modifiers::default();
        model.send(Event::Focus(true));
        start(&mut model, press);
        assert_eq!(model.input.selected(), &BTreeSet::from([0]), "{case}");
        model.pointer = Some(release);
        model.send(Event::Move(release, mods));
        let preview = model.placement_preview().unwrap();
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
        let Some(Some(desktop_layout::Intent::Commit(command))) =
            model.placement_input(Event::LeftUp(release, mods, 150))
        else {
            return Err(format!("{case}: no desktop placement").into());
        };
        assert_eq!(model.commit_layout(command)?.revision, revision + 1);
        assert_eq!(cells(&model), wanted, "{case}: matches Explorer");
        assert!(model.placement_preview().is_none(), "{case}");
        model.commit_layout(Command::Undo)?;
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
    let mut model = Model::with_layout(
        &ReplayHost::new(&seeds),
        Area {
            work,
            monitor: work,
        },
        144,
        Some(None),
        None,
    )?;
    let at = |model: &Model, id| {
        model
            .visuals
            .iter()
            .find(|row| row.item.id == id)
            .unwrap()
            .item
    };
    let saved = model.workspace.as_ref().unwrap().model.snapshot();
    let source = at(&model, 2);
    let origin = p(source.image.left + 30, source.image.top + 28);
    let drop = p(origin.x - 230, origin.y);
    start(&mut model, origin);
    model.pointer = Some(drop);
    model.send(Event::Move(drop, Modifiers::default()));
    let preview = model.placement_preview().unwrap();
    assert_eq!(preview.frames[0].left, 0);
    assert_eq!(
        preview
            .displaced
            .iter()
            .map(|shift| shift.rect.left)
            .collect::<Vec<_>>(),
        [115, 230]
    );
    assert_eq!(model.workspace.as_ref().unwrap().model.snapshot(), saved);
    let Some(Some(desktop_layout::Intent::Commit(command))) =
        model.placement_input(Event::LeftUp(drop, Modifiers::default(), 150))
    else {
        return Err("网格推位未提交".into());
    };
    let commit = model.commit_layout(command)?;
    assert_eq!(commit.revision, saved.revision + 1);
    assert_eq!(
        [
            at(&model, 0).cell.x,
            at(&model, 1).cell.x,
            at(&model, 2).cell.x
        ],
        [115, 230, 0]
    );
    model.commit_layout(Command::Undo)?;
    assert_eq!(
        [
            at(&model, 0).cell.x,
            at(&model, 1).cell.x,
            at(&model, 2).cell.x
        ],
        [0, 115, 230]
    );
    model.commit_layout(Command::MoveDesktopItems {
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
fn moving_an_existing_grid_stack_keeps_the_lower_item_reachable_until_unstacked() -> Result<()> {
    use organizer::{Command, DesktopPixels, DesktopPlacement, Position};
    let mut model = desktop_replay(&[(p(20, 2), false), (p(135, 152), false)], None)?;
    let [lower, upper] = [0, 1].map(|id| model.entries[id].identity.clone());
    let at = |model: &Model, id| model.visuals.iter().find(|v| v.item.id == id).unwrap().item;
    model.commit_layout(Command::PlaceDesktopItems {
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
    assert_eq!(model.geometry.inspect()["stacked"], json!([lower]));
    model.commit_layout(Command::MoveDesktopItems {
        items: vec![upper.clone(), lower.clone()],
        position: Position { x: 460, y: 301 },
    })?;
    assert_eq!(at(&model, 0).cell, p(690, 452));
    assert_eq!(at(&model, 1).cell, p(690, 452));
    assert_eq!(model.geometry.inspect()["stacked"], json!([lower]));
    assert_eq!(model.input.hit(&model.hit_layout(), p(730, 480)), Some(1));
    model.commit_layout(Command::MoveDesktopItems {
        items: vec![upper],
        position: Position { x: 537, y: 301 },
    })?;
    assert_eq!(at(&model, 0).cell, p(690, 452));
    assert_eq!(at(&model, 1).cell, p(805, 452));
    assert_eq!(model.geometry.inspect()["stacked"], json!([]));
    assert_eq!(model.input.hit(&model.hit_layout(), p(730, 480)), Some(0));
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
    let mut model = desktop_replay(&seeds, Some(store.clone()))?;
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
    model.commit_layout(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Free,
    })?;
    assert!(!model.workspace.as_ref().unwrap().model.can_undo());
    let a_before = at(&model, 0);
    let grab = p(a_before.image.left + 22, a_before.image.top + 33);
    let dest = p(
        grab.x + b.cell.x - a_before.cell.x,
        grab.y + b.cell.y - a_before.cell.y,
    );
    start(&mut model, grab);
    model.pointer = Some(dest);
    model.send(Event::Move(dest, Modifiers::default()));
    let preview = model.placement_preview().unwrap();
    assert!(preview.displaced.is_empty());
    let Some(Some(desktop_layout::Intent::Commit(command))) =
        model.placement_input(Event::LeftUp(dest, Modifiers::default(), 150))
    else {
        return Err("任意位置未提交".into());
    };
    model.commit_layout(command)?;
    let same = p(b.image.left + 28, b.image.top + 32);
    let matches = |model: &Model| model.input.hit(&model.hit_layout(), same);
    assert_eq!(matches(&model), Some(0));
    assert_eq!(at(&model, 1).cell, b.cell);
    let next_store = store.with_extension("preview.json");
    fs::copy(&store, &next_store)?;
    let cold = desktop_replay(&seeds, Some(next_store.clone()))?;
    assert_eq!(matches(&cold), Some(0));
    assert_eq!(cold.geometry.desktop_mode, DesktopPlacementMode::Free);
    assert_eq!(at(&cold, 0).cell, b.cell);
    drop(cold);
    model.commit_layout(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Grid,
    })?;
    assert_eq!(matches(&model), Some(0));
    model.commit_layout(Command::Undo)?;
    assert_eq!(model.geometry.desktop_mode, DesktopPlacementMode::Grid);
    assert_eq!(matches(&model), Some(1));
    model.commit_layout(Command::SetDesktopPlacementMode {
        mode: DesktopPlacementMode::Free,
    })?;
    model.commit_layout(Command::MoveDesktopItems {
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
fn a_saturated_primary_retains_every_project_through_refresh_and_restart() -> Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};
    let name = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let store = std::env::temp_dir().join(format!(
        "desktop-saturation-{}-{name}.json",
        std::process::id()
    ));
    let seeds = [(p(45, 60), false); 120];
    let mut model = desktop_replay(&seeds[..3], Some(store.clone()))?;
    model.commit_layout(organizer::Command::SetDesktopPlacementMode {
        mode: organizer::DesktopPlacementMode::Free,
    })?;
    model.reload(&ReplayHost::new(&seeds))?;
    assert!(!model.geometry.overflow.is_empty());
    assert_eq!(
        model.visuals.len() + model.geometry.overflow.len(),
        seeds.len()
    );
    assert_eq!(
        model
            .workspace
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
    let current = model.workspace.as_ref().unwrap().model.snapshot();
    drop(model);
    let mut restarted = desktop_replay(&seeds, Some(store.clone()))?;
    assert!(!restarted.geometry.overflow.is_empty());
    assert_eq!(
        restarted.workspace.as_ref().unwrap().model.snapshot(),
        current
    );
    restarted.reload(&ReplayHost::new(&seeds[..3]))?;
    assert!(restarted.geometry.overflow.is_empty());
    assert_eq!(restarted.visuals.len(), 3);
    drop(restarted);
    fs::remove_file(store.with_extension("lock"))?;
    fs::remove_file(store)?;
    Ok(())
}

#[test]
fn legacy_agent_exact_placement_keeps_its_strict_occupancy_and_bounds_contract() -> Result<()> {
    use organizer::{Command, ItemPlacement, Position};
    let seeds = [(p(44, 60), false), (p(44, 180), false)];
    let mut model = desktop_replay(&seeds, None)?;
    let before = model.workspace.as_ref().unwrap().model.snapshot();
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
                .commit_layout(Command::SetDesktopPositions {
                    items: vec![ItemPlacement {
                        item,
                        position: Some(Position {
                            x: to.x * 2 / 3,
                            y: to.y * 2 / 3
                        })
                    }],
                })
                .is_err()
        );
        assert_eq!(model.workspace.as_ref().unwrap().model.snapshot(), before);
    }
    let item = model.entries[0].identity.clone();
    assert!(
        model
            .commit_layout(Command::SetDesktopPositions {
                items: vec![ItemPlacement {
                    item,
                    position: Some(Position { x: 20000, y: 10 })
                }],
            })
            .is_err()
    );
    assert_eq!(model.workspace.as_ref().unwrap().model.snapshot(), before);
    Ok(())
}

#[test]
fn a_transient_rename_roster_keeps_selection_and_rebinds_only_after_converging() -> Result<()> {
    use organizer::{Command, ItemPlacement, ModelError, Position};
    let seeds = [(p(45, 60), false)];
    let host = ReplayHost::new(&seeds);
    let mut model = desktop_replay(&seeds, None)?;
    let item = model.entries[0].identity.clone();
    let initial_id = model.entries[0].id;
    let position = Some(Position { x: 200, y: 200 });
    model.commit_layout(Command::SetDesktopPositions {
        items: vec![ItemPlacement {
            item: item.clone(),
            position,
        }],
    })?;
    let hot = model.visuals[0].icon;
    let at = p(hot.left + 8, hot.top + 8);
    model.send(Event::Focus(true));
    model.send(Event::LeftDown(at, Modifiers::default(), 1));
    model.send(Event::LeftUp(at, Modifiers::default(), 2));
    assert_eq!(model.input.selected(), &BTreeSet::from([initial_id]));
    let retained = model.workspace.as_ref().unwrap().model.snapshot();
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
    assert_eq!(model.workspace.as_ref().unwrap().model.snapshot(), retained);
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
        model.workspace.as_ref().unwrap().model.snapshot().items[0].position,
        position
    );
    Ok(())
}

struct LayoutFixture(PathBuf);

impl LayoutFixture {
    fn new() -> Result<Self> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("placement-startup-{}-{stamp}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }

    fn file(&self) -> PathBuf {
        self.0.join("layout.json")
    }
}

impl Drop for LayoutFixture {
    fn drop(&mut self) {
        let file = self.file();
        let _ = fs::remove_file(file.with_extension("lock"));
        let _ = fs::remove_file(file);
        let _ = fs::remove_dir(&self.0);
    }
}

fn native(align: bool) -> crate::desktop::NativePlacement {
    crate::desktop::NativePlacement {
        auto_arrange: Some(false),
        align_to_grid: Some(align),
    }
}

#[test]
fn native_placement_is_a_first_layout_default_and_explicit_same_mode_survives_restart() -> Result<()>
{
    let fixture = LayoutFixture::new()?;
    let file = fixture.file();
    let free = organizer::DesktopPlacementMode::Free;
    {
        let mut workspace = Workspace::load(&[], Some(file.clone()), native(false), None)?;
        assert_eq!(workspace.model.snapshot().desktop_placement_mode, free);
        assert_eq!(workspace.model.revision(), 0);
        assert!(!file.exists());

        // Selecting the inherited mode does not change geometry/revision;
        // persisting it still makes that explicit choice survive a restart.
        let commit = workspace
            .model
            .apply(organizer::Command::SetDesktopPlacementMode { mode: free })?;
        assert!(commit.change.is_none());
        workspace.save_mode_if_new(&workspace.model)?;
        assert!(file.is_file());
    }
    let reopened = Workspace::load(&[], Some(file), native(true), None)?;
    assert_eq!(reopened.model.snapshot().desktop_placement_mode, free);
    assert_eq!(reopened.model.revision(), 0);
    Ok(())
}

#[test]
fn native_placement_never_reinterprets_an_existing_layout_or_preview() -> Result<()> {
    let grid = organizer::DesktopPlacementMode::Grid;
    let preview = Workspace::load(&[], None, native(false), None)?;
    assert_eq!(preview.model.snapshot().desktop_placement_mode, grid);

    let fixture = LayoutFixture::new()?;
    let file = fixture.file();
    // Old Grid layouts omitted the property, so keep their Grid behavior.
    let legacy = b" {\n  \"version\": 1,\n  \"layout\": { \"revision\": 7 }\n}\n";
    fs::write(&file, legacy)?;
    let layout = Workspace::load(&[], Some(file.clone()), native(false), None)?;
    assert_eq!(layout.model.snapshot().desktop_placement_mode, grid);
    assert_eq!(layout.model.revision(), 7);
    layout.save_mode_if_new(&layout.model)?;
    assert_eq!(fs::read(file)?, legacy);
    Ok(())
}

#[test]
fn first_start_migrates_only_native_layout_and_keeps_old_file() -> Result<()> {
    let dir = LayoutFixture::new()?;
    let legacy = dir.0.join("organizer-layout.json");
    let store = dir.0.join(desktop_layout::LAYOUT_FILE);
    let rows = [(p(45, 152), false), (p(45, 302), false)];
    let host = ReplayHost::new(&rows);
    let id = crate::host::shell_identity(Path::new("fixture-0"));
    let member = crate::host::shell_identity(Path::new("fixture-1"));
    let data = serde_json::to_vec(&json!({
        "version": 1, "layout": {
            "revision": 7,
            "desktop_placement_mode": "free",
            "positions": { id.as_str(): {"x":200,"y":220} },
            "boxes": {"1": {"members": [member.as_str()]}},
        }
    }))?;
    fs::write(&legacy, &data)?;
    let work = RECT {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 800,
    };
    let area = Area {
        work,
        monitor: work,
    };
    let preview = Model::with_layout(&host, area, 144, Some(Some(store.clone())), None)?;
    assert_eq!(preview.workspace.as_ref().unwrap().model.revision(), 0);
    assert_eq!(
        preview.geometry.desktop_mode,
        organizer::DesktopPlacementMode::Grid
    );
    assert!(
        !store.is_file(),
        "a same-name preview must not use its neighboring legacy state"
    );
    drop(preview);

    let mut model = Model::with_layout(&host, area, 144, Some(Some(store.clone())), Some(&legacy))?;
    let snapshot = model.workspace.as_ref().unwrap().model.snapshot();
    let positions: BTreeMap<_, _> = snapshot
        .items
        .iter()
        .map(|v| (&v.item.id, v.position))
        .collect();
    assert_eq!(positions[&id], Some(organizer::Position { x: 200, y: 220 }));
    assert_eq!(
        positions[&member], None,
        "real former members use the Shell anchor"
    );
    assert_eq!(model.visuals.len(), 2);
    assert!(store.is_file());
    model.commit_layout(organizer::Command::SetDesktopPlacementMode {
        mode: organizer::DesktopPlacementMode::Grid,
    })?;
    drop(model);
    assert_eq!(fs::read(&legacy)?, data);
    let reopened = Model::with_layout(&host, area, 144, Some(Some(store.clone())), Some(&legacy))?;
    assert_eq!(
        reopened.geometry.desktop_mode,
        organizer::DesktopPlacementMode::Grid
    );
    drop(reopened);
    fs::remove_file(store.with_extension("lock"))?;
    fs::remove_file(store)?;
    fs::remove_file(legacy)?;
    Ok(())
}

#[test]
fn agent_round_trip_accepts_only_the_new_desktop_route() -> Result<()> {
    use windows::Win32::Foundation::HANDLE;
    attached::with_owned_layer_fixtures(|[controller, layer]| {
        assert!(transfer::allow_outbound_release(layer, layer));
        assert!(!transfer::allow_outbound_release(layer, controller));

        // A real HWND carrying the former edition's route is invisible to the new client.
        let old_route = w!("DesktopOrganizer.OrganizeLayer.v1");
        unsafe {
            SetPropW(controller, old_route, Some(HANDLE(layer.0)))?;
        }
        assert!(!desktop_ipc::has_route(controller));
        desktop_ipc::set_route(controller, layer)?;
        assert!(desktop_ipc::has_route(controller));

        let rows = [(p(45, 152), false), (p(45, 302), false)];
        let state = Rc::new(Window {
            host: Rc::new(ReplayHost::new(rows)),
            model: RefCell::new(desktop_replay(&rows, None)?),
            busy: Cell::new(false),
            inspect: None,
            folder_icons: RefCell::new(None),
            transfer: RefCell::new(None),
            target_cache: Default::default(),
        });
        unsafe {
            SetWindowLongPtrW(layer, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
        }
        let result = (|| -> Result<()> {
            let request = |value: Value| desktop_ipc::exchange_for_test(layer, &value);
            let read = request(json!({"version":1,"op":"snapshot"}))?;
            assert_eq!(read["snapshot"]["items"].as_array().unwrap().len(), 2);
            let id = &read["snapshot"]["items"][0]["id"];
            assert!(id.is_string());
            assert!(read["snapshot"].get("boxes").is_none());

            let placed = request(json!({
                "version":1,"op":"commit","if_revision":0,
                "command":{"kind":"set_desktop_positions","items":[{"item":id,"position":{"x":200,"y":200}}]}
            }))?;
            assert_eq!(placed["ok"], true);
            assert_eq!(placed["snapshot"]["revision"], 1);
            assert!(
                placed["ui"]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["item_id"] == *id && v["cell"] == json!([300, 300]))
            );
            let stale = request(
                json!({"version":1,"op":"commit","if_revision":0,"command":{"kind":"undo"}}),
            )?;
            assert_eq!(stale["ok"], false);
            let removed = request(json!({"version":1,"op":"commit","command":{"kind":"add_box"}}))?;
            assert_eq!(removed["ok"], false);
            Ok(())
        })();
        unsafe {
            SetWindowLongPtrW(layer, GWLP_USERDATA, 0);
        }
        result
    })
}

//! Persisted mixed-phase positions at the captured 144-DPI work area.
use super::*;
use organizer::{Command, DesktopPixels, DesktopPlacement};

fn cell(model: &Model, id: usize) -> Point {
    model
        .visuals
        .iter()
        .find(|v| v.item.id == id)
        .unwrap()
        .item
        .cell
}

fn preview_cell(rect: Rect) -> Point {
    p(rect.left, rect.top)
}

fn save_cells(model: &mut Model, rows: &[(usize, Point)]) -> Result<()> {
    model.commit_organizer(Command::PlaceDesktopItems {
        items: rows
            .iter()
            .map(|&(id, at)| DesktopPlacement {
                item: model.entries[id].identity.clone(),
                pixels: DesktopPixels {
                    x: at.x,
                    y: at.y,
                    dpi: 144,
                },
            })
            .collect(),
        grid_stack: BTreeSet::new(),
    })?;
    Ok(())
}

fn begin_drag(model: &mut Model, id: usize, aimed: Point) -> (Point, Point) {
    let at = cell(model, id);
    let grab = p(at.x + 44, at.y + 40);
    let release = p(aimed.x + grab.x - at.x, aimed.y + grab.y - at.y);
    start(model, grab);
    model.pointer = Some(release);
    model.send(Event::Move(release, Modifiers::default()));
    (grab, release)
}

fn commit_drop(model: &mut Model, release: Point) -> Result<()> {
    let Some(Some(organization::Intent::Commit(command))) =
        model.organize_input(Event::LeftUp(release, Modifiers::default(), 150))
    else {
        return Err("expected organizer placement".into());
    };
    model.commit_organizer(command)?;
    Ok(())
}

#[test]
fn dragging_over_a_stored_off_grid_occupant_reuses_the_work_area_lattice() -> Result<()> {
    let native = [
        p(690, 152),
        p(920, 152),
        p(920, 302),
        p(920, 452),
        p(1035, 152),
    ];
    let seeds = native.map(|at| (p(at.x + 20, at.y), false));
    let initial = [native[0], p(944, 146), native[2], native[3], p(1035, 146)];
    let expected = [native[1], native[2], native[3], p(920, 602), initial[4]];
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let store = std::env::temp_dir().join(format!(
        "desktop-grid-phase-{}-{timestamp}.json",
        std::process::id()
    ));
    let open = || {
        Model::with_organizer(
            &ReplayHost::recorded_shell_order(&seeds),
            Area {
                work: dense::WORK,
                monitor: dense::WORK,
            },
            144,
            Some(Some(store.clone())),
        )
    };
    let cells = |m: &Model| [0, 1, 2, 3, 4].map(|id| cell(m, id));
    let mut model = open()?;
    model.send(Event::Focus(true));
    save_cells(&mut model, &[(1, initial[1]), (4, initial[4])])?;
    assert_eq!(cells(&model), initial);
    let revision = model.organizer.as_ref().unwrap().model.revision();

    let (press, release) = begin_drag(&mut model, 0, initial[1]);
    let preview = model.organizer_placement_preview().unwrap();
    assert_eq!(
        preview_cell(preview.frames[0]),
        expected[0],
        "the stored +24/-6 target must not become the grab anchor's grid phase"
    );
    assert_eq!(
        preview
            .displaced
            .iter()
            .map(|shift| preview_cell(shift.rect))
            .collect::<Vec<_>>(),
        expected[1..4],
        "the pushed items must share that same phase"
    );
    assert_eq!(cells(&model), initial, "no preview writes");

    model.pointer = Some(press);
    model.send(Event::Move(press, Modifiers::default()));
    assert!(matches!(
        model.organize_input(Event::LeftUp(press, Modifiers::default(), 150)),
        Some(None)
    ));
    assert_eq!(cells(&model), initial);
    assert_eq!(model.organizer.as_ref().unwrap().model.revision(), revision);

    let (_, last) = begin_drag(&mut model, 0, initial[1]);
    assert_eq!(last, release);
    commit_drop(&mut model, last)?;
    assert_eq!(cells(&model), expected);
    assert_eq!(
        model.organizer.as_ref().unwrap().model.revision(),
        revision + 1
    );
    model.commit_organizer(Command::Undo)?;
    assert_eq!(cells(&model), initial);

    let (_, last) = begin_drag(&mut model, 0, initial[1]);
    commit_drop(&mut model, last)?;
    drop(model);
    let recovered = open()?;
    assert_eq!(cells(&recovered), expected);
    drop(recovered);
    fs::remove_file(store.with_extension("lock"))?;
    fs::remove_file(store)?;
    Ok(())
}

#[test]
fn mixed_phase_group_reserves_the_grabbed_slot_without_inventing_a_stack() -> Result<()> {
    let seeds = [(p(940, 152), false), (p(1055, 152), false)];
    let mut model = organizer_replay(&seeds, None)?;
    let before = [p(944, 146), p(920, 152)];
    save_cells(&mut model, &[(0, before[0]), (1, before[1])])?;
    model.send(Event::Focus(true));
    model.send(Event::Key(
        Key::A,
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    ));
    assert_eq!(model.input.selected(), &BTreeSet::from([0, 1]));
    let target = p(805, 452);
    let grab = p(before[1].x + 27, before[1].y + 40);
    let release = p(target.x + 27, target.y + 40);
    assert_eq!(model.input.painted_hit(&model.hit_layout(), grab), Some(1));
    start(&mut model, grab);
    model.pointer = Some(release);
    model.send(Event::Move(release, Modifiers::default()));
    let expected = [p(920, 452), target];
    let preview = model.organizer_placement_preview().unwrap();
    assert_eq!(
        preview
            .frames
            .iter()
            .copied()
            .map(preview_cell)
            .collect::<Vec<_>>(),
        expected
    );
    assert!(!preview.stacked);
    assert!(preview.displaced.is_empty());
    commit_drop(&mut model, release)?;
    assert_eq!([cell(&model, 0), cell(&model, 1)], expected);
    model.commit_organizer(Command::Undo)?;
    assert_eq!([cell(&model, 0), cell(&model, 1)], before);
    Ok(())
}

#[test]
fn an_off_grid_shell_return_is_exact_only_without_a_displacement_queue() -> Result<()> {
    let native = p(944, 146);
    let original = p(690, 152);
    for (neighbor, touches_icon) in [(p(1035, 152), false), (p(920, 152), true)] {
        let seeds = [
            (p(native.x + 20, native.y), false),
            (p(neighbor.x + 20, neighbor.y), false),
        ];
        let mut model = organizer_replay(&seeds, None)?;
        save_cells(&mut model, &[(0, original), (1, neighbor)])?;
        model.send(Event::Focus(true));
        let (_, release) = begin_drag(&mut model, 0, native);
        let preview = model.organizer_placement_preview().unwrap();
        let target = if touches_icon { p(920, 152) } else { native };
        let shifted = if touches_icon {
            vec![p(920, 302)]
        } else {
            vec![]
        };
        assert_eq!(preview_cell(preview.frames[0]), target);
        assert_eq!(
            preview
                .displaced
                .iter()
                .map(|shift| preview_cell(shift.rect))
                .collect::<Vec<_>>(),
            shifted
        );
        commit_drop(&mut model, release)?;
        assert_eq!(cell(&model, 0), target);
        assert_eq!(
            cell(&model, 1),
            shifted.first().copied().unwrap_or(neighbor)
        );
    }
    Ok(())
}

#[test]
fn leaving_a_saved_off_grid_cell_respects_the_mode_without_rewriting_on_cancel() -> Result<()> {
    use organizer::DesktopPlacementMode;
    let old = p(944, 146);
    let aimed = p(714, 296);
    for (mode, expected) in [
        (DesktopPlacementMode::Grid, p(690, 302)),
        (DesktopPlacementMode::Free, aimed),
    ] {
        let mut model = organizer_replay(&[(p(940, 152), false)], None)?;
        save_cells(&mut model, &[(0, old)])?;
        model.commit_organizer(Command::SetDesktopPlacementMode { mode })?;
        model.send(Event::Focus(true));
        assert_eq!(cell(&model, 0), old);
        let revision = model.organizer.as_ref().unwrap().model.revision();
        let (_, release) = begin_drag(&mut model, 0, aimed);
        assert_eq!(
            preview_cell(model.organizer_placement_preview().unwrap().frames[0]),
            expected
        );
        model.send(Event::Cancel);
        assert_eq!(model.organizer.as_ref().unwrap().model.revision(), revision);
        assert_eq!(cell(&model, 0), old);
        let (_, next) = begin_drag(&mut model, 0, aimed);
        assert_eq!(next, release);
        commit_drop(&mut model, next)?;
        assert_eq!(cell(&model, 0), expected);
        model.commit_organizer(Command::Undo)?;
        assert_eq!(cell(&model, 0), old);
    }
    Ok(())
}

//! Anonymous Explorer samples: compare *all* fixture anchors, not only the grabbed icon.
use super::*;
use serde::Deserialize;

#[derive(Deserialize)]
struct Capture {
    matrix_ordinary_density: Matrix,
}
#[derive(Deserialize)]
struct Matrix {
    fixture_position_order: Vec<String>,
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    case: String,
    dragged_from: String,
    selected_before: Vec<String>,
    before_anchors_client_px: Vec<[i32; 2]>,
    after_anchors_client_px: Vec<[i32; 2]>,
    press_screen_px: [i32; 2],
    motion_points_requested_screen_px: Vec<[i32; 2]>,
    requested_release_screen_px: [i32; 2],
    cursor_after_injection_screen_px: [i32; 2],
    escape_before_release: bool,
}

#[test]
fn recorded_ordinary_explorer_drops_match_all_fixture_anchors() -> Result<()> {
    let matrix = serde_json::from_str::<Capture>(include_str!(
        "../../../self_draw_desktop_evidence/native/desktop-drag-observations.json"
    ))?
    .matrix_ordinary_density;
    let pt = |[x, y]: [i32; 2]| p(x, y);
    let id = |alias: &String| {
        matrix
            .fixture_position_order
            .iter()
            .position(|name| name == alias)
            .unwrap()
    };
    let plain = Modifiers::default();
    for row in matrix.cases {
        let seeds: Vec<_> = row
            .before_anchors_client_px
            .iter()
            .map(|&at| (pt(at), false))
            .collect();
        let work = dense::WORK;
        // Absolute device injection can finish one physical pixel from the requested position.
        for endpoint in [
            row.requested_release_screen_px,
            row.cursor_after_injection_screen_px,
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
            let anchors = |m: &Model| {
                (0..seeds.len())
                    .map(|id| {
                        let item = m.visuals.iter().find(|v| v.item.id == id).unwrap();
                        [item.icon.left, item.item.cell.y]
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(anchors(&model), row.before_anchors_client_px);
            model.send(Event::Focus(true));
            for (i, alias) in row.selected_before.iter().enumerate() {
                let cell = seeds[id(alias)].0;
                let at = p(cell.x + 36, cell.y + 40);
                let mods = Modifiers {
                    ctrl: i > 0,
                    ..plain
                };
                let time = 50 + 600 * i as u32;
                model.send(Event::LeftDown(at, mods, time));
                model.send(Event::LeftUp(at, mods, time + 10));
            }
            let press = pt(row.press_screen_px);
            model.send(Event::LeftDown(press, plain, 2000));
            assert_eq!(
                model.input.pressed_drag_item(),
                Some(id(&row.dragged_from)),
                "{}",
                row.case
            );
            for &sample in row.motion_points_requested_screen_px.iter().skip(1) {
                let at = pt(sample);
                model.pointer = Some(at);
                model.send(Event::Move(at, plain));
                let preview = model.organizer_placement_preview().unwrap();
                let drag = preview.pointer_drag.unwrap();
                assert_eq!(
                    drag.delta,
                    p(at.x - press.x, at.y - press.y),
                    "{}",
                    row.case
                );
            }
            assert_eq!(anchors(&model), row.before_anchors_client_px);
            if row.escape_before_release {
                model.send(Event::Key(Key::Escape, plain));
            }
            let at = pt(endpoint);
            if let Some(Some(organization::Intent::Commit(command))) =
                model.organize_input(Event::LeftUp(at, plain, 2400))
            {
                model.commit_organizer(command)?;
            }
            assert_eq!(
                anchors(&model),
                row.after_anchors_client_px,
                "{} release {endpoint:?}",
                row.case
            );
            if row.before_anchors_client_px != row.after_anchors_client_px {
                model.commit_organizer(organizer::Command::Undo)?;
                assert_eq!(
                    anchors(&model),
                    row.before_anchors_client_px,
                    "{} undo",
                    row.case
                );
            } else {
                assert_eq!(
                    model.organizer.as_ref().unwrap().model.revision(),
                    0,
                    "{} no-op",
                    row.case
                );
            }
        }
    }
    Ok(())
}

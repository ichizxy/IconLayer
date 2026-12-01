//! A real-desktop trace replay through the preview model, without a visible or
//! hidden HWND, native input, command execution, or a second live desktop run.
use super::*;
use crate::fixture::{Fixture, PreviewHost};

#[test]
#[ignore = "requires the disposable paired fixture written by the opted-in real desktop test"]
fn replay_real_desktop_fixture_without_window() -> Result<()> {
    let base = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join("test/output/self-draw-desktop");
    let capture = base.join("real-desktop-test");
    let output = capture.join("model-replay");
    let trace: Value = serde_json::from_slice(&fs::read(capture.join("real-live.json"))?)?;
    let child = trace["preview_fixture_child"]
        .as_str()
        .ok_or("No paired fixture")?;
    let fixture = Fixture::prepare(Some(base.join(child)))?;
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None)?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _apartment = Apartment;
    let host = PreviewHost::new(fixture, true)?;
    let area = Area::current(HWND::default())?;
    let mut model = Model::new(&host, area, 144)?;
    let geometry = trace["geometry"].as_array().ok_or("No real geometry")?;
    assert_eq!(geometry.len(), 3);
    assert_eq!(model.entries.len(), 3);
    assert_eq!(model.profile.grid.step, Point { x: 115, y: 150 });
    assert_eq!(model.profile.icon, 74);
    assert!(!model.profile.limits.single_click);
    let read_point = |array: &Value| -> Option<Point> {
        Some(Point {
            x: array[0].as_i64()? as i32,
            y: array[1].as_i64()? as i32,
        })
    };
    let slots: Vec<_> = geometry
        .iter()
        .map(|row| read_point(&row["desktop_anchor"]).ok_or("Missing desktop anchor"))
        .collect::<std::result::Result<_, _>>()?;
    let ids: Vec<_> = model.entries.iter().map(|entry| entry.id).collect();
    for (i, id) in ids.iter().enumerate() {
        model.positions.insert(
            *id,
            Point {
                x: slots[i].x - model.profile.inset.x - area.work.left,
                y: slots[i].y - area.work.top,
            },
        );
    }
    model.layout()?;
    for (id, row) in ids.iter().zip(geometry) {
        let cell = read_point(&row["cell"]).ok_or("Missing captured cell")?;
        assert_eq!(
            model.positions.get(id),
            Some(&Point {
                x: cell.x - area.work.left,
                y: cell.y - area.work.top,
            }),
            "Cannot compare after the grid cell moved"
        );
    }
    let alias = |id| {
        ids.iter()
            .position(|item| *item == id)
            .map(|i| ["A", "B", "C"][i])
    };
    let inspected = model.inspect();
    let mut rows: Vec<Value> = Vec::new();
    let snapshot = |model: &Model, name, action: Option<Action>| {
        json!({
            "stage": name,
            "fixture_selection": model.input.selected().iter().filter_map(|v| alias(*v)).collect::<Vec<_>>(),
            "focus": model.input.focus().and_then(alias),
            "anchor": model.input.anchor().and_then(alias),
            "tracking": model.input.tracking(),
            "marquee": model.input.marquee().map(|r| [r.left, r.top, r.right, r.bottom]),
            "action": action.map(|v| format!("{v:?}")),
        })
    };
    let cursor = |i: usize, dx, dy| Point {
        x: slots[i].x + dx - area.work.left,
        y: slots[i].y + dy - area.work.top,
    };
    let plain = Modifiers::default();
    let ctrl = Modifiers {
        ctrl: true,
        ..plain
    };
    let shift = Modifiers {
        shift: true,
        ..plain
    };
    let _ = model.send(Event::Focus(true));
    for (i, stage, mods, time) in [
        (0, "plain_click_A", plain, 0),
        (1, "ctrl_click_B", ctrl, 330),
        (1, "ctrl_click_selected_B", ctrl, 660),
        (1, "shift_click_B", shift, 990),
    ] {
        let at = cursor(i, 36, 30);
        let down = model.send(Event::LeftDown(at, mods, time));
        rows.push(snapshot(&model, format!("{stage}_down"), down));
        let up = model.send(Event::LeftUp(at, mods, time + 10));
        rows.push(snapshot(&model, stage.to_owned(), up));
    }
    let blank = cursor(0, -8, 143);
    let wide = cursor(1, 65, 18);
    let narrow = cursor(0, 65, 18);
    let marquee = [
        ("marquee_down", Event::LeftDown(blank, plain, 1320)),
        ("marquee_wide_move", Event::Move(wide, plain)),
        ("marquee_narrow_move", Event::Move(narrow, plain)),
        ("marquee_released", Event::LeftUp(narrow, plain, 2120)),
    ];
    for (stage, next) in marquee.into_iter().chain([
        ("right_click_A_down", Event::RightDown(cursor(0, 36, 30))),
        ("right_click_A_menu", Event::RightUp(cursor(0, 36, 30))),
        (
            "double_click_C_down_1",
            Event::LeftDown(cursor(2, 36, 30), plain, 3100),
        ),
        (
            "double_click_C_up_1",
            Event::LeftUp(cursor(2, 36, 30), plain, 3110),
        ),
        (
            "double_click_C_down_2",
            Event::LeftDown(cursor(2, 36, 30), plain, 3215),
        ),
        (
            "double_click_C_up_2",
            Event::LeftUp(cursor(2, 36, 30), plain, 3225),
        ),
    ]) {
        let action = model.send(next);
        rows.push(snapshot(&model, stage.to_owned(), action));
    }
    let native = trace["events"].as_array().ok_or("No native event trace")?;
    let mut comparison = Vec::new();
    for (stage, _) in &marquee[1..] {
        let observation = native
            .iter()
            .find(|row| row["stage"] == *stage)
            .ok_or("Missing captured marquee stage")?;
        let replay = rows.iter().find(|row| row["stage"] == *stage).unwrap();
        if *stage != "marquee_wide_move" {
            for key in ["fixture_selection", "focus", "anchor"] {
                assert_eq!(replay[key], observation[key], "{stage}: {key}");
            }
            assert_eq!(replay["tracking"], observation["capture"], "{stage}");
            assert!(replay["action"].is_null(), "{stage}");
        }
        comparison.push(json!({"stage":stage,"native":observation,"replay":replay}));
    }
    // The captured native sequence went on to right-click A, not to the
    // keyboard. Replay a separate branch from the same pre-marquee state.
    model.input = Input::default();
    let b = cursor(1, 36, 30);
    for event in [
        Event::Focus(true),
        Event::LeftDown(b, plain, 990),
        Event::LeftUp(b, plain, 1000),
    ]
    .into_iter()
    .chain(marquee.map(|(_, event)| event))
    {
        assert!(model.send(event).is_none());
    }
    let right = model.send(Event::Key(Key::Right, ctrl));
    assert!(right.is_none());
    assert_eq!(model.input.focus(), Some(ids[2]));
    assert_eq!(model.input.anchor(), Some(ids[0]));
    assert_eq!(
        model.input.selected().iter().copied().collect::<Vec<_>>(),
        [ids[0]]
    );
    let after_right = snapshot(&model, "ctrl_right".to_owned(), right);
    let enter = model.send(Event::Key(Key::Enter, plain));
    assert_eq!(enter, Some(Action::Open(vec![ids[0]])));
    let point_on_screen = |p: Point| [p.x + area.work.left, p.y + area.work.top];
    let table = json!({
        "scope":"Actual preview Model, production fixture icon loading/layout, and exact native pointer coordinates; no preview HWND, system capture, Shell commands, or device input",
        "retained_fixture":child,
        "projection": inspected,
        "events":rows,
        "marquee_points_screen":{
            "down":point_on_screen(blank),"wide":point_on_screen(wide),"narrow_and_release":point_on_screen(narrow)
        },
        "marquee_comparison":comparison,
        "keyboard_followup":{
            "scope":"Preview-only branch from B and the same marquee; original native trace contains no keyboard follow-up",
            "events":[after_right,snapshot(&model,"enter".to_owned(),enter)]
        }
    });
    fs::create_dir_all(&output)?;
    for entry in &model.entries {
        let id = alias(entry.id).ok_or("Unknown projected fixture entry")?;
        fs::write(
            output.join(format!("preview-{id}-icon.bgra")),
            &entry.icon.bytes,
        )?;
    }
    fs::write(
        output.join("paired-preview-replay.json"),
        serde_json::to_vec_pretty(&table)?,
    )?;
    Ok(())
}

//! The final visibility path exercised on two actual desktop child layers.
//! The parent, taskbar sentinel, and every Shell target are privately owned.
use super::*;
use crate::desktop::{NativeEntry, Pidl};
use crate::window::live_open_check::{IsolatedDesktop, pump, shortcut, write_bitmap};
use organizer::{Bounds, BoxId, Command, DockEdge, DockSettings};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::{
    Win32::{
        Foundation::POINTL, System::SystemServices::MK_LBUTTON,
        UI::Shell::SHCreateItemFromParsingName,
    },
    core::PCWSTR,
};

#[test]
#[ignore = "private non-input desktop; creates a headless local Shell canary and two official layers"]
fn organizer_m4_visibility_publishes_two_layers_and_keeps_shell_targets() {
    std::thread::spawn(|| check().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

const WIDTH: i32 = 800;
const HEIGHT: i32 = 500;
const SAMPLE: Rect = Rect {
    left: 0,
    top: 0,
    right: WIDTH,
    bottom: HEIGHT,
};

fn check() -> Result<()> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "organizer-visibility-{}-{stamp}",
            std::process::id()
        ));
    fs::create_dir_all(&out)?;
    let token = format!("{stamp:032x}");
    let canary_dir = out.join(format!("m1-shell-canary-{token}"));
    fs::create_dir(&canary_dir)?;
    let canary = canary_dir.join("OpenProof.exe");
    let marker = canary_dir.join("open.jsonl");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let fixture = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/fixtures/self-draw-desktop/organizer-open-canary.rs");
    let compiled = std::process::Command::new(rustc)
        .args(["--edition=2024", "--crate-name", "m4_open_canary"])
        .arg(fixture)
        .arg("-o")
        .arg(&canary)
        .output()?;
    if !compiled.status.success() {
        return Err(String::from_utf8_lossy(&compiled.stderr)
            .into_owned()
            .into());
    }
    let _desktop = IsolatedDesktop::enter()?;
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let a = out.join("A.lnk");
    shortcut(&a, &canary, Some(Path::new(&token)))?;
    let untouched = fs::read(&a)?;
    let b = out.join("Secondary.txt");
    let incoming = out.join("Unplaced.txt");
    let folder = out.join("Physical folder");
    fs::write(&b, "secondary native tile")?;
    fs::write(&incoming, "private drop sample")?;
    fs::create_dir(&folder)?;
    let entries = [
        (&a, Point { x: 40, y: 55 }, false),
        (&folder, Point { x: 38, y: 165 }, true),
        (
            &b,
            Point {
                x: WIDTH + 32,
                y: 54,
            },
            false,
        ),
    ]
    .into_iter()
    .map(|(path, position, folder)| -> Result<_> {
        let item =
            unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(path).as_ptr()), None)? };
        Ok(NativeEntry {
            path: path.clone(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            item,
            folder,
            filesystem: true,
            position,
            desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
            renamed: None,
        })
    })
    .collect::<Result<Vec<_>>>()?;
    let inventory = Rc::new(RefCell::new(entries));
    let parent = WindowHandle(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Private parent"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            WIDTH * 2,
            HEIGHT + 30,
            None,
            None,
            None,
            None,
        )?
    });
    let taskbar = WindowHandle(unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Private taskbar sentinel"),
            WS_CHILD | WS_VISIBLE,
            0,
            HEIGHT,
            WIDTH * 2,
            30,
            Some(parent.0),
            None,
            None,
            None,
        )?
    });
    let class = unsafe { Class::register(LAYER, Some(procedure))? };
    let store = out.join("layout.json");
    let make = |i: i32| -> Result<_> {
        let rect = RECT {
            left: i * WIDTH,
            top: 0,
            right: (i + 1) * WIDTH,
            bottom: HEIGHT,
        };
        let area = Area {
            work: rect,
            monitor: rect,
        };
        let live = LiveHost::for_open_check(inventory.clone(), area, true)?
            .with_organizer_identity(i == 0);
        DesktopLayer::create(
            &class,
            parent.0,
            live,
            area,
            96,
            (i == 0).then(|| store.clone()),
        )
    };
    let layers = [make(0)?, make(1)?];
    let session = Rc::new(visibility::Session::default());
    for layer in &layers {
        layer
            .state
            .enable_visibility(layer.window.0, session.clone());
        layer.show()?;
    }
    let main = &layers[0];
    let other = &layers[1];
    {
        let mut model = main.state.model.borrow_mut();
        let item = model
            .entries
            .iter()
            .find(|entry| entry.path == a)
            .unwrap()
            .identity
            .clone();
        model.commit_organizer(Command::AddBox {
            title: "项目".into(),
            bounds: Bounds {
                x: 285,
                y: 60,
                width: 252,
                height: 232,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: item.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        for (id, edge, auto_hide) in [(2, DockEdge::Bottom, false), (3, DockEdge::Right, true)] {
            model.commit_organizer(Command::AddDock {
                title: format!("Dock {id}"),
                bounds: Bounds {
                    x: 70,
                    y: 35,
                    width: 252,
                    height: 232,
                },
                settings: DockSettings { edge, auto_hide },
            })?;
            model.commit_organizer(Command::PinItems {
                id: BoxId(id),
                items: vec![item.clone()],
                sources: Vec::new(),
                before: None,
            })?;
        }
        model.paint(main.window.0, &*main.host)?;
    }
    let taskbar_rect = get_rect(taskbar.0)?;
    let primary = icon_for(main, &a)?;
    let native_folder = icon_for(main, &folder)?;
    let secondary = icon_for(other, &b)?;
    click(other, center(secondary))?;
    click(main, center(primary))?;
    let file_before = fs::read(&store)?;
    let saved_layout = snapshots(main)["organizer"].clone();
    let selection = [
        snapshots(main)["selected"].clone(),
        snapshots(other)["selected"].clone(),
    ];
    let previous_docks = snapshots(main)["organizer_ui"]["docks"].clone();
    let dock = |id| {
        previous_docks
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
    };
    assert_eq!(dock(2)["expanded"], true, "{previous_docks}");
    assert_eq!(dock(3)["expanded"], false, "{previous_docks}");
    record(&layers, &out, "before")?;

    let blank = Point { x: 565, y: 385 };
    assert!(other.state.model.borrow().truly_blank(blank));
    click(other, blank)?;
    click(other, blank)?;
    for layer in &layers {
        let report = snapshots(layer);
        assert_eq!(report["visibility_layers"], 2);
        assert_eq!(report["content_visible"], false);
        assert_eq!(report["items"], json!([]));
        let model = layer.state.model.borrow();
        assert!(
            model
                .render
                .presented_icon(SAMPLE)
                .iter()
                .all(|&color| color == 0)
        );
    }
    assert_eq!(snapshots(main)["selected"], selection[0]);
    assert_eq!(snapshots(other)["selected"], selection[1]);
    assert_eq!(snapshots(main)["organizer_ui"]["docks"], json!([]));
    assert_eq!(snapshots(main)["organizer_ui"]["boxes"], json!([]));
    record(&layers, &out, "hidden")?;

    let open_before = main.host.open_calls.get();
    unsafe {
        SendMessageW(main.window.0, WM_SETFOCUS, None, None);
        PostMessageW(
            Some(main.window.0),
            WM_KEYDOWN,
            WPARAM(keys::VK_RETURN as usize),
            LPARAM(0),
        )?;
    }
    pump();
    click(main, center(primary))?;
    assert_eq!(main.host.open_calls.get(), open_before);
    assert!(!marker.exists());
    let at = screen(main.window.0, center(native_folder));
    let at = POINTL { x: at.x, y: at.y };
    let data = shell::drag_drop::explorer_file_data_for_test(main.window.0, &incoming)?;
    let target = main
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let mut effect = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    unsafe {
        target.DragEnter(&data, MK_LBUTTON, at, &mut effect)?;
    }
    assert_eq!(effect, DROPEFFECT_NONE);
    effect = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    unsafe {
        target.Drop(
            &data,
            windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS(0),
            at,
            &mut effect,
        )?;
    }
    assert_eq!(effect, DROPEFFECT_NONE);
    assert_eq!(fs::read_dir(&folder)?.count(), 0);

    let wall = Point { x: 625, y: 335 };
    click(main, wall)?;
    click(main, wall)?;
    assert_eq!(snapshots(main)["organizer"], saved_layout);
    for (i, layer) in layers.iter().enumerate() {
        let report = snapshots(layer);
        assert_eq!(report["content_visible"], true);
        assert_eq!(report["selected"], selection[i]);
        assert!(
            layer
                .state
                .model
                .borrow()
                .render
                .presented_icon(SAMPLE)
                .iter()
                .any(|&color| color != 0)
        );
    }
    assert_eq!(icon_for(main, &a)?, primary);
    assert_eq!(icon_for(other, &b)?, secondary);
    assert_eq!(snapshots(main)["organizer_ui"]["docks"], previous_docks);
    assert_eq!(get_rect(taskbar.0)?, taskbar_rect);
    assert!(raw_visible(taskbar.0));
    assert!(!main.state.model.borrow().truly_blank(Point {
        x: 40,
        y: HEIGHT + 10
    }));
    record(&layers, &out, "restored")?;

    click(main, center(primary))?;
    assert_eq!(main.host.open_calls.get(), open_before);
    click(main, center(primary))?;
    assert_eq!(main.host.open_calls.get(), open_before + 1);
    let deadline = Instant::now() + Duration::from_secs(4);
    while !marker.is_file() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(fs::read_to_string(&marker)?.lines().count(), 1);
    assert_eq!(fs::read(&a)?, untouched);
    assert_eq!(fs::read(&store)?, file_before);
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "private_non_input_desktop":true, "production_layer_count":2,
            "first_double_click_from_secondary":true, "second_double_click_from_primary":true,
            "both_hidden_frames_have_no_content":true, "both_restored":true,
            "layout_file_unchanged": true, "selection_and_dock_states_unchanged":true,
            "private_taskbar_sentinel_unchanged":true,
            "hidden_enter_and_icon_click_do_not_open":true, "hidden_native_folder_rejected_ole":true,
            "restored_boxed_shortcut_opened_once_using_real_shell":true
        }))?,
    )?;
    println!("{}", result.display());
    Ok(())
}

fn get_rect(hwnd: HWND) -> Result<RECT> {
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)?;
    }
    Ok(rect)
}

fn icon_for(layer: &DesktopLayer, file: &Path) -> Result<Rect> {
    let model = layer.state.model.borrow();
    let entry = model
        .entries
        .iter()
        .find(|row| row.path == file)
        .ok_or("fixture entry missing")?;
    model
        .visuals
        .iter()
        .find(|v| v.item.id == entry.id)
        .map(|v| v.icon)
        .ok_or_else(|| "fixture icon missing".into())
}

fn snapshots(layer: &DesktopLayer) -> Value {
    layer.state.model.borrow().inspect()
}

fn center(rect: Rect) -> Point {
    Point {
        x: (rect.left + rect.right) / 2,
        y: (rect.top + rect.bottom) / 2,
    }
}

fn click(layer: &DesktopLayer, at: Point) -> Result<()> {
    let data = LPARAM((i32::from(at.x as u16) | (i32::from(at.y as u16) << 16)) as isize);
    unsafe {
        PostMessageW(Some(layer.window.0), WM_LBUTTONDOWN, WPARAM(1), data)?;
        PostMessageW(Some(layer.window.0), WM_LBUTTONUP, WPARAM(0), data)?;
    }
    pump();
    Ok(())
}

fn record(layers: &[DesktopLayer], out: &Path, label: &str) -> Result<()> {
    for (i, layer) in layers.iter().enumerate() {
        let model = layer.state.model.borrow();
        fs::write(
            out.join(format!("{label}-{i}.json")),
            serde_json::to_vec_pretty(&model.inspect())?,
        )?;
        write_bitmap(
            &out.join(format!("{label}-{i}.bmp")),
            SAMPLE,
            &model.render.presented_icon(SAMPLE),
        )?;
    }
    Ok(())
}

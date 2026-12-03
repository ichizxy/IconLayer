//! Actual Control Panel Shell identity through the production window's drag input.
//! Creates no input desktop windows, changes no Windows setting and never opens the item.
use super::*;
use organizer::{Bounds, BoxId, Command, Home, ItemPlacement, Position};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            FOLDERID_ControlPanelFolder, KF_FLAG_DEFAULT, SHGetKnownFolderIDList, SICHINT_CANONICAL,
        },
    },
    core::BOOL,
};

const CONFLICT: &str = "目标位置已被其他桌面项目占用";
const CANVAS: Rect = Rect {
    left: 0,
    top: 0,
    right: 800,
    bottom: 520,
};

#[test]
#[ignore = "checks only own production HWND/modals on a private non-input desktop"]
fn organizer_control_panel_leave_box_mouse() {
    std::thread::spawn(|| check().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

struct Ole;
impl Drop for Ole {
    fn drop(&mut self) {
        unsafe { OleUninitialize() };
    }
}

fn shell_string(item: &IShellItem, field: SIGDN) -> Result<String> {
    let raw = unsafe { item.GetDisplayName(field)? };
    let string = unsafe { raw.to_string() };
    unsafe {
        CoTaskMemFree(Some(raw.0.cast()));
    }
    Ok(string?)
}

fn control_panel() -> Result<(PathBuf, String, u32)> {
    // Public Windows Known Folder → actual canonical namespace PIDL, never ShellExecute.
    let id = Pidl(unsafe {
        SHGetKnownFolderIDList(&FOLDERID_ControlPanelFolder, KF_FLAG_DEFAULT.0 as u32, None)?
    });
    let item: IShellItem = unsafe { SHCreateItemFromIDList(id.0)? };
    let source = PathBuf::from(shell_string(&item, SIGDN_DESKTOPABSOLUTEPARSING)?);
    let name = shell_string(&item, SIGDN_NORMALDISPLAY)?;
    let flags = unsafe { item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER)? };
    let resolved: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(&source).as_ptr()), None)? };
    assert_eq!(
        unsafe { item.Compare(&resolved, SICHINT_CANONICAL.0 as u32)? },
        0
    );
    assert!(!flags.contains(SFGAO_FILESYSTEM));
    Ok((source, name, flags.0))
}

fn rows(snapshot: &Value) -> &Vec<Value> {
    snapshot["items"].as_array().unwrap()
}
fn item<'a>(snapshot: &'a Value, path: &Path) -> &'a Value {
    maybe_item(snapshot, path).unwrap()
}
fn maybe_item<'a>(snapshot: &'a Value, path: &Path) -> Option<&'a Value> {
    let encoded = serde_json::to_value(path).unwrap();
    rows(snapshot).iter().find(|row| row["source"] == encoded)
}
fn point(r: &Value) -> Point {
    let v = |i: usize| r[i].as_i64().unwrap() as i32;
    Point {
        x: (v(0) + v(2)) / 2,
        y: (v(1) + v(3)) / 2,
    }
}
fn own_panel(snapshot: &Value) -> &Value {
    &snapshot["organizer"]["boxes"][0]
}
fn write_json(path: &Path, data: &Value) -> Result<()> {
    Ok(fs::write(path, serde_json::to_vec_pretty(data)?)?)
}
fn frame(probe: &Probe, path: &Path) -> Result<()> {
    let mut m = probe.state.model.borrow_mut();
    m.paint(probe.hwnd, &*probe.host)?;
    let raw = m.render.presented_rgba(CANVAS)?;
    let pixels = raw
        .chunks_exact(4)
        .map(|p| {
            let behind = (228 * (255 - u16::from(p[3])) + 127) / 255;
            let rgb = |k| (u16::from(p[k]) + behind).min(255) as u8;
            u32::from_le_bytes([rgb(0), rgb(1), rgb(2), 255])
        })
        .collect::<Vec<_>>();
    write_bitmap(path, CANVAS, &pixels)
}
fn mouse(w: HWND, msg: u32, p: Point, flags: usize) {
    let packed = (p.x as u16 as u32 | ((p.y as u16 as u32) << 16)) as isize;
    unsafe {
        SendMessageW(w, msg, Some(WPARAM(flags)), Some(LPARAM(packed)));
    }
}

fn title(h: HWND) -> String {
    let mut text = [0; 512];
    let size = unsafe { GetWindowTextW(h, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..size])
}
fn class(h: HWND) -> String {
    let mut text = [0; 96];
    let size = unsafe { GetClassNameW(h, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..size])
}
unsafe extern "system" fn collect_window(h: HWND, data: LPARAM) -> BOOL {
    unsafe {
        (&mut *(data.0 as *mut Vec<HWND>)).push(h);
    }
    BOOL(1)
}

fn release_on_private_desktop(
    isolated: &IsolatedDesktop,
    probe: &Probe,
    end: Point,
) -> Result<Value> {
    let source = probe.hwnd.0 as usize;
    let desktop = isolated.owned as usize;
    let thread = unsafe { GetCurrentThreadId() };
    let done = Arc::new(AtomicBool::new(false));
    let complete = done.clone();
    let watcher = std::thread::spawn(move || -> std::result::Result<Option<Value>, String> {
        let owner = HWND(source as _);
        if unsafe { SetThreadDesktop(desktop as _) } == 0 {
            return Err("cannot watch the owned private desktop".into());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while !complete.load(Ordering::Acquire) && Instant::now() < deadline {
            let mut windows = Vec::<HWND>::new();
            let _ = unsafe {
                EnumThreadWindows(
                    thread,
                    Some(collect_window),
                    LPARAM(&mut windows as *mut _ as isize),
                )
            };
            if let Some(modal) = windows.into_iter().find(|&h| {
                class(h) == "#32770"
                    && unsafe { GetWindow(h, GW_OWNER) }.ok() == Some(owner)
                    && unsafe { IsWindowVisible(h) }.as_bool()
            }) {
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(modal, Some(&mut pid));
                }
                if pid != std::process::id() {
                    return Err("foreign modal; no input sent".into());
                }
                let mut children = Vec::<HWND>::new();
                let _ = unsafe {
                    EnumChildWindows(
                        Some(modal),
                        Some(collect_window),
                        LPARAM(&mut children as *mut _ as isize),
                    )
                };
                let body = children
                    .into_iter()
                    .filter(|&c| class(c) == "Static")
                    .map(title)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                let caption = title(modal);
                let mut bounds = RECT::default();
                let _ = unsafe { GetWindowRect(modal, &mut bounds) };
                let recorded = json!({"caption":caption,"body":body,"owner_is_the_only_private_hwnd":true,
                    "window_rect":[bounds.left,bounds.top,bounds.right,bounds.bottom]});
                // Close only the exactly owned dialog; never post a global Enter.
                unsafe { PostMessageW(Some(modal), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                    .map_err(|e| e.to_string())?;
                return Ok(Some(recorded));
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(None)
    });
    let start = Instant::now();
    mouse(probe.hwnd, WM_LBUTTONUP, end, 0);
    done.store(true, Ordering::Release);
    let modal = watcher
        .join()
        .map_err(|_| "dialog watcher panicked")?
        .map_err(std::io::Error::other)?;
    Ok(json!({"release_ms":start.elapsed().as_millis(),"modal":modal}))
}

fn drag(
    isolated: &IsolatedDesktop,
    probe: &Probe,
    start: Point,
    end: Point,
    capture: Option<&Path>,
) -> Result<Value> {
    mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1);
    let pressed = probe.state.model.borrow().inspect();
    for i in [1, 2, 3, 4] {
        mouse(
            probe.hwnd,
            WM_MOUSEMOVE,
            Point {
                x: start.x + (end.x - start.x) * i / 4,
                y: start.y + (end.y - start.y) * i / 4,
            },
            1,
        );
    }
    let m = probe.state.model.borrow();
    let moved = m.inspect();
    assert!(
        m.input.drag().is_some(),
        "not a real item-drag threshold crossing"
    );
    let panel = m.geometry.panel_at(end).map(|panel| panel.id);
    let target = m.input.hit(&m.hit_layout(), end);
    drop(m);
    let mut marker_pixels = None;
    if let Some(path) = capture {
        frame(probe, path)?;
        if let Some(bounds) = moved["drag"]["box_insertion"]["rect"].as_array() {
            let v = |i: usize| bounds[i].as_i64().unwrap() as i32;
            let pixels = probe.state.model.borrow().render.presented_rgba(Rect {
                left: v(0),
                top: v(1),
                right: v(2),
                bottom: v(3),
            })?;
            let blue = pixels
                .chunks_exact(4)
                .filter(|p| {
                    (98..=125).contains(&p[0])
                        && (180..=202).contains(&p[1])
                        && p[2] >= 246
                        && p[3] >= 248
                })
                .count();
            marker_pixels = Some(blue);
        }
    }
    let release = release_on_private_desktop(isolated, probe, end)?;
    let final_state = probe.state.model.borrow().inspect();
    Ok(
        json!({"grab":[start.x,start.y],"release_client":[end.x,end.y],
        "pressed_selection":pressed["selected"],"gesture":moved["drag"],"hit_before_release":target,"box_at_release":panel,
        "visible_blue_marker_pixels":marker_pixels,"release":release,"after":final_state}),
    )
}

fn control_chord(probe: &Probe, key: usize) -> Result<()> {
    let mut original = [0; 256];
    if unsafe { keys::GetKeyboardState(original.as_mut_ptr()) } == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    let mut state = original;
    state[keys::VK_CONTROL as usize] |= 128;
    if unsafe { keys::SetKeyboardState(state.as_ptr()) } == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    unsafe {
        SendMessageW(probe.hwnd, WM_KEYDOWN, Some(WPARAM(key)), Some(LPARAM(1)));
    }
    if unsafe { keys::SetKeyboardState(original.as_ptr()) } == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok(())
}

fn undo(probe: &Probe) -> Result<()> {
    control_chord(probe, 0x5a)
}

fn old_move_out_menu(isolated: &IsolatedDesktop, probe: &Probe) -> Result<String> {
    let source = probe.hwnd.0 as usize;
    let desk = isolated.owned as usize;
    let tid = unsafe { GetCurrentThreadId() };
    let (ready, wait_for_menu) = std::sync::mpsc::sync_channel(0);
    let driver = std::thread::spawn(move || -> std::result::Result<String, String> {
        let ours = HWND(source as _);
        if unsafe { SetThreadDesktop(desk as _) } == 0 {
            return Err("cannot join the owned non-input desktop".into());
        }
        ready.send(()).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok() && gui.hwndMenuOwner == ours {
                let mut windows = Vec::<HWND>::new();
                let _ = unsafe {
                    EnumThreadWindows(
                        tid,
                        Some(collect_window),
                        LPARAM(&mut windows as *mut _ as isize),
                    )
                };
                if let Some(menu) = windows.into_iter().find(|&h| {
                    let mut pid = 0;
                    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                    pid == std::process::id()
                        && class(h) == "#32768"
                        && unsafe { IsWindowVisible(h) }.as_bool()
                }) {
                    let hmenu =
                        HMENU(unsafe { SendMessageW(menu, MN_GETHMENU, None, None) }.0 as _);
                    let mut label = [0; 128];
                    let len = unsafe { GetMenuStringW(hmenu, 0, Some(&mut label), MF_BYPOSITION) };
                    let name = String::from_utf16_lossy(&label[..len.max(0) as usize]);
                    let enabled = unsafe { GetMenuState(hmenu, 0, MF_BYPOSITION) } & 3 == 0;
                    if name != "移出盒子" || !enabled {
                        let _ = unsafe {
                            PostMessageW(Some(menu), WM_KEYDOWN, WPARAM(0x1b), LPARAM(0))
                        };
                        return Err(format!("no unique enabled move-out menu at row 0: {name}"));
                    }
                    for k in [0x28, 0x0d] {
                        unsafe { PostMessageW(Some(menu), WM_KEYDOWN, WPARAM(k), LPARAM(0)) }
                            .map_err(|e| e.to_string())?;
                    }
                    return Ok(name);
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        let _ = unsafe { PostMessageW(Some(ours), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
        Err("owned Ctrl+M popup did not open".into())
    });
    wait_for_menu.recv()?;
    control_chord(probe, 0x4d)?;
    driver
        .join()
        .map_err(|_| "menu driver panicked")?
        .map_err(std::io::Error::other)
        .map_err(Into::into)
}

fn check() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe {
        OleInitialize(None)?;
    }
    let _ole = Ole;
    let bug = std::env::var_os("DESKTOP_CP_EXPECT_BUG").is_some();
    let (cp, cp_display, attributes) = control_panel()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/control-panel-move-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let other = out.join("B-following.txt");
    let blocker = out.join("C-existing-desktop.txt");
    fs::write(&other, b"original next box member")?;
    fs::write(&blocker, b"real occupied cell")?;
    let paths = [cp.as_path(), other.as_path(), blocker.as_path()];
    let layout = out.join("layout.json");
    let probe = Probe::new_in(&paths, true, Some(layout.clone()))?;
    {
        let mut m = probe.state.model.borrow_mut();
        // Probe's test catalogue starts with the parsing name as its label.
        // Use the normal Windows display name, for a recognizable true object.
        m.entries
            .iter_mut()
            .find(|row| row.path == cp)
            .unwrap()
            .name = cp_display.clone();
        let cp_id = m
            .entries
            .iter()
            .find(|row| row.path == cp)
            .unwrap()
            .identity
            .clone();
        let b_id = m
            .entries
            .iter()
            .find(|row| row.path == other)
            .unwrap()
            .identity
            .clone();
        m.commit_organizer(Command::AddBox {
            title: "核对移动".into(),
            bounds: Bounds {
                x: 230,
                y: 73,
                width: 326,
                height: 268,
            },
        })?;
        for id in [cp_id, b_id] {
            m.commit_organizer(Command::Place {
                item: id,
                home: Home::Box(BoxId(1)),
            })?;
        }
    }
    let original = probe.state.model.borrow().inspect();
    assert_eq!(
        own_panel(&original)["members"][0],
        item(&original, &cp)["organizer_id"]
    );
    let start = point(&item(&original, &cp)["icon"]);
    let c = point(&item(&original, &blocker)["icon"]);
    let blocked = drag(
        &isolated,
        &probe,
        start,
        c,
        Some(&out.join("occupied-target-before-release.bmp")),
    )?;
    assert!(blocked["release"]["modal"].is_null());
    assert_eq!(blocked["after"]["organizer"], original["organizer"]);
    assert_eq!(
        blocked["hit_before_release"],
        item(&original, &blocker)["id"]
    );
    let blank = Point { x: 633, y: 429 };
    frame(&probe, &out.join("before.bmp"))?;
    let normal = drag(
        &isolated,
        &probe,
        start,
        blank,
        Some(&out.join("empty-target-before-release.bmp")),
    )?;
    frame(&probe, &out.join("after.bmp"))?;
    let after = &normal["after"];
    let marker = json!({
        "baseline_expected_conflict":bug,"native_control_panel":{"path":cp,"display":cp_display,"attributes":attributes,"known_folder_pidl_equal_to_source":true},
        "before":original,"real_occupied_control":blocked,"genuine_empty":normal,
        "private_desktop":true,"uses_device_input":false,
    });
    write_json(&out.join("result.json"), &marker)?;
    println!("Control Panel private Win32 evidence: {}", out.display());
    assert!(
        normal["hit_before_release"].is_null() && normal["box_at_release"].is_null(),
        "The target must actually be bare desktop."
    );
    assert_eq!(after["open_dispatches"], 0);
    if bug {
        assert_eq!(normal["release"]["modal"]["caption"], "收纳");
        assert!(
            normal["release"]["modal"]["body"]
                .as_array()
                .unwrap()
                .iter()
                .any(|x| x == CONFLICT)
        );
        assert_eq!(after["organizer"], original["organizer"]);
        assert_eq!(after["last_action"]["message"], CONFLICT);
        mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1);
        unsafe { SendMessageW(probe.hwnd, WM_CANCELMODE, None, None) };
        let label = old_move_out_menu(&isolated, &probe)?;
        let keyboard = probe.state.model.borrow().inspect();
        let id = &item(&original, &cp)["organizer_id"];
        let home = keyboard["organizer"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == *id)
            .unwrap()["home"]["kind"]
            .clone();
        write_json(
            &out.join("old-keyboard-move-out.json"),
            &json!({"menu":label,"same_pidl":cp,"home":home,"after":keyboard}),
        )?;
        assert_eq!(home, "desktop");
        assert_eq!(
            own_panel(&keyboard)["members"],
            json!([item(&original, &other)["organizer_id"]])
        );
        assert_eq!(
            item(&keyboard, &blocker)["cell"],
            item(&original, &blocker)["cell"]
        );
        assert_eq!(keyboard["open_dispatches"], 0);
        return Ok(());
    }
    assert!(normal["release"]["modal"].is_null());
    assert_eq!(normal["gesture"]["desktop_preview"]["state"], "available");
    assert_eq!(blocked["gesture"]["desktop_preview"]["state"], "blocked");
    assert_eq!(blocked["after"]["last_action"]["kind"], "drop-blocked");
    let item_id = &item(&original, &cp)["organizer_id"];
    let binding = after["organizer"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == *item_id)
        .unwrap();
    assert_eq!(binding["home"]["kind"], "desktop");
    assert_eq!(
        own_panel(after)["members"],
        json!([item(&original, &other)["organizer_id"]])
    );
    assert_eq!(item(after, &other)["cell"], item(&original, &cp)["cell"]);
    assert_eq!(
        item(after, &blocker)["cell"],
        item(&original, &blocker)["cell"]
    );
    let saved = out.join("accepted-layout.json");
    fs::copy(&layout, &saved)?;
    undo(&probe)?;
    let reverted = probe.state.model.borrow().inspect();
    assert_eq!(
        own_panel(&reverted)["members"],
        own_panel(&original)["members"]
    );
    assert_eq!(item(&reverted, &cp)["cell"], item(&original, &cp)["cell"]);
    assert_eq!(reverted["open_dispatches"], 0);
    drop(probe);
    let cold = Probe::new_in(&paths, true, Some(saved))?;
    let cold = cold.state.model.borrow().inspect();
    assert_eq!(cold["organizer"], after["organizer"]);
    for p in paths {
        assert_eq!(item(&cold, p)["cell"], item(after, p)["cell"]);
    }
    assert_eq!(fs::read(&other)?, b"original next box member");
    assert_eq!(fs::read(&blocker)?, b"real occupied cell");
    write_json(
        &out.join("undo-and-cold-window.json"),
        &json!({
            "private_window_rebuilt_from_saved_layout":true,"process_restarted":false,
            "reverted":reverted["organizer"],"cold":cold["organizer"],"open_dispatches":0,
        }),
    )?;
    Ok(())
}

#[test]
#[ignore = "checks a continuous mouse gesture in a non-input production window"]
fn organizer_box_insertion_mouse_workflow() {
    std::thread::spawn(|| box_workflow().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn box_workflow() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _ole = Ole;
    let baseline = std::env::var_os("DESKTOP_BOX_INSERTION_BASELINE").is_some();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/box-insertion-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let paths = [
        "A1.txt",
        "A2.txt",
        "A3.txt",
        "B1.txt",
        "B2.txt",
        "C-loose.txt",
    ]
    .map(|name| out.join(name));
    for p in &paths {
        fs::write(p, p.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    // Catalogue render IDs deliberately put A3 before A1. Source-box order after
    // the first reorder is A1,A3,A2; the outgoing group must follow that order.
    let refs = [2, 0, 1, 3, 4, 5].map(|i| paths[i].as_path());
    let native_positions = |index| {
        if index == 5 {
            Point { x: 25, y: 398 }
        } else {
            Point {
                x: 25 + (index as i32 / 4) * 106,
                y: 35 + (index as i32 % 4) * 98,
            }
        }
    };
    let file = out.join("layout.json");
    let probe = Probe::new_in_at(&refs, true, Some(file.clone()), native_positions)?;
    {
        let mut model = probe.state.model.borrow_mut();
        for (i, title, x) in [(0, "来源盒 A", 126), (1, "目标盒 B", 452)] {
            model.commit_organizer(Command::AddBox {
                title: title.into(),
                bounds: Bounds {
                    x,
                    y: 64,
                    width: 316,
                    // The separate legacy evidence already records a full-page
                    // rejection. Its roomy baseline isolates the wrong side.
                    height: if i == 0 || baseline { 276 } else { 156 },
                },
            })?;
            let members = if i == 0 { &paths[..3] } else { &paths[3..5] };
            for path in members {
                let item = model
                    .entries
                    .iter()
                    .find(|e| &e.path == path)
                    .unwrap()
                    .identity
                    .clone();
                model.commit_organizer(Command::Place {
                    item,
                    home: Home::Box(BoxId(i + 1)),
                })?;
            }
        }
    }
    let initial = probe.state.model.borrow().inspect();
    write_json(&out.join("fixture-before-asserts.json"), &initial)?;
    assert!(
        item(&initial, &paths[2])["id"].as_u64().unwrap()
            < item(&initial, &paths[0])["id"].as_u64().unwrap()
    );
    let ids = paths
        .each_ref()
        .map(|p| item(&initial, p)["organizer_id"].clone());
    let [a1, a2, a3, b1, b2, _] = &ids;
    let members = |snapshot: &Value, n: usize| snapshot["organizer"]["boxes"][n]["members"].clone();
    assert_eq!(members(&initial, 0), json!([a1, a2, a3]));
    assert_eq!(members(&initial, 1), json!([b1, b2]));
    frame(&probe, &out.join("01-original.bmp"))?;
    let icon = |snapshot: &Value, i: usize| point(&item(snapshot, &paths[i])["icon"]);
    let grab_a2 = icon(&initial, 1);
    let unchanged = drag(
        &isolated,
        &probe,
        grab_a2,
        Point {
            x: grab_a2.x + 12,
            y: grab_a2.y,
        },
        Some(&out.join("02-in-own-cell.bmp")),
    )?;
    let first = icon(&initial, 0);
    let third = icon(&initial, 2);
    let within = drag(
        &isolated,
        &probe,
        third,
        Point {
            x: first.x + 12,
            y: first.y,
        },
        Some(&out.join("03-trailing-half.bmp")),
    )?;
    let settled = &within["after"];
    frame(&probe, &out.join("04-in-box-order.bmp"))?;
    let click = |p: Point, modifiers: usize| {
        mouse(probe.hwnd, WM_LBUTTONDOWN, p, 1 | modifiers);
        mouse(probe.hwnd, WM_LBUTTONUP, p, modifiers);
    };
    // Select the same two identities irrespective of a preceding order failure.
    click(icon(settled, 2), 0);
    click(icon(settled, 0), 8);
    let chosen = probe.state.model.borrow().inspect();
    assert_eq!(
        chosen["selected"],
        json!([
            item(settled, &paths[2])["id"],
            item(settled, &paths[0])["id"]
        ])
    );
    let target = icon(settled, 4);
    let between = drag(
        &isolated,
        &probe,
        icon(settled, 0),
        Point {
            x: target.x - 12,
            y: target.y,
        },
        Some(&out.join("05-between-box-members.bmp")),
    )?;
    let joined = &between["after"];
    frame(&probe, &out.join("06-after-cross-box.bmp"))?;
    let page_tail = if baseline {
        None
    } else {
        let ui = &joined["organizer_ui"]["boxes"][1];
        assert_eq!(ui["page_capacity"], 3);
        assert_eq!(ui["page"], 0);
        assert_eq!(ui["last_page"], 1);
        assert!(maybe_item(joined, &paths[4]).is_none());
        // B2 is on the next page. Dropping on the final visible tile's right
        // half must still use B2 as the canonical (not visible) before anchor.
        let last = icon(joined, 2);
        Some(drag(
            &isolated,
            &probe,
            icon(joined, 1),
            Point {
                x: last.x + 12,
                y: last.y,
            },
            Some(&out.join("07-end-of-first-page.bmp")),
        )?)
    };
    let final_layout = page_tail
        .as_ref()
        .map_or(joined, |movement| &movement["after"]);
    let saved = out.join("accepted-layout.json");
    fs::copy(&file, &saved)?;
    undo(&probe)?;
    let reverted = probe.state.model.borrow().inspect();
    drop(probe);
    let cold = Probe::new_in_at(&refs, true, Some(saved), native_positions)?;
    let cold_initial = cold.state.model.borrow().inspect();
    let final_page = &final_layout["organizer_ui"]["boxes"][1]["page"];
    let cold_ui = &cold_initial["organizer_ui"]["boxes"][1];
    if &cold_ui["page"] != final_page {
        assert_eq!(cold_ui["page"], 0);
        assert_eq!(final_page, 1);
        let next = point(&cold_ui["pages"]["next"]);
        mouse(cold.hwnd, WM_LBUTTONDOWN, next, 1);
        mouse(cold.hwnd, WM_LBUTTONUP, next, 0);
    }
    let cold = cold.state.model.borrow().inspect();
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,"uses_device_input":false,"baseline":baseline,
            "original":initial,"same_cell":unchanged,"within_box":within,
            "two_selected":chosen["selected"],"cross_box":between,
            "full_first_page_tail":page_tail,
            "after_single_undo":reverted,"cold_initial":cold_initial,
            "cold_window_at_matching_page":cold}),
    )?;
    println!("Production box mouse insertion evidence: {}", out.display());
    assert_eq!(unchanged["after"]["organizer"], initial["organizer"]);
    for pass in [&unchanged, &within, &between] {
        assert!(pass["release"]["modal"].is_null());
        assert_eq!(pass["after"]["open_dispatches"], 0);
        assert_eq!(
            item(&pass["after"], &paths[5])["cell"],
            item(&initial, &paths[5])["cell"]
        );
    }
    assert_eq!(
        item(joined, &paths[3])["cell"],
        item(&initial, &paths[3])["cell"]
    );
    if baseline {
        assert_eq!(members(settled, 0), json!([a3, a1, a2]));
        assert_eq!(members(joined, 1), json!([b1, a3, a1, b2]));
        assert!(within["gesture"]["box_insertion"].is_null());
        assert!(between["gesture"]["box_insertion"].is_null());
    } else {
        assert_eq!(members(settled, 0), json!([a1, a3, a2]));
        assert_eq!(members(joined, 1), json!([b1, a1, a3, b2]));
        let insertion = |movement: &Value, id: u64, before: &Value| {
            let slot = &movement["gesture"]["box_insertion"];
            assert_eq!(slot["id"], id);
            assert_eq!(slot["state"], "available");
            assert_eq!(slot["before"], json!({"kind":"item","item":before}));
            let rect = slot["rect"].as_array().unwrap();
            assert!(rect[2].as_i64().unwrap() > rect[0].as_i64().unwrap());
            assert!(rect[3].as_i64().unwrap() > rect[1].as_i64().unwrap());
            assert!(movement["visible_blue_marker_pixels"].as_u64().unwrap() >= 20);
        };
        assert!(unchanged["gesture"]["box_insertion"].is_null());
        insertion(&within, 1, a2);
        insertion(&between, 2, b2);
        let page_tail = page_tail.as_ref().unwrap();
        insertion(page_tail, 2, b2);
        assert_eq!(members(final_layout, 0), json!([]));
        assert_eq!(members(final_layout, 1), json!([b1, a1, a3, a2, b2]));
        assert_eq!(final_page, 1);
        assert!(maybe_item(final_layout, &paths[1]).is_some());
    }
    assert_eq!(members(joined, 0), json!([a2]));
    let prior = if baseline { settled } else { joined };
    assert_eq!(members(&reverted, 0), members(prior, 0));
    assert_eq!(members(&reverted, 1), members(prior, 1));
    assert_eq!(cold["organizer"], final_layout["organizer"]);
    assert_eq!(&cold["organizer_ui"]["boxes"][1]["page"], final_page);
    for p in &paths {
        assert_eq!(
            fs::read(p)?,
            p.file_name().unwrap().to_string_lossy().as_bytes()
        );
        assert_eq!(
            maybe_item(&cold, p).map(|row| &row["cell"]),
            maybe_item(final_layout, p).map(|row| &row["cell"])
        );
    }
    Ok(())
}

#[test]
#[ignore = "tests the displaced loose anchor in an owned non-input production window"]
fn organizer_desktop_into_box_preserves_displaced_neighbor() {
    std::thread::spawn(|| desktop_into_box().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn desktop_into_box() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/box-inbound-displaced-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let [a, b, c] = ["A-desktop.txt", "B-displaced.txt", "C-untouched.txt"].map(|n| out.join(n));
    for p in [&a, &b, &c] {
        fs::write(p, p.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    // Measure the own private native B position, without a managed item over it.
    let native_b = Point { x: 129, y: 252 };
    let measure = Probe::new_in_at(&[&b], true, Some(out.join("native-baseline.json")), |_| {
        native_b
    })?;
    let p = item(&measure.state.model.borrow().inspect(), &b)["cell"].clone();
    drop(measure);
    let layout = out.join("layout.json");
    let a_native = Point { x: 62, y: 60 };
    let c_native = Point { x: 64, y: 415 };
    let initial = Probe::new_in_at(&[&a, &c], true, Some(layout.clone()), |n| {
        [a_native, c_native][n]
    })?;
    {
        let mut m = initial.state.model.borrow_mut();
        let owned = m
            .entries
            .iter()
            .find(|e| e.path == a)
            .unwrap()
            .identity
            .clone();
        m.commit_organizer(Command::PlaceItems {
            items: vec![ItemPlacement {
                item: owned,
                position: Some(Position {
                    x: p[0].as_i64().unwrap() as i32,
                    y: p[1].as_i64().unwrap() as i32,
                }),
            }],
            home: Home::Desktop,
            before: None,
        })?;
        m.commit_organizer(Command::AddBox {
            title: "目标盒".into(),
            bounds: Bounds {
                x: 357,
                y: 66,
                width: 290,
                height: 205,
            },
        })?;
    }
    drop(initial);
    let native = |n| [a_native, native_b, c_native][n];
    let probe = Probe::new_in_at(&[&a, &b, &c], true, Some(layout.clone()), native)?;
    let before = probe.state.model.borrow().inspect();
    assert_eq!(item(&before, &a)["cell"], p);
    let q = item(&before, &b)["cell"].clone();
    assert_ne!(p, q, "B is not actually displaced from its native anchor");
    let start = point(&item(&before, &a)["icon"]);
    let end = point(&before["organizer_ui"]["boxes"][0]["body"]);
    let inbound = drag(&isolated, &probe, start, end, Some(&out.join("held.bmp")))?;
    let after = &inbound["after"];
    frame(&probe, &out.join("after.bmp"))?;
    drop(probe);
    let cold = Probe::new_in_at(&[&a, &b, &c], true, Some(layout), native)?;
    let cold = cold.state.model.borrow().inspect();
    write_json(
        &out.join("result.json"),
        &json!({
            "private_desktop":true,"uses_device_input":false,
            "b_native":p,"b_displayed_before":q,"before":before,
            "inbound":inbound,"cold_window":cold,
        }),
    )?;
    println!(
        "Preserved displaced anchor private evidence: {}",
        out.display()
    );
    assert_eq!(inbound["gesture"]["box_insertion"]["state"], "available");
    assert!(inbound["release"]["modal"].is_null());
    assert_eq!(
        own_panel(after)["members"],
        json!([item(&before, &a)["organizer_id"]])
    );
    assert_eq!(after["open_dispatches"], 0);
    assert_eq!(
        item(after, &b)["cell"],
        q,
        "unselected B jumped back to its native anchor"
    );
    assert_eq!(item(after, &c)["cell"], item(&before, &c)["cell"]);
    assert_eq!(cold["organizer"], after["organizer"]);
    assert_eq!(item(&cold, &b)["cell"], q);
    for file in [&a, &b, &c] {
        assert_eq!(
            fs::read(file)?,
            file.file_name().unwrap().to_string_lossy().as_bytes()
        );
    }
    Ok(())
}

#[path = "OrganizerBoxGestureCheck.rs"]
mod box_gesture;
#[path = "OrganizerOriginReturnCheck.rs"]
mod origin_return;

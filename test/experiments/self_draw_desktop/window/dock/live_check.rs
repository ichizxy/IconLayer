use super::*;
use organizer::{Bounds, BoxId, Command, ContainerForm, DockEdge, DockSettings, TileKey};
use windows::Win32::{
    Foundation::POINTL,
    System::SystemServices::{MK_LBUTTON, MK_SHIFT},
};

#[path = "../../../self_draw_desktop_evidence/OrganizerNativeDeleteCheck.rs"]
mod daily_shell;

const FRAME: Rect = Rect {
    left: 0,
    top: 0,
    right: 800,
    bottom: 520,
};
const DOCK: BoxId = BoxId(2);

#[test]
#[ignore = "records the official painted frame of a converted 2×2 box on a private desktop"]
fn organizer_m4_box_separators_keep_four_tiles_on_one_page() {
    std::thread::spawn(|| check_box_separators().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_box_separators() -> Result<()> {
    let _desktop = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("box-separators-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&out)?;
    let paths = [
        "A notes.txt",
        "B plan.txt",
        "C draft.txt",
        "D reference.txt",
    ]
    .map(|name| out.join(name));
    for path in &paths {
        fs::write(path, "private divider fixture")?;
    }
    let probe = Probe::new_in(
        &paths.each_ref().map(PathBuf::as_path),
        true,
        Some(out.join("layout.json")),
    )?;
    let [a, b, c, d] = paths.each_ref().map(|path| id(&probe, path));
    let grid = probe.state.model.borrow().profile.grid;
    let container = BoxId(1);
    commit(
        &probe,
        Command::AddBox {
            title: "Project".into(),
            bounds: Bounds {
                x: 248,
                y: 80,
                width: 2 * grid.step.x + 16,
                height: 2 * grid.step.y + 52,
            },
        },
    )?;
    for item in [&a, &b, &c] {
        commit(
            &probe,
            Command::Place {
                item: item.clone(),
                home: Home::Box(container),
            },
        )?;
    }
    let form = |form| Command::SetContainerForm {
        id: container,
        form,
        first_box_bounds: None,
    };
    commit(&probe, form(ContainerForm::Dock))?;
    commit(
        &probe,
        Command::PinItems {
            id: container,
            items: vec![d.clone()],
            sources: Vec::new(),
            before: None,
        },
    )?;
    for item in [&b, &c] {
        commit(
            &probe,
            Command::AddSeparator {
                id: container,
                before: Some(TileKey::Item { item: item.clone() }),
            },
        )?;
    }
    commit(&probe, form(ContainerForm::Box))?;

    let (report, _) = record(&probe, &out, "converted-box", FRAME)?;
    let panel = &report["organizer_ui"]["boxes"][0];
    assert_eq!(panel["item_count"], 4);
    assert_eq!(panel["page_capacity"], 4);
    assert_eq!(panel["last_page"], 0);
    assert!(panel["pages"].is_null());
    let decorations = panel["decorations"].as_array().unwrap();
    assert_eq!(decorations.len(), 3);
    assert_eq!(decorations[0]["key"]["kind"], "separator");
    assert_eq!(decorations[1]["key"]["kind"], "separator");
    assert_eq!(decorations[2]["key"]["item"], d.as_str());
    let separators = decorations
        .iter()
        .filter(|tile| tile["key"]["kind"] == "separator")
        .map(|tile| rect_from(&tile["cell"]))
        .collect::<Vec<_>>();
    assert_eq!(separators.len(), 2);
    let [vertical, horizontal] = separators.as_slice() else {
        unreachable!()
    };
    assert!(vertical.right - vertical.left <= 6 && vertical.bottom - vertical.top > 10);
    assert!(horizontal.bottom - horizontal.top <= 6 && horizontal.right - horizontal.left > 100);
    let pin = decorations
        .iter()
        .find(|tile| tile["key"]["item"] == d.as_str())
        .unwrap();
    assert!(!pin["icon"].is_null());
    let model = probe.state.model.borrow();
    let projected = &model.geometry.panels[0];
    let pixel = |x, y| {
        model.render.presented_icon(Rect {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        })[0]
    };
    let cx = (vertical.left + vertical.right - 1) / 2;
    let cy = (horizontal.top + horizontal.bottom - 1) / 2;
    assert_ne!(
        pixel(cx, center(*vertical).y),
        pixel(cx + 2, center(*vertical).y)
    );
    assert_ne!(
        pixel(center(*horizontal).x, cy),
        pixel(center(*horizontal).x, cy + 2)
    );
    write_bitmap(
        &out.join("box.bmp"),
        projected.rect,
        &model.render.presented_icon(projected.rect),
    )?;
    drop(model);
    // At the last row boundary the divider's actual stroke intersects the
    // visible resize grip. The grip is painted last and must own both clicks.
    commit(
        &probe,
        Command::AddSeparator {
            id: container,
            before: None,
        },
    )?;
    let (grab, previous) = {
        let model = probe.state.model.borrow();
        let panel = &model.geometry.panels[0];
        let overlap = panel
            .decorations
            .iter()
            .filter(|tile| tile.visual.is_none())
            .find_map(|tile| {
                tile.separator_line(&model.profile)
                    .intersection(panel.resize)
            })
            .expect("trailing divider must overlap a painted grip area");
        (center(overlap), panel.rect)
    };
    mouse(&probe, WM_LBUTTONDOWN, grab, 1);
    assert!(matches!(probe.state.model.borrow().organizer_press,
        Some(crate::window::organization::Press::Shape { id, resize: true, .. }) if id == container));
    let released = Point {
        x: grab.x + 32,
        y: grab.y + 24,
    };
    mouse(&probe, WM_MOUSEMOVE, released, 1);
    mouse(&probe, WM_LBUTTONUP, released, 0);
    let (after, _) = record(&probe, &out, "resize-over-separator", FRAME)?;
    let new = rect_from(&after["organizer_ui"]["boxes"][0]["rect"]);
    assert_eq!((new.left, new.top), (previous.left, previous.top));
    assert!(new.right > previous.right && new.bottom > previous.bottom);
    assert_eq!(probe.host.open_calls.get(), 0);
    println!("{}", out.join("converted-box.json").display());
    Ok(())
}

#[test]
#[ignore = "observes the production layer, native Shell and private HWND without taking over the input desktop"]
fn organizer_m3_dock_presents_and_launches_on_private_desktop() {
    std::thread::spawn(|| check().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "exercises the real private HWND and WM_COPYDATA Agent response before the next paint"]
fn organizer_dock_agent_removal_invalidates_stationary_hover() {
    std::thread::spawn(|| check_agent_hover().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_agent_hover() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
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
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("dock-agent-hover-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&out)?;
    let (executable, marker, token) = canary(&out, stamp)?;
    let a = out.join("A.lnk");
    let b = out.join("B.lnk");
    for source in [&a, &b] {
        shortcut(source, &executable, Some(Path::new(&token)))?;
    }
    let state_path = out.join("layout.json");
    let probe = Probe::new_in(&[&a, &b], true, Some(state_path))?;
    let aid = id(&probe, &a);
    let bid = id(&probe, &b);
    let request = |body: Value| organizer_ipc::exchange_for_test(probe.hwnd, &body);
    let snapshot = || request(json!({"version":1,"op":"snapshot"}));
    let dock_ui = |value: &Value| -> Value { value["ui"]["docks"][0].clone() };
    let mut revision = 0;
    let mut agent = |command: Value| -> Result<Value> {
        let value =
            request(json!({"version":1,"op":"commit","if_revision":revision,"command":command}))?;
        assert_eq!(value["ok"], true, "{value}");
        revision += 1;
        assert_eq!(value["commit"]["revision"], revision);
        Ok(value)
    };
    let no_hover = |reply: &Value, count: usize| {
        let dock = dock_ui(reply);
        let tiles = dock["tiles"].as_array().unwrap();
        assert_eq!(tiles.len(), count);
        assert!(dock["hovered"].is_null());
        assert!(tiles.iter().all(|tile| tile["hot"] == false));
    };
    agent(json!({"kind":"add_dock","title":"专项验证","bounds":Bounds::default()}))?;
    let both = agent(json!({"kind":"pin_items","id":1,"items":[aid,bid]}))?;
    // In the old, wider Dock this is the last tile, B. After the Dock
    // shrinks the same physical point belongs to A, not merely blank space.
    let mut stale_b = center(rect_from(&tile(&dock_ui(&both), &bid)["hit"]));
    stale_b.x -= 10;
    let hover_b = || -> Result<()> {
        move_mouse(&probe, Point { x: 100, y: 210 });
        move_mouse(&probe, stale_b);
        assert_eq!(dock_ui(&snapshot()?)["hovered"]["item"], bid.as_str());
        Ok(())
    };
    hover_b()?;
    let removed = agent(json!({"kind":"unpin_item","id":1,"item":bid}))?;
    no_hover(&removed, 1);
    let a_now = rect_from(&tile(&dock_ui(&removed), &aid)["hit"]);
    assert!(a_now.contains(stale_b));
    click(&probe, stale_b);
    assert_eq!(probe.state.model.borrow().open_dispatches, 0);
    assert!(!marker.exists());

    // Undo of adding B also shortens the live projection. This time leave
    // the pointer stationary through the next timer and actual layered paint.
    let readded = agent(json!({"kind":"pin_items","id":1,"items":[bid]}))?;
    assert_eq!(dock_ui(&readded)["tiles"].as_array().unwrap().len(), 2);
    hover_b()?;
    let undone = agent(json!({"kind":"undo"}))?;
    no_hover(&undone, 1);
    pulse(&probe);
    probe
        .state
        .model
        .borrow_mut()
        .paint(probe.hwnd, &*probe.host)?;
    let later = snapshot()?;
    no_hover(&later, 1);

    let a_at = center(a_now);
    move_mouse(&probe, a_at);
    assert_eq!(dock_ui(&snapshot()?)["hovered"]["item"], aid.as_str());
    click(&probe, a_at);
    assert_eq!(probe.state.model.borrow().open_dispatches, 1);
    let chosen = probe.state.model.borrow().last["paths"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(Path::new(&chosen).canonicalize()?, a.canonicalize()?);
    let deadline = Instant::now() + Duration::from_secs(4);
    while !marker.exists() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read_to_string(&marker)?.lines().count(), 1);
    move_mouse(&probe, a_at);
    assert_eq!(dock_ui(&snapshot()?)["hovered"]["item"], aid.as_str());
    let empty = agent(json!({"kind":"unpin_item","id":1,"item":aid}))?;
    no_hover(&empty, 0);
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "private_hwnd_and_real_wm_copydata":true,
            "unpin_same_reply":removed,"undo_same_reply":undone,"after_paint":later,"last_item_same_reply":empty,
            "old_hit_would_cover_surviving_item":true,"stale_click_did_not_open":true,"fresh_click_opened_only":chosen,
        }))?,
    )?;
    println!("{}", result.display());
    Ok(())
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}
fn as_lparam(p: Point) -> LPARAM {
    LPARAM(((p.x as u16 as u32) | ((p.y as u16 as u32) << 16)) as isize)
}

fn mouse(probe: &Probe, message: u32, at: Point, flags: usize) {
    unsafe {
        SendMessageW(
            probe.hwnd,
            message,
            Some(WPARAM(flags)),
            Some(as_lparam(at)),
        );
    }
}

fn move_mouse(probe: &Probe, at: Point) {
    mouse(probe, WM_MOUSEMOVE, at, 0);
}
fn click(probe: &Probe, at: Point) {
    mouse(probe, WM_LBUTTONDOWN, at, 1);
    mouse(probe, WM_LBUTTONUP, at, 0);
}
fn id(probe: &Probe, path: &Path) -> organizer::ItemId {
    probe
        .state
        .model
        .borrow()
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .unwrap()
        .identity
        .clone()
}
fn commit(probe: &Probe, command: Command) -> Result<organizer::Commit> {
    probe.state.model.borrow_mut().commit_organizer(command)
}

fn pulse(probe: &Probe) {
    unsafe {
        SendMessageW(probe.hwnd, WM_TIMER, Some(WPARAM(dock::TIMER)), None);
    }
}

fn await_tick(probe: &Probe, mut condition: impl FnMut(&Model) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        pulse(probe);
        if condition(&probe.state.model.borrow()) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "Dock animation did not settle: {:?}",
            probe.state.model.borrow().inspect_docks()
        );
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn dock_ui(model: &Model) -> Value {
    model.inspect_docks()["docks"][0].clone()
}

fn record(probe: &Probe, out: &Path, name: &str, crop: Rect) -> Result<(Value, Vec<u32>)> {
    let mut model = probe.state.model.borrow_mut();
    model.paint(probe.hwnd, &*probe.host)?;
    let report = model.inspect();
    fs::write(
        out.join(format!("{name}.json")),
        serde_json::to_vec_pretty(&report)?,
    )?;
    let pixels = model.render.presented_icon(crop);
    write_bitmap(&out.join(format!("{name}.bmp")), crop, &pixels)?;
    Ok((report, pixels))
}

fn tile(ui: &Value, id: &organizer::ItemId) -> Value {
    ui["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tile| tile["key"]["item"] == id.as_str())
        .unwrap()
        .clone()
}

fn rect_from(value: &Value) -> Rect {
    let at = |i: usize| value[i].as_i64().unwrap() as i32;
    Rect {
        left: at(0),
        top: at(1),
        right: at(2),
        bottom: at(3),
    }
}

fn select_menu_rows(
    isolated: &IsolatedDesktop,
    hwnd: HWND,
    labels: Vec<Option<String>>,
) -> std::thread::JoinHandle<std::result::Result<(), String>> {
    // This driver only sees windows created by the production probe's one
    // thread on the inactive desktop. Never inject input into system queues.
    let private = isolated.owned as usize;
    let owner_thread = unsafe { GetCurrentThreadId() };
    let raw_hwnd = hwnd.0 as usize;
    std::thread::spawn(move || {
        let run = || -> Result<()> {
            unsafe extern "system" fn candidate(hwnd: HWND, state: LPARAM) -> windows::core::BOOL {
                let mut class = [0u16; 16];
                let length = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
                if class[..length].iter().copied().eq("#32768".encode_utf16())
                    && unsafe { IsWindowVisible(hwnd) }.as_bool()
                {
                    unsafe {
                        (*(state.0 as *mut Vec<HWND>)).push(hwnd);
                    }
                }
                true.into()
            }
            if unsafe { SetThreadDesktop(private as HDESK) } == 0 {
                return Err("cannot attach menu driver to the inactive desktop".into());
            }
            for label in labels {
                let deadline = Instant::now() + Duration::from_secs(3);
                let wait = |check: &mut dyn FnMut() -> bool| -> bool {
                    while Instant::now() < deadline {
                        if check() {
                            return true;
                        }
                        std::thread::sleep(Duration::from_millis(8));
                    }
                    false
                };
                let mut choice = None;
                let mut native_only = false;
                if !wait(&mut || {
                    let mut windows = Vec::new();
                    unsafe {
                        let _ = EnumThreadWindows(
                            owner_thread,
                            Some(candidate),
                            LPARAM((&mut windows as *mut Vec<HWND>) as isize),
                        );
                    }
                    for popup in windows {
                        let mut bar = MENUBARINFO {
                            cbSize: size_of::<MENUBARINFO>() as u32,
                            ..Default::default()
                        };
                        if unsafe { GetMenuBarInfo(popup, OBJID_CLIENT, 0, &mut bar) }.is_err() {
                            continue;
                        }
                        let count = unsafe { GetMenuItemCount(Some(bar.hMenu)) }.max(0) as u32;
                        let rows: Vec<_> = (0..count)
                            .map(|i| {
                                let mut text = [0u16; 260];
                                let n = unsafe {
                                    GetMenuStringW(bar.hMenu, i, Some(&mut text), MF_BYPOSITION)
                                }
                                .max(0) as usize;
                                String::from_utf16_lossy(&text[..n])
                            })
                            .collect();
                        if let Some(label) = &label {
                            let mut candidates =
                                rows.iter().enumerate().filter_map(|(i, value)| {
                                    if value != label {
                                        return None;
                                    }
                                    let position = i as u32;
                                    let flags =
                                        unsafe { GetMenuState(bar.hMenu, position, MF_BYPOSITION) };
                                    (flags != u32::MAX
                                        && flags & (MF_DISABLED | MF_GRAYED | MF_POPUP).0 == 0)
                                        .then_some(position)
                                });
                            if let Some(i) =
                                candidates.next().filter(|_| candidates.next().is_none())
                            {
                                choice = Some((popup, bar.hMenu, i, count));
                                return true;
                            }
                        } else if rows
                            .iter()
                            .any(|value| value.contains("属性") || value.contains("Properties"))
                        {
                            native_only = rows.iter().all(|row| {
                                ![
                                    "移出盒子",
                                    "移至盒子",
                                    "更换图标",
                                    "固定到 Dock",
                                    "取消引用",
                                ]
                                .iter()
                                .any(|action| row.contains(action))
                            });
                            choice = Some((popup, bar.hMenu, 0, count));
                            return true;
                        }
                    }
                    false
                }) {
                    return Err(format!("menu row was not found: {label:?}").into());
                }
                let (popup, menu, wanted, count) = choice.unwrap();
                if label.is_none() {
                    unsafe {
                        PostMessageW(
                            Some(popup),
                            WM_KEYDOWN,
                            WPARAM(keys::VK_ESCAPE as usize),
                            LPARAM(1),
                        )?;
                    }
                    if !native_only {
                        return Err("The pin's Windows menu contains organizer commands".into());
                    }
                    continue;
                }
                let focused = || {
                    (0..count).find(|pos| {
                        let flags = unsafe { GetMenuState(menu, *pos, MF_BYPOSITION) };
                        flags != u32::MAX && flags & MF_HILITE.0 != 0
                    })
                };
                for _ in 0..=count {
                    let old = focused();
                    if old == Some(wanted) {
                        break;
                    }
                    unsafe {
                        PostMessageW(
                            Some(popup),
                            WM_KEYDOWN,
                            WPARAM(keys::VK_DOWN as usize),
                            LPARAM(1),
                        )?;
                    }
                    if !wait(&mut || focused().is_some_and(|next| Some(next) != old)) {
                        return Err(format!("no verified menu highlight for {label:?}").into());
                    }
                }
                assert_eq!(focused(), Some(wanted));
                unsafe {
                    PostMessageW(
                        Some(popup),
                        WM_KEYDOWN,
                        WPARAM(keys::VK_RETURN as usize),
                        LPARAM(1),
                    )?;
                }
            }
            Ok(())
        };
        let result = run().map_err(|error| error.to_string());
        if result.is_err() {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw_hwnd as *mut _)),
                    WM_CANCELMODE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        result
    })
}

fn check() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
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
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("m3-dock-layer-{}-{stamp}", std::process::id()));
    let native = out.join("native-fixture");
    let incoming = out.join("incoming-fixture");
    let folder = incoming.join("Pinned folder");
    let sub = folder.join("Nested chosen folder");
    fs::create_dir_all(&native)?;
    fs::create_dir_all(&sub)?;
    let a = native.join("A-owned.txt");
    let b = native.join("B-owned.txt");
    let x = incoming.join("Transferred sample.txt");
    for f in [&a, &b, &x] {
        fs::write(f, format!("owned fixture {}", f.display()))?;
    }
    let (executable, marker, token) = canary(&out, stamp)?;
    let link = sub.join("M3 exact open witness.lnk");
    shortcut(&link, &executable, Some(Path::new(&token)))?;
    let direct_link = incoming.join("Direct launch.lnk");
    shortcut(&direct_link, &executable, Some(Path::new(&token)))?;
    let originals = [&a, &b, &x, &link, &direct_link]
        .map(fs::read)
        .into_iter()
        .collect::<std::io::Result<Vec<_>>>()?;
    let store = out.join("layout.json");
    let probe = Probe::new_in(&[&a, &b], true, Some(store.clone()))?;
    probe.state.bind_transfer(probe.hwnd)?;
    let aid = id(&probe, &a);
    let bid = id(&probe, &b);
    let box_bounds = Bounds {
        x: 326,
        y: 62,
        width: 300,
        height: 232,
    };
    commit(
        &probe,
        Command::AddBox {
            title: "来源".into(),
            bounds: Bounds {
                x: 52,
                y: 62,
                width: 250,
                height: 232,
            },
        },
    )?;
    commit(
        &probe,
        Command::AddBox {
            title: "工作区".into(),
            bounds: box_bounds,
        },
    )?;
    commit(
        &probe,
        Command::Place {
            item: aid.clone(),
            home: Home::Box(BoxId(1)),
        },
    )?;
    commit(
        &probe,
        Command::Place {
            item: bid.clone(),
            home: Home::Box(DOCK),
        },
    )?;
    let source_box = probe
        .state
        .model
        .borrow()
        .geometry
        .panels
        .iter()
        .find(|panel| panel.id == DOCK)
        .unwrap()
        .rect;
    let form = |form| Command::SetContainerForm {
        id: DOCK,
        form,
        first_box_bounds: None,
    };
    commit(&probe, form(ContainerForm::Dock))?;
    let settings = |edge, auto_hide| Command::SetDockSettings {
        id: DOCK,
        settings: DockSettings { edge, auto_hide },
    };
    commit(
        &probe,
        Command::PinItems {
            id: DOCK,
            items: vec![aid.clone()],
            sources: vec![],
            before: None,
        },
    )?;
    probe
        .state
        .pin_paths(probe.hwnd, vec![folder.clone()], DOCK, None, None)?;
    let fid = id(&probe, &folder);
    let art = Rect {
        left: 0,
        top: 0,
        right: 48,
        bottom: 48,
    };
    let colors = [0x00f63891, 0x002ad0f1];
    for (index, item) in [&aid, &bid].into_iter().enumerate() {
        let art_path = out.join(format!("custom-{index}.bmp"));
        write_bitmap(&art_path, art, &vec![colors[index]; 48 * 48])?;
        probe
            .state
            .model
            .borrow_mut()
            .set_art(&*probe.host, item.clone(), Some(art_path))?;
    }
    // Send a real Explorer-format IDataObject to the registered production
    // target on top of a Dock folder, with Shift requesting MOVE. A Dock is
    // a reference target even here; it cannot write to the displayed folder.
    let data = shell::drag_drop::explorer_file_data_for_test(probe.hwnd, &x)?;
    let target = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let (initial, _) = record(&probe, &out, "01-start", FRAME)?;
    let folder_at = center(rect_from(
        &tile(&initial["organizer_ui"]["docks"][0], &fid)["hit"],
    ));
    let point = screen(probe.hwnd, folder_at);
    let point = POINTL {
        x: point.x,
        y: point.y,
    };
    let offered = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    let mut effect = offered;
    unsafe {
        target.DragEnter(&data, MK_SHIFT | MK_LBUTTON, point, &mut effect)?;
    }
    assert_eq!(effect, DROPEFFECT_LINK);
    effect = offered;
    unsafe {
        target.Drop(&data, MK_SHIFT, point, &mut effect)?;
    }
    assert_eq!(effect, DROPEFFECT_LINK);
    assert!(!folder.join(x.file_name().unwrap()).exists());
    let xid = id(&probe, &x);
    assert!(
        !probe
            .state
            .model
            .borrow()
            .visuals
            .iter()
            .any(|v| id_to_entry(&probe, v.item.id) == xid)
    );
    commit(
        &probe,
        Command::AddSeparator {
            id: DOCK,
            before: Some(TileKey::Item { item: fid.clone() }),
        },
    )?;
    let initial_snapshot = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    let mut edges = Vec::new();
    for edge in [
        DockEdge::Left,
        DockEdge::Top,
        DockEdge::Right,
        DockEdge::Bottom,
    ] {
        commit(&probe, settings(edge, true))?;
        move_mouse(&probe, Point { x: 390, y: 365 });
        await_tick(&probe, |model| dock_ui(model)["reveal_progress"] == 0.0);
        let hidden = dock_ui(&probe.state.model.borrow());
        let trigger = rect_from(&hidden["trigger"]);
        let bounds = rect_from(&hidden["rest_rect"]);
        assert_eq!(bounds.intersection(FRAME), Some(bounds));
        assert!(match edge {
            DockEdge::Left => trigger.left == 0,
            DockEdge::Top => trigger.top == 0,
            DockEdge::Right => trigger.right == 800,
            DockEdge::Bottom => trigger.bottom == 520,
        });
        assert!(
            !probe.state.model.borrow().inspect_docks()["animation_timer_active"]
                .as_bool()
                .unwrap()
        );
        move_mouse(&probe, center(trigger));
        await_tick(&probe, |model| dock_ui(model)["reveal_progress"] == 1.0);
        let name = format!("02-edge-{edge:?}").to_lowercase();
        edges.push(record(&probe, &out, &name, FRAME)?.0["organizer_ui"]["docks"][0].clone());
    }
    let mut samples = Vec::new();
    let crop = rect_from(&dock_ui(&probe.state.model.borrow())["rest_rect"]);
    let (rest, p0) = record(&probe, &out, "03-hover-0", crop)?;
    let frame = &rest["organizer_ui"]["docks"][0];
    let a_at = center(rect_from(&tile(frame, &aid)["hit"]));
    move_mouse(&probe, a_at);
    std::thread::sleep(Duration::from_millis(42));
    pulse(&probe);
    let (r1, p1) = record(&probe, &out, "03-hover-1", crop)?;
    await_tick(&probe, |model| {
        !model.inspect_docks()["animation_timer_active"]
            .as_bool()
            .unwrap()
    });
    let (r2, p2) = record(&probe, &out, "03-hover-2", crop)?;
    for (report, pixels) in [(&rest, &p0), (&r1, &p1), (&r2, &p2)] {
        let frame = &report["organizer_ui"]["docks"][0];
        let size = |id| {
            let r = rect_from(&tile(frame, id)["icon"]);
            r.right - r.left
        };
        samples.push((
            size(&aid),
            size(&bid),
            colors.map(|color| pixels.iter().filter(|&&p| p == color).count()),
        ));
    }
    assert!(
        samples[0].0 < samples[1].0 && samples[1].0 < samples[2].0,
        "{samples:?}"
    );
    assert!(
        samples[0].1 < samples[1].1 && samples[1].1 < samples[2].1,
        "{samples:?}"
    );
    assert!(
        samples[0].2[0] < samples[1].2[0] && samples[1].2[0] < samples[2].2[0],
        "{samples:?}"
    );
    assert!(
        samples[0].2[1] < samples[1].2[1] && samples[1].2[1] < samples[2].2[1],
        "{samples:?}"
    );

    let menu = select_menu_rows(
        &isolated,
        probe.hwnd,
        vec![Some("Windows 菜单…".into()), None],
    );
    mouse(&probe, WM_RBUTTONDOWN, a_at, 2);
    mouse(&probe, WM_RBUTTONUP, a_at, 0);
    menu.join().unwrap()?;
    {
        let model = probe.state.model.borrow();
        let render_id = model
            .entries
            .iter()
            .find(|entry| entry.identity == aid && entry.path == a)
            .unwrap()
            .id;
        assert_eq!(model.last["kind"], "item-menu");
        assert_eq!(model.last["items"], json!([render_id]));
        assert_eq!(model.last["state"], "dismissed");
    }
    let after = dock_ui(&probe.state.model.borrow());
    let folder_at = center(rect_from(&tile(&after, &fid)["hit"]));
    let driver = select_menu_rows(
        &isolated,
        probe.hwnd,
        vec![
            Some("Nested chosen folder ›".into()),
            Some("M3 exact open witness".into()),
        ],
    );
    click(&probe, folder_at);
    driver.join().unwrap()?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while !marker.exists() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(probe.state.model.borrow().open_dispatches, 1);
    let marks = fs::read_to_string(&marker)?;
    let records = marks
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["token"], token);
    probe
        .state
        .pin_paths(probe.hwnd, vec![direct_link.clone()], DOCK, None, None)?;
    let direct_id = id(&probe, &direct_link);
    await_tick(&probe, |model| dock_ui(model)["reveal_progress"] == 1.0);
    let direct_at = center(rect_from(
        &tile(&dock_ui(&probe.state.model.borrow()), &direct_id)["hit"],
    ));
    click(&probe, direct_at);
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if fs::read_to_string(&marker)?.lines().count() == 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no isolated direct shortcut open"
        );
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(probe.state.model.borrow().open_dispatches, 2);
    let actual = probe.state.model.borrow().last["paths"][0]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        Path::new(&actual).canonicalize()?,
        direct_link.canonicalize()?
    );
    commit(
        &probe,
        Command::UnpinItem {
            id: DOCK,
            item: direct_id,
        },
    )?;
    commit(&probe, form(ContainerForm::Box))?;
    let (returned, _) = record(&probe, &out, "04-returned-box", FRAME)?;
    let bounds = returned["organizer_ui"]["boxes"][1]["rect"].clone();
    assert_eq!(rect_from(&bounds), source_box);
    let restored = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    assert_eq!(restored.boxes[0].members, vec![aid.clone()]);
    assert_eq!(restored.boxes[1].members, vec![bid]);
    assert_eq!(restored.boxes[1].tiles, initial_snapshot.boxes[1].tiles);
    assert_eq!(
        [&a, &b, &x, &link, &direct_link]
            .map(fs::read)
            .into_iter()
            .collect::<std::io::Result<Vec<_>>>()?,
        originals
    );
    commit(&probe, form(ContainerForm::Dock))?;
    let expected = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    drop(probe);
    let restarted = Probe::new_in(&[&a, &b], true, Some(store))?;
    assert_eq!(
        restarted
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot(),
        expected
    );
    assert_eq!(id(&restarted, &x), xid);
    assert!(restarted.host.transfer_item(&x).is_ok());
    assert_eq!(
        dock_ui(&restarted.state.model.borrow())["reveal_progress"],
        0.0
    );
    commit(
        &restarted,
        Command::AddDock {
            title: "并排 Dock".into(),
            bounds: Bounds::default(),
            settings: DockSettings::default(),
        },
    )?;
    let first = rect_from(&dock_ui(&restarted.state.model.borrow())["trigger"]);
    move_mouse(&restarted, center(first));
    await_tick(&restarted, |model| dock_ui(model)["reveal_progress"] == 1.0);
    let (coexistent, _) = record(&restarted, &out, "05-two-docks-and-box", FRAME)?;
    let docks = coexistent["organizer_ui"]["docks"].as_array().unwrap();
    assert_eq!(docks.len(), 2);
    assert!(
        rect_from(&docks[0]["rect"])
            .intersection(rect_from(&docks[1]["rect"]))
            .is_none()
    );
    assert_eq!(
        coexistent["organizer_ui"]["boxes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(
            &json!({"edges":edges,"hover_sizes_and_actual_colors":samples,"folder_open_witness":records,"direct_shortcut_open":direct_link,"original_box_rect":bounds,"two_docks_and_box":true,"windows_menu_native_only_and_exact_pin_source": true,
        "non_input_desktop":true,"drop_effect_over_dock_folder":"link","destination_did_not_copy":true,"sources_unchanged":true,"restart_preserved_bindings_and_tabs":true}),
        )?,
    )?;
    println!("{}", result.display());
    Ok(())
}

pub(super) fn canary(out: &Path, stamp: u128) -> Result<(PathBuf, PathBuf, String)> {
    let token = format!("{stamp:032x}");
    let dir = out.join(format!("m1-shell-canary-{token}"));
    fs::create_dir(&dir)?;
    let executable = dir.join("OpenProof.exe");
    let compile =
        std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .args(["--edition=2024", "--crate-name", "organizer_open_canary"])
            .arg(
                Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
                    .join("test/fixtures/self-draw-desktop/organizer-open-canary.rs"),
            )
            .arg("-o")
            .arg(&executable)
            .output()?;
    if !compile.status.success() {
        return Err(String::from_utf8_lossy(&compile.stderr).into_owned().into());
    }
    Ok((executable, dir.join("open.jsonl"), token))
}

fn id_to_entry(probe: &Probe, key: usize) -> organizer::ItemId {
    probe
        .state
        .model
        .borrow()
        .entries
        .iter()
        .find(|entry| entry.id == key)
        .unwrap()
        .identity
        .clone()
}

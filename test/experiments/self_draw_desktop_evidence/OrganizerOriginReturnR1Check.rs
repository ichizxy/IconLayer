//! Real private HWND witnesses for clipped groups, stable free stacks and hidden grid items.
use super::*;
use crate::window::organizer_ipc;

fn p(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn private_case(call: fn(&IsolatedDesktop) -> Result<()>) {
    std::thread::spawn(move || -> std::result::Result<(), String> {
        (|| -> Result<()> {
            let isolated = IsolatedDesktop::enter()?;
            assert_ne!(isolated.owned, isolated.input);
            unsafe { OleInitialize(None)? };
            let _ole = Ole;
            call(&isolated)
        })()
        .map_err(|error| error.to_string())
    })
    .join()
    .unwrap()
    .unwrap();
}

fn scoped_dir(case_name: &str) -> Result<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("{case_name}-{}-{stamp}", std::process::id()));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    Ok(out)
}

fn files(out: &Path, names: [&str; 2]) -> Result<[PathBuf; 2]> {
    let paths = names.map(|name| out.join(name));
    for path in &paths {
        fs::write(path, path.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    Ok(paths)
}

fn same_sources(paths: &[PathBuf]) -> Result<()> {
    for path in paths {
        assert_eq!(
            fs::read(path)?,
            path.file_name().unwrap().to_string_lossy().as_bytes()
        );
    }
    Ok(())
}

fn click(probe: &Probe, at: Point, modifiers: usize) {
    mouse(probe.hwnd, WM_LBUTTONDOWN, at, 1 | modifiers);
    mouse(probe.hwnd, WM_LBUTTONUP, at, modifiers);
}

fn snapshot(probe: &Probe) -> Value {
    probe.state.model.borrow().inspect()
}

fn revision(state: &Value) -> u64 {
    state["organizer"]["revision"].as_u64().unwrap()
}

fn drive(isolated: &IsolatedDesktop, probe: &Probe, from: Point, to: Point) -> Result<Value> {
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
    for step in 1..=4 {
        mouse(
            probe.hwnd,
            WM_MOUSEMOVE,
            p(
                from.x + (to.x - from.x) * step / 4,
                from.y + (to.y - from.y) * step / 4,
            ),
            1,
        );
    }
    let held = snapshot(probe);
    assert!(held["captured"].as_bool().unwrap());
    let release = release_on_private_desktop(isolated, probe, to)?;
    let after = snapshot(probe);
    Ok(json!({"from":[from.x,from.y],"to":[to.x,to.y],"held":held,"release":release,"after":after}))
}

fn predicted_cell(gesture: &Value, index: usize) -> Value {
    let marker = &gesture["held"]["drag"]["desktop_preview"]["rects"][index];
    json!([marker[0], marker[1]])
}

fn visible_hit(probe: &Probe, state: &Value, path: &Path, bounds: Rect) -> Result<Value> {
    let row = item(state, path);
    let raw = &row["icon"];
    let get = |i: usize| raw[i].as_i64().unwrap() as i32;
    let icon = Rect {
        left: get(0),
        top: get(1),
        right: get(2),
        bottom: get(3),
    }
    .intersection(bounds)
    .ok_or("group item no longer has a visible icon")?;
    let at = p((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
    let actual = hit(probe, at)?;
    assert_eq!(actual, row["id"]);
    Ok(
        json!({"visible_icon_rect":[icon.left,icon.top,icon.right,icon.bottom],"point":[at.x,at.y],"actual":actual}),
    )
}

#[test]
#[ignore = "private Win32 production WndProc, 2560 px calibrated work area"]
fn organizer_group_clips_common_translation_without_cropping_visible_item() {
    private_case(clipped_group);
}

fn clipped_group(isolated: &IsolatedDesktop) -> Result<()> {
    let out = scoped_dir("group-common-clamp")?;
    let paths = files(&out, ["A-left.txt", "B-right-clipped.txt"])?;
    let refs = paths.each_ref().map(PathBuf::as_path);
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 2560,
        bottom: 610,
    };
    let work = RECT {
        left: 0,
        top: 0,
        right: bounds.right,
        bottom: bounds.bottom,
    };
    let baseline = std::env::var_os("DESKTOP_PLACEMENT_R1_BASELINE").is_some();
    let mut receipts = Vec::new();
    for mode in ["grid", "free"] {
        let probe = Probe::new_in_area(
            &refs,
            true,
            Some(out.join(format!("{mode}.json"))),
            (work, 144),
            |i| p([21, 2521][i], 120),
        )?;
        calibrate(
            &probe,
            144,
            input::Grid {
                bounds,
                origin: p(0, 0),
                step: p(115, 150),
            },
        )?;
        let before = placement_mode(&probe, mode)?;
        assert_eq!(cell(&before, &paths[0]), p(0, 120));
        assert_eq!(cell(&before, &paths[1]), p(2500, 120));
        let visible_before = visible_hit(&probe, &before, &paths[1], bounds)?;
        let select = || {
            click(&probe, p(44, 156), 0);
            click(&probe, p(2544, 156), 8);
            assert_eq!(snapshot(&probe)["selected"].as_array().unwrap().len(), 2);
        };
        select();
        let horizontal = drive(isolated, &probe, p(44, 156), p(104, 156))?;
        if !baseline {
            assert!(horizontal["release"]["modal"].is_null());
            same_cells(&before, &horizontal["after"], &paths);
            assert_eq!(
                revision(&horizontal["after"]),
                revision(&before),
                "no feasible horizontal movement must not create an empty commit"
            );
        }
        select();
        let diagonal = drive(isolated, &probe, p(44, 156), p(104, 300))?;
        let after = &diagonal["after"];
        let rec = json!({"mode":mode,"baseline":baseline,"before":before,"near_right_before":visible_before,
            "right_only":horizontal,"right_and_down":diagonal});
        write_json(&out.join(format!("observed-{mode}.json")), &rec)?;
        if baseline {
            assert_eq!(
                diagonal["held"]["drag"]["desktop_preview"]["state"],
                "available"
            );
            assert_eq!(revision(after), revision(&before));
            assert_ne!(predicted_cell(&diagonal, 0), item(after, &paths[0])["cell"]);
        } else {
            assert!(diagonal["release"]["modal"].is_null());
            assert_eq!(revision(after), revision(&before) + 1);
            let [a, b] = paths.each_ref().map(|path| cell(after, path));
            assert_eq!((a.x, b.x), (0, 2500));
            assert_eq!(a.y, b.y);
            assert!(a.y > 120, "the vertical component is still feasible");
            for (i, path) in paths.iter().enumerate() {
                assert_eq!(predicted_cell(&diagonal, i), item(after, path)["cell"]);
                visible_hit(&probe, after, path, bounds)?;
            }
            let visible_after = visible_hit(&probe, after, &paths[1], bounds)?;
            let old_icon = &visible_before["visible_icon_rect"];
            let new_icon = &visible_after["visible_icon_rect"];
            assert_eq!(
                old_icon[2].as_i64().unwrap() - old_icon[0].as_i64().unwrap(),
                new_icon[2].as_i64().unwrap() - new_icon[0].as_i64().unwrap()
            );
            fixture_pixels(
                &probe,
                Rect {
                    left: 2440,
                    top: 100,
                    right: 2560,
                    bottom: 440,
                },
                &out.join(format!("{mode}-right-edge.bmp")),
            )?;
        }
        receipts.push(rec);
    }
    same_sources(&paths)?;
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,"width":2560,"dpi":144,"paths":receipts}),
    )?;
    println!("Private edge-clamped group evidence: {}", out.display());
    Ok(())
}

#[test]
#[ignore = "moves two partly overlapping private Win32 items through mouse and real organizer IPC"]
fn organizer_free_group_keeps_original_visual_layer_from_both_anchors_and_ipc() {
    private_case(free_group);
}

fn free_group(isolated: &IsolatedDesktop) -> Result<()> {
    let out = scoped_dir("free-group-z-order")?;
    let paths = files(&out, ["A-front.txt", "B-behind.txt"])?;
    let refs = paths.each_ref().map(PathBuf::as_path);
    let probe = Probe::new_in_at(&refs, true, Some(out.join("layout.json")), |i| {
        p([85, 157][i], 100)
    })?;
    let before = placement_mode(&probe, "free")?;
    assert_eq!(
        (cell(&before, &paths[0]), cell(&before, &paths[1])),
        (p(60, 100), p(132, 100))
    );
    let stacked = drive(isolated, &probe, p(103, 127), p(143, 127))?["after"].clone();
    assert_eq!(
        (cell(&stacked, &paths[0]), cell(&stacked, &paths[1])),
        (p(100, 100), p(132, 100))
    );
    let [a, b] = paths.each_ref().map(|f| item(&stacked, f)["id"].clone());
    let [key_a, key_b] = paths
        .each_ref()
        .map(|f| item(&stacked, f)["organizer_id"].clone());
    let overlap = p(164, 124);
    assert_eq!(hit(&probe, overlap)?, a);
    assert_eq!(hit(&probe, p(143, 124))?, a);
    assert_eq!(hit(&probe, p(192, 124))?, b);
    let select = || {
        click(&probe, p(143, 124), 0);
        click(&probe, p(192, 124), 8);
        assert_eq!(snapshot(&probe)["selected"].as_array().unwrap().len(), 2);
    };
    let baseline = std::env::var_os("DESKTOP_PLACEMENT_R1_BASELINE").is_some();
    let translate = |from: Point| p(from.x + 72, from.y + 37);
    let mut witnesses = Vec::new();
    for (label, from) in [
        ("mouse_from_left_a", p(143, 124)),
        ("mouse_from_right_b", p(192, 124)),
    ] {
        select();
        let gesture = drive(isolated, &probe, from, translate(from))?;
        let outcome = &gesture["after"];
        let top = hit(&probe, translate(overlap))?;
        assert_eq!(
            (cell(outcome, &paths[0]), cell(outcome, &paths[1])),
            (p(172, 137), p(204, 137))
        );
        if !baseline {
            assert_eq!(top, a);
        }
        witnesses.push(json!({"path":label,"at_overlap":top,"result":gesture}));
        undo(&probe)?;
        same_cells(&stacked, &snapshot(&probe), &paths);
        assert_eq!(hit(&probe, overlap)?, a);
    }
    let before_ipc = snapshot(&probe);
    let ipc = organizer_ipc::exchange_for_test(
        probe.hwnd,
        &json!({"version":1,"op":"commit",
        "if_revision":revision(&before_ipc),
        "command":{"kind":"move_desktop_items","items":[key_b,key_a],"position":{"x":204,"y":137}}}),
    )?;
    assert_eq!(ipc["ok"], true);
    let agent = snapshot(&probe);
    assert_eq!(
        (cell(&agent, &paths[0]), cell(&agent, &paths[1])),
        (p(172, 137), p(204, 137))
    );
    let top_after_ipc = hit(&probe, translate(overlap))?;
    if !baseline {
        assert_eq!(top_after_ipc, a);
    }
    undo(&probe)?;
    click(&probe, p(192, 124), 0);
    assert_eq!(snapshot(&probe)["selected"], json!([b]));
    let raised = drive(isolated, &probe, p(192, 124), p(180, 124))?["after"].clone();
    assert_eq!(
        (cell(&raised, &paths[0]), cell(&raised, &paths[1])),
        (p(100, 100), p(120, 100))
    );
    let single_top = hit(&probe, overlap)?;
    assert_eq!(single_top, b);
    assert_eq!(raised["open_dispatches"], 0);
    same_sources(&paths)?;
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,"baseline":baseline,"original_stack":stacked,
        "expected_group_top":a,"mouse":witnesses,"agent_response":ipc,"agent_after":agent,"top_after_reverse_agent":top_after_ipc,
        "single_lift_raises_item":single_top,"single_after":raised}),
    )?;
    println!(
        "Private free group & real IPC z-order evidence: {}",
        out.display()
    );
    if baseline {
        assert!(
            witnesses.iter().any(|probe| probe["at_overlap"] != a) || top_after_ipc != a,
            "baseline unexpectedly preserved both mouse and reversed Agent z-order"
        );
    }
    Ok(())
}

// Follow only two known rows in the real, source-owned Windows popup. The
// separate private queue can't enumerate or feed the input desktop's windows.
fn open_known_overflow_item(
    isolated: &IsolatedDesktop,
    probe: &Probe,
    at: Point,
    expected_name: &str,
) -> Result<Vec<Vec<String>>> {
    let owner = probe.hwnd.0 as usize;
    let desktop = isolated.owned as usize;
    let thread = unsafe { GetCurrentThreadId() };
    let expected = [expected_name.to_owned(), "打开".to_owned()];
    let complete = Arc::new(AtomicBool::new(false));
    let after = complete.clone();
    let driver = std::thread::spawn(move || -> std::result::Result<Vec<Vec<String>>, String> {
        let owned = HWND(owner as _);
        if unsafe { SetThreadDesktop(desktop as _) } == 0 {
            return Err("cannot join the private desktop".into());
        }
        let mut seen = Vec::new();
        let mut deadline = Instant::now() + Duration::from_secs(5);
        while !after.load(Ordering::Acquire) && Instant::now() < deadline {
            let mut windows = Vec::<HWND>::new();
            let _ = unsafe {
                EnumThreadWindows(
                    thread,
                    Some(collect_window),
                    LPARAM(&mut windows as *mut _ as isize),
                )
            };
            if let Some(dialog) = windows.iter().copied().find(|&hwnd| {
                class(hwnd) == "#32770"
                    && unsafe { GetWindow(hwnd, GW_OWNER) }.ok() == Some(owned)
                    && unsafe { IsWindowVisible(hwnd) }.as_bool()
            }) {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(dialog, Some(&mut pid)) };
                if pid == std::process::id() {
                    let _ = unsafe { PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0)) };
                    return Err(format!(
                        "owned overflow action showed a modal: {}",
                        title(dialog)
                    ));
                }
            }
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if seen.len() < 2
                && unsafe { GetGUIThreadInfo(thread, &mut gui) }.is_ok()
                && gui.hwndMenuOwner == owned
                && let Some(menu) = windows.into_iter().find(|&hwnd| {
                    let mut pid = 0;
                    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                    pid == std::process::id()
                        && class(hwnd) == "#32768"
                        && unsafe { IsWindowVisible(hwnd) }.as_bool()
                })
            {
                let handle = HMENU(unsafe { SendMessageW(menu, MN_GETHMENU, None, None) }.0 as _);
                let mut rows = Vec::new();
                let mut matching = None;
                for i in 0..unsafe { GetMenuItemCount(Some(handle)) }.max(0) as u32 {
                    let mut buf = [0; 160];
                    let len = unsafe { GetMenuStringW(handle, i, Some(&mut buf), MF_BYPOSITION) }
                        .max(0) as usize;
                    let label = String::from_utf16_lossy(&buf[..len]);
                    if label == expected[seen.len()]
                        && unsafe { GetMenuState(handle, i, MF_BYPOSITION) } & 3 == 0
                        && matching.replace(i).is_some()
                    {
                        return Err("duplicate expected row".into());
                    }
                    rows.push(label);
                }
                if let Some(index) = matching {
                    for key in (0..=index).map(|_| 0x28).chain([0x0d]) {
                        unsafe { PostMessageW(Some(menu), WM_KEYDOWN, WPARAM(key), LPARAM(0)) }
                            .map_err(|error| error.to_string())?;
                    }
                    seen.push(rows);
                    deadline = Instant::now() + Duration::from_secs(5);
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        if seen.len() != 2 {
            let _ = unsafe { PostMessageW(Some(owned), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
            return Err(format!(
                "did not see both exact owned popup rows; observed {seen:?}"
            ));
        }
        Ok(seen)
    });
    click(probe, at, 0);
    complete.store(true, Ordering::Release);
    driver
        .join()
        .map_err(|_| "private menu driver panicked")?
        .map_err(std::io::Error::other)
        .map_err(Into::into)
}

#[test]
#[ignore = "opens only a generated no-window canary through a private real overflow menu"]
fn organizer_full_grid_hidden_item_is_accessible_without_moving_layout() {
    private_case(hidden_grid_item);
}

fn hidden_grid_item(isolated: &IsolatedDesktop) -> Result<()> {
    let out = scoped_dir("full-grid-hidden-menu")?;
    let baseline = std::env::var_os("DESKTOP_PLACEMENT_R1_BASELINE").is_some();
    let source = out.join("A-box-source.txt");
    fs::write(&source, b"Extra box member")?;
    let start_stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let targets = [0, 1, 2, 3].map(|i| {
        let token = format!("{:032x}", start_stamp + i as u128);
        let owned = out.join(format!("m1-shell-canary-{token}"));
        (
            out.join(format!("B-resident-{i}.lnk")),
            owned.join("OpenProof.exe"),
            owned.join("open.jsonl"),
            token,
        )
    });
    if baseline {
        // The old test stops before any open, so don't compile an executable
        // in the (longer) archived checkout paths just to occupy grid cells.
        for (link, _, _, _) in &targets {
            shortcut(link, &source, None)?;
        }
    } else {
        for (_, exe, _, _) in &targets {
            fs::create_dir(exe.parent().unwrap())?;
        }
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let canary = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
            .join("test/fixtures/self-draw-desktop/organizer-open-canary.rs");
        let built_canary = out.join("canary-base.exe");
        let c = std::process::Command::new(rustc)
            .args(["--edition=2024", "--crate-name", "organizer_open_canary"])
            .arg(canary)
            .arg("-o")
            .arg(&built_canary)
            .output()?;
        if !c.status.success() {
            return Err(String::from_utf8_lossy(&c.stderr).into_owned().into());
        }
        for (link, exe, _, token) in &targets {
            fs::copy(&built_canary, exe)?;
            shortcut(link, exe, Some(Path::new(token)))?;
        }
    }
    let source_bytes = targets.each_ref().map(|t| fs::read(&t.0).unwrap());
    let refs: Vec<_> = std::iter::once(source.as_path())
        .chain(targets.iter().map(|t| t.0.as_path()))
        .collect();
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 460,
        bottom: 245,
    };
    let work = RECT {
        left: 0,
        top: 0,
        right: 460,
        bottom: 245,
    };
    let layout = out.join("layout.json");
    let probe = Probe::new_in_area(&refs, true, Some(layout.clone()), (work, 96), |i| {
        if i == 0 {
            p(70, 175)
        } else {
            p(33 + (i as i32 - 1) * 115, 0)
        }
    })?;
    calibrate(
        &probe,
        96,
        input::Grid {
            bounds,
            origin: p(0, 0),
            step: p(115, 150),
        },
    )?;
    {
        let mut m = probe.state.model.borrow_mut();
        let id = m
            .entries
            .iter()
            .find(|e| e.path == source)
            .unwrap()
            .identity
            .clone();
        m.commit_organizer(Command::AddBox {
            title: "来源盒".into(),
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 218,
                height: 220,
            },
        })?;
        m.commit_organizer(serde_json::from_value(
            json!({"kind":"set_box_background","id":1,"background":"transparent"}),
        )?)?;
        m.commit_organizer(Command::Place {
            item: id,
            home: Home::Box(BoxId(1)),
        })?;
    }
    let before = snapshot(&probe);
    for (i, t) in targets.iter().enumerate() {
        assert_eq!(cell(&before, &t.0), p(i as i32 * 115, 0));
    }
    let from = point(&item(&before, &source)["icon"]);
    let to = point(&item(&before, &targets[2].0)["icon"]);
    assert_eq!(hit(&probe, to)?, item(&before, &targets[2].0)["id"]);
    let dropped = drive(isolated, &probe, from, to)?;
    let after = &dropped["after"];
    write_json(&out.join("01-after-stacked-drop.json"), &dropped)?;
    assert!(dropped["release"]["modal"].is_null());
    assert_eq!(
        dropped["held"]["drag"]["desktop_preview"]["state"],
        "stacked"
    );
    assert_eq!(revision(after), revision(&before) + 1);
    let actual_hidden = &after["organizer_ui"]["grid_stack_hidden"];
    if baseline {
        assert!(actual_hidden.is_null());
        assert!(after["organizer_ui"]["overflow_control"].is_null());
        println!(
            "Old full grid cannot expose the buried item: {}",
            out.display()
        );
        return Ok(());
    }
    let hidden = actual_hidden.as_array().ok_or("No buried grid readback")?;
    assert_eq!(hidden.len(), 1);
    let access = point(&after["organizer_ui"]["overflow_control"]);
    let pos = targets
        .iter()
        .position(|t| item(&before, &t.0)["organizer_id"] == hidden[0])
        .ok_or("Hidden object is not a self-owned resident")?;
    let (link, _, marker, token) = &targets[pos];
    let bytes_before = fs::read(&layout)?;
    fixture_pixels(&probe, bounds, &out.join("02-grid-stack-with-access.bmp"))?;
    let visible_name = link.file_name().unwrap().to_string_lossy();
    let menu = open_known_overflow_item(isolated, &probe, access, &visible_name)?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let receipt = loop {
        if let Ok(body) = fs::read_to_string(marker)
            && !body.trim().is_empty()
        {
            break body;
        }
        if Instant::now() >= deadline {
            return Err("No hidden resident canary opened".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let received = receipt
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(received.len(), 1);
    assert_eq!(received[0]["token"], *token);
    assert!(
        targets
            .iter()
            .enumerate()
            .all(|(i, t)| i == pos || !t.2.exists())
    );
    let after_access = snapshot(&probe);
    assert_eq!(after_access["organizer"], after["organizer"]);
    assert_eq!(after_access["open_dispatches"], 1);
    assert_eq!(fs::read(&layout)?, bytes_before);
    assert_eq!(fs::read(&source)?, b"Extra box member");
    for (t, bytes) in targets.iter().zip(&source_bytes) {
        assert_eq!(fs::read(&t.0)?, *bytes);
    }
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,
        "full_desktop":before,"dropped":dropped,"actual_hidden_id":hidden[0],"menu_rows":menu,
        "menu_opened_canary":received,"layout_bytes_unchanged_by_access":true,"source_paths_unchanged":true,
        "layout_after_access":after_access}),
    )?;
    println!(
        "Buried grid resident accessed from its real private popup: {}",
        out.display()
    );
    Ok(())
}

#[test]
#[ignore = "verifies the grabbed group anchor in a real private WndProc and exact organizer IPC"]
fn organizer_grid_group_uses_grabbed_not_first_layer_as_anchor() {
    private_case(grid_group_anchor);
}

fn grid_group_anchor(isolated: &IsolatedDesktop) -> Result<()> {
    let out = scoped_dir("grid-group-grabbed-anchor")?;
    let paths = [
        "A-first.txt",
        "B-anchor.txt",
        "C-target.txt",
        "D-untouched.txt",
    ]
    .map(|name| out.join(name));
    for file in &paths {
        fs::write(file, file.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    let old = std::env::var_os("DESKTOP_GRID_ANCHOR_R2_BASELINE").is_some();
    let refs = paths.each_ref().map(PathBuf::as_path);
    let work = RECT {
        left: 0,
        top: 0,
        right: 960,
        bottom: 640,
    };
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 960,
        bottom: 640,
    };
    let slots = [p(100, 120), p(305, 300), p(597, 300), p(277, 120)];
    let layout = out.join("layout.json");
    let probe = Probe::new_in_area(&refs, true, Some(layout.clone()), (work, 144), |i| {
        p(slots[i].x + 21, slots[i].y)
    })?;
    // C's actual native start is also a grid anchor. D touches the correct
    // destination of A at 392 exactly; a four-pixel error pushes D needlessly.
    calibrate(
        &probe,
        144,
        input::Grid {
            bounds,
            origin: p(22, 0),
            step: p(115, 150),
        },
    )?;
    let before = snapshot(&probe);
    assert_eq!(before["organizer"]["desktop_placement_mode"], "grid");
    for (path, position) in paths.iter().zip(slots) {
        assert_eq!(cell(&before, path), position);
    }
    let ids = paths
        .each_ref()
        .map(|file| item(&before, file)["organizer_id"].clone());
    let render = paths
        .each_ref()
        .map(|file| item(&before, file)["id"].clone());
    let original_a = p(145, 160);
    let original_b = p(370, 342);
    let target = p(662, 342);
    assert_eq!(hit(&probe, original_a)?, render[0]);
    assert_eq!(hit(&probe, original_b)?, render[1]);
    assert_eq!(hit(&probe, target)?, render[2]);
    click(&probe, original_a, 0);
    click(&probe, original_b, 8);
    assert_eq!(snapshot(&probe)["selected"], json!([render[0], render[1]]));
    let mouse_result = drive(isolated, &probe, original_b, target)?;
    let held = &mouse_result["held"]["drag"]["desktop_preview"];
    let mouse_after = &mouse_result["after"];
    assert_eq!(mouse_result["release"]["modal"], Value::Null);
    assert_eq!(revision(mouse_after), revision(&before) + 1);
    let mouse_hits = paths
        .iter()
        .map(|file| visible_hit(&probe, mouse_after, file, bounds))
        .collect::<Result<Vec<_>>>()?;
    undo(&probe)?;
    let restored = snapshot(&probe);
    same_cells(&restored, &before, &paths);
    assert_eq!(revision(&restored), revision(mouse_after) + 1);
    let agent = organizer_ipc::exchange_for_test(
        probe.hwnd,
        &json!({
            "version":1,"op":"commit","if_revision":revision(&restored),
            "command":{"kind":"move_desktop_items","items":[ids[1],ids[0]],"position":{"x":398,"y":200}}
        }),
    )?;
    assert_eq!(agent["ok"], true);
    let agent_after = snapshot(&probe);
    let agent_hits = paths
        .iter()
        .map(|file| visible_hit(&probe, &agent_after, file, bounds))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(revision(&agent_after), revision(&restored) + 1);
    let placed = fs::read(&layout)?;
    assert!(!placed.is_empty());
    undo(&probe)?;
    let agent_undo = snapshot(&probe);
    same_cells(&agent_undo, &before, &paths);
    assert_eq!(revision(&agent_undo), revision(&agent_after) + 1);
    same_sources(&paths)?;
    write_json(
        &out.join("result.json"),
        &json!({
            "private_desktop":true,"physical_device_input":false,"baseline":old,"scale_dpi":144,
            "native_footprint":[115,150],"before":before,"mouse":mouse_result,"mouse_real_hits":mouse_hits,
            "mouse_undo":restored,"real_ipc_request_first_b":[ids[1],ids[0]],"agent":agent,
            "agent_after":agent_after,"agent_real_hits":agent_hits,"agent_undo":agent_undo,
        }),
    )?;
    println!(
        "Private actual grabbed group anchor evidence: {}",
        out.display()
    );
    assert_eq!(held["state"], "available");
    assert_eq!(mouse_after["open_dispatches"], 0);
    assert_eq!(agent_after["open_dispatches"], 0);
    same_cells(mouse_after, &agent_after, &paths);
    if old {
        assert_eq!(cell(mouse_after, &paths[0]), p(388, 120));
        assert_eq!(cell(mouse_after, &paths[1]), p(593, 300));
        assert_ne!(cell(mouse_after, &paths[3]), slots[3]);
        assert_eq!(held["displaced"].as_array().unwrap().len(), 2);
    } else {
        assert_eq!(cell(mouse_after, &paths[0]), p(392, 120));
        assert_eq!(cell(mouse_after, &paths[1]), slots[2]);
        assert_ne!(cell(mouse_after, &paths[2]), slots[2]);
        assert_eq!(cell(mouse_after, &paths[3]), slots[3]);
        assert_eq!(
            held["rects"],
            json!([[392, 120, 507, 270], [597, 300, 712, 450]])
        );
        assert_eq!(held["displaced"].as_array().unwrap().len(), 1);
        assert_eq!(held["displaced"][0]["item"], ids[2]);
    }
    Ok(())
}

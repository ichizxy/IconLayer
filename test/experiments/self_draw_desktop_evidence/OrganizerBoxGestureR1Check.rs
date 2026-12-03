//! Targeted private Win32 cursor ownership and keyboard Shell context checks.
use super::*;

fn baseline() -> bool {
    std::env::var_os("DESKTOP_BOX_GESTURE_R1_BASELINE").is_some()
}

struct CursorOwner(HWND, HINSTANCE);
const CURSOR_CLASS: PCWSTR = w!("DesktopDrawing.Tests.OwnedIBeam");
unsafe extern "system" fn ibeamed(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if message == WM_SETCURSOR
            && let Ok(cursor) = LoadCursorW(None, IDC_IBEAM)
        {
            SetCursor(Some(cursor));
            return LRESULT(1);
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

impl CursorOwner {
    fn new() -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(ibeamed),
                lpszClassName: CURSOR_CLASS,
                hCursor: LoadCursorW(None, IDC_IBEAM)?,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                CURSOR_CLASS,
                w!("Owned overlapping I-beam fixture"),
                WS_POPUP | WS_VISIBLE,
                580,
                205,
                180,
                200,
                None,
                None,
                Some(instance),
                None,
            )
            .inspect_err(|_| {
                let _ = UnregisterClassW(CURSOR_CLASS, Some(instance));
            })?;
            Ok(Self(hwnd, instance))
        }
    }
    fn confirm_cursor(&self) -> Result<()> {
        unsafe {
            SendMessageW(
                self.0,
                WM_SETCURSOR,
                Some(WPARAM(self.0.0 as usize)),
                Some(LPARAM((WM_MOUSEMOVE as isize) << 16 | HTCLIENT as isize)),
            );
        }
        assert_eq!(held_cursor()?, "ibeam");
        Ok(())
    }
}
impl Drop for CursorOwner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
            let _ = UnregisterClassW(CURSOR_CLASS, Some(self.1));
        }
    }
}

fn window_at(probe: &Probe, p: Point) -> Result<HWND> {
    Ok(unsafe { WindowFromPoint(screen_point(probe, p)?) })
}

fn screen_point(probe: &Probe, p: Point) -> Result<POINT> {
    let mut pt = POINT { x: p.x, y: p.y };
    if !unsafe { ClientToScreen(probe.hwnd, &mut pt) }.as_bool() {
        return Err("Private point cannot be translated to Win32 screen space".into());
    }
    Ok(pt)
}

#[test]
#[ignore = "exercises a real overlapping cursor owner on a private non-input Win32 desktop"]
fn organizer_box_release_does_not_steal_another_window_cursor() {
    private(foreign_cursor);
}

fn foreign_cursor(desk: &IsolatedDesktop) -> Result<()> {
    let out = evidence("foreign-cursor")?;
    let a = out.join("A-owned.txt");
    fs::write(&a, b"own immutable input")?;
    let probe = Probe::new_in(&[&a], true, Some(out.join("layout.json")))?;
    seed_box(
        &probe,
        "盒",
        Bounds {
            x: 210,
            y: 83,
            width: 308,
            height: 249,
        },
        &[&a],
        1,
    )?;
    let foreign = CursorOwner::new()?;
    let overlap = at(642, 260);
    assert!(CANVAS.contains(overlap));
    let hit_probe = window_at(&probe, overlap)?;
    assert!(hit_probe == foreign.0 || hit_probe.0.is_null());
    let mut foreign_bounds = RECT::default();
    unsafe {
        GetWindowRect(foreign.0, &mut foreign_bounds)?;
    }
    assert!(
        overlap.x >= foreign_bounds.left
            && overlap.x < foreign_bounds.right
            && overlap.y >= foreign_bounds.top
            && overlap.y < foreign_bounds.bottom
    );
    let mut reports = Vec::new();
    for (label, msg, resize) in [
        ("received-up", WM_LBUTTONUP, false),
        ("zero-button-tail", WM_MOUSEMOVE, true),
    ] {
        let initial = state(&probe);
        let quick = bounds(&ui_box(&initial, 0)[if resize { "resize" } else { "header" }]);
        let grab = at(quick.left + 7, quick.top + 8);
        assert_ne!(window_at(&probe, grab)?, foreign.0);
        mouse(probe.hwnd, WM_MOUSEMOVE, grab, 0);
        mouse(probe.hwnd, WM_LBUTTONDOWN, grab, 1);
        move_path(&probe, grab, overlap, 1);
        assert_eq!(state(&probe)["captured"], true);
        assert!(!aim(&probe).is_null());
        assert_eq!(window_at(&probe, overlap)?, hit_probe);
        // Controlled ordering substitute for the OS cursor update of the
        // window under the pointer. The release/zero-button message is sent
        // to the actual capture HWND at the actual overlapping client point.
        // No pointer movement or later foreign message can repair the result.
        foreign.confirm_cursor()?;
        let receipt = if msg == WM_LBUTTONUP {
            release_on_private_desktop(desk, &probe, overlap)?
        } else {
            mouse(probe.hwnd, msg, overlap, 0);
            Value::Null
        };
        let finishing_cursor = held_cursor()?;
        let released = state(&probe);
        assert_eq!(released["captured"], false);
        assert!(aim(&probe).is_null());
        if msg == WM_LBUTTONUP {
            assert_eq!(rev(&released), rev(&initial) + 1);
            assert!(receipt["modal"].is_null());
        } else {
            assert_eq!(released["organizer"], initial["organizer"]);
        }
        // Private non-input desktops cannot establish the real screen
        // pointer owner. Capture is a real independent authority for this
        // positive control, not a claim that we drove a physical hover.
        unsafe {
            keys::SetCapture(probe.hwnd.0);
        }
        assert_eq!(unsafe { keys::GetCapture() }, probe.hwnd.0);
        mouse(probe.hwnd, WM_MOUSEMOVE, at(739, 457), 0);
        let local_arrow = held_cursor()?;
        unsafe {
            keys::ReleaseCapture();
        }
        assert_eq!(local_arrow, "arrow");
        reports.push(json!({"case":label,"grab":[grab.x,grab.y],"overlapping_real_client":[overlap.x,overlap.y],
            "window_from_point_verified_foreign":hit_probe==foreign.0,
            "foreign_rect_verified":[foreign_bounds.left,foreign_bounds.top,foreign_bounds.right,foreign_bounds.bottom],
            "foreign_cursor_before":"ibeam","cursor_directly_after_canvas_tail":finishing_cursor,
            "cursor_on_capture_authorized_canvas_motion":local_arrow,"before":initial,"released":released}));
        if msg == WM_LBUTTONUP {
            undo(&probe)?;
            assert_eq!(
                ui_box(&state(&probe), 0)["rect"],
                ui_box(&initial, 0)["rect"]
            );
        }
    }
    let site_check = if baseline() {
        Value::Null
    } else {
        let before = state(&probe);
        let header = bounds(&ui_box(&before, 0)["header"]);
        let grab = at(header.left + 8, header.top + 8);
        mouse(probe.hwnd, WM_LBUTTONDOWN, grab, 1);
        move_path(&probe, grab, overlap, 1);
        assert_eq!(state(&probe)["captured"], true);
        assert_eq!(window_at(&probe, overlap)?, foreign.0);
        foreign.confirm_cursor()?;
        let released =
            with_cursor_site_for_test(screen_point(&probe, overlap)?, foreign.0, || {
                release_on_private_desktop(desk, &probe, overlap)
            })?;
        assert!(released["modal"].is_null());
        let remaining = held_cursor()?;
        assert_eq!(remaining, "ibeam");
        let local = at(735, 457);
        assert!(CANVAS.contains(local) && local.y > foreign_bounds.bottom);
        let own =
            with_cursor_site_for_test(screen_point(&probe, local)?, probe.hwnd, || cursor(&probe))?;
        assert_eq!(own["cursor"], "arrow");
        let on_return = state(&probe);
        assert_eq!(rev(&on_return), rev(&before) + 1);
        json!({"actual_hwnds":true,"substitutes_only_private_coordinate_owner_query":true,
            "foreign_cursor_after_release":remaining,"own_htclient_setcursor":own})
    };
    write_json(
        &out.join("result.json"),
        &json!({"baseline":baseline(),"private_desktop":true,
        "cursor_device_input":false,"event_order_controlled_in_owned_hwnds":true,"unsubstituted_cases":reports,
        "narrow_pointer_owner_test_seam":site_check}),
    )?;
    println!(
        "Real private Win32 overlapping cursor test: {}",
        out.display()
    );
    for record in reports {
        if baseline() {
            assert_ne!(record["cursor_directly_after_canvas_tail"], "ibeam");
        } else {
            assert_eq!(record["cursor_directly_after_canvas_tail"], "ibeam");
        }
    }
    assert_eq!(fs::read(a)?, b"own immutable input");
    Ok(())
}

#[test]
#[ignore = "reads real HCURSOR during an ordinary private title/resize cycle"]
fn organizer_normal_box_cycle_restores_and_reenters_the_correct_cursor() {
    private(normal_box_cursor);
}

fn normal_box_cursor(desk: &IsolatedDesktop) -> Result<()> {
    let out = evidence("normal-ownership-cursor")?;
    let file = out.join("A-owned.txt");
    fs::write(&file, b"only my cursor fixture")?;
    let probe = Probe::new_in(&[&file], true, Some(out.join("layout.json")))?;
    seed_box(
        &probe,
        "正常松手",
        Bounds {
            x: 222,
            y: 81,
            width: 307,
            height: 247,
        },
        &[&file],
        1,
    )?;
    unsafe {
        let _ = InvalidateRect(Some(probe.hwnd), None, false);
    }
    frame_pixels(&probe, &out.join("00-initial.bmp"))?;
    let observe_motion = |point: Point| -> Result<Value> {
        let actual_owner = window_at(&probe, point)?;
        let used_site = actual_owner != probe.hwnd;
        if used_site {
            assert!(actual_owner.0.is_null());
            assert!(CANVAS.contains(point));
            with_cursor_site_for_test(screen_point(&probe, point)?, probe.hwnd, || {
                mouse(probe.hwnd, WM_MOUSEMOVE, point, 0)
            });
        } else {
            mouse(probe.hwnd, WM_MOUSEMOVE, point, 0);
        }
        Ok(
            json!({"cursor":held_cursor()?,"point":[point.x,point.y],"site_query_substituted":used_site}),
        )
    };
    let mut cases = Vec::new();
    for (key, expected) in [("header", "sizeall"), ("resize", "sizenwse")] {
        let before = state(&probe);
        let grip = bounds(&ui_box(&before, 0)[key]);
        let handle = at(grip.left + 6, grip.top + 7);
        let entering = observe_motion(handle)?;
        assert_eq!(entering["cursor"], expected);
        let depart = at(handle.x + 36, handle.y + 23);
        mouse(probe.hwnd, WM_LBUTTONDOWN, handle, 1);
        move_path(&probe, handle, depart, 1);
        assert_eq!(state(&probe)["captured"], true);
        let predicted = aim(&probe);
        assert!(!predicted.is_null());
        let held = held_cursor()?;
        assert_eq!(held, expected);
        let release = release_on_private_desktop(desk, &probe, depart)?;
        let dropped = state(&probe);
        assert!(release["modal"].is_null());
        assert_eq!(dropped["captured"], false);
        assert_eq!(ui_box(&dropped, 0)["rect"], predicted);
        assert_eq!(rev(&dropped), rev(&before) + 1);
        let body = bounds(&ui_box(&dropped, 0)["body"]);
        let empty = at(body.left + 34, body.bottom - 56);
        assert!(hit_at(&probe, empty).is_null());
        let body_cursor = observe_motion(empty)?;
        let wallpaper = observe_motion(at(748, 460))?;
        assert_eq!(body_cursor["cursor"], "arrow");
        assert_eq!(wallpaper["cursor"], "arrow");
        let now = bounds(&ui_box(&dropped, 0)[key]);
        let returned = observe_motion(at(now.left + 6, now.top + 7))?;
        assert_eq!(returned["cursor"], expected);
        let idle = state(&probe);
        assert_eq!(idle["organizer"], dropped["organizer"]);
        let visual = frame_pixels(&probe, &out.join(format!("{key}-normal-idle.bmp")))?;
        assert_eq!(visual["shape_blue_pixels"], 0);
        cases.push(json!({"kind":key,"before":entering,"during_capture":held,"released_position":predicted,"body":body_cursor,
            "wallpaper":wallpaper,"returned_to_grip":returned,"actual_idle_frame":visual}));
    }
    assert_eq!(state(&probe)["open_dispatches"], 0);
    assert_eq!(fs::read(file)?, b"only my cursor fixture");
    write_json(
        &out.join("result.json"),
        &json!({"private_desktop":true,"physical_input_used":false,"cases":cases}),
    )?;
    println!(
        "Normal private box cursor cycle evidence: {}",
        out.display()
    );
    Ok(())
}

fn dismiss_key_popup(
    desk: &IsolatedDesktop,
    probe: &Probe,
    key: u16,
    shifted: bool,
) -> Result<Option<Vec<String>>> {
    let owner = probe.hwnd.0 as usize;
    let desktop = desk.owned as usize;
    let thread = unsafe { GetCurrentThreadId() };
    let complete = Arc::new(AtomicBool::new(false));
    let ready = complete.clone();
    let watcher = std::thread::spawn(
        move || -> std::result::Result<Option<Vec<String>>, String> {
            let owned = HWND(owner as _);
            if unsafe { SetThreadDesktop(desktop as _) } == 0 {
                return Err("Could not join private menu desktop".into());
            }
            let deadline = Instant::now() + Duration::from_secs(6);
            while !ready.load(Ordering::Acquire) && Instant::now() < deadline {
                let mut gui = GUITHREADINFO {
                    cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                if unsafe { GetGUIThreadInfo(thread, &mut gui) }.is_ok()
                    && gui.hwndMenuOwner == owned
                {
                    let mut windows = Vec::<HWND>::new();
                    let _ = unsafe {
                        EnumThreadWindows(
                            thread,
                            Some(collect_window),
                            LPARAM(&mut windows as *mut _ as isize),
                        )
                    };
                    if let Some(h) = windows.into_iter().find(|&h| {
                        let mut pid = 0;
                        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                        pid == std::process::id()
                            && class(h) == "#32768"
                            && unsafe { IsWindowVisible(h) }.as_bool()
                    }) {
                        let menu =
                            HMENU(unsafe { SendMessageW(h, MN_GETHMENU, None, None) }.0 as _);
                        let count = unsafe { GetMenuItemCount(Some(menu)) };
                        let rows = (0..count.max(0) as u32)
                            .map(|i| {
                                let mut buf = [0; 256];
                                let len = unsafe {
                                    GetMenuStringW(menu, i, Some(&mut buf), MF_BYPOSITION)
                                }
                                .max(0) as usize;
                                String::from_utf16_lossy(&buf[..len])
                            })
                            .collect::<Vec<_>>();
                        unsafe { PostMessageW(Some(h), WM_KEYDOWN, WPARAM(0x1b), LPARAM(0)) }
                            .map_err(|e| e.to_string())?;
                        return Ok(Some(rows));
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if !ready.load(Ordering::Acquire) {
                let _ = unsafe { PostMessageW(Some(owned), WM_CANCELMODE, WPARAM(0), LPARAM(0)) };
                return Err("Owned private menu did not become observable".into());
            }
            Ok(None)
        },
    );
    let mut keys_before = [0; 256];
    if unsafe { keys::GetKeyboardState(keys_before.as_mut_ptr()) } == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    let mut pressed = keys_before;
    if shifted {
        pressed[keys::VK_SHIFT as usize] |= 128;
    }
    if unsafe { keys::SetKeyboardState(pressed.as_ptr()) } == 0 {
        return Err(windows::core::Error::from_thread().into());
    }
    unsafe {
        SendMessageW(
            probe.hwnd,
            WM_KEYDOWN,
            Some(WPARAM(key as usize)),
            Some(LPARAM(1)),
        );
        keys::SetKeyboardState(keys_before.as_ptr());
    }
    complete.store(true, Ordering::Release);
    watcher
        .join()
        .map_err(|_| "private popup watcher panicked")?
        .map_err(std::io::Error::other)
        .map_err(Into::into)
}

fn native_path(probe: &Probe, file: &Path) -> Result<PathBuf> {
    let item = probe.host.transfer_item(file)?;
    let pidl = Pidl(unsafe { SHGetIDListFromObject(&item)? });
    let raw = unsafe { SHGetNameFromIDList(pidl.0, SIGDN_FILESYSPATH)? };
    let path = unsafe { std::ffi::OsString::from_wide(raw.as_wide()) };
    unsafe {
        windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
    }
    Ok(path.into())
}

#[test]
#[ignore = "opens and dismisses the owned native context menu without executing a Shell verb"]
fn organizer_box_marquee_keyboard_menu_ignores_independent_loose_focus() {
    private(box_keyboard_menu);
}

fn box_keyboard_menu(desk: &IsolatedDesktop) -> Result<()> {
    let out = evidence("scoped-key-menu")?;
    let files = ["A-first.txt", "B-second.txt", "C-loose-focus.txt"]
        .map(|name| out.join(&name[..1]).join(name));
    for f in &files {
        fs::create_dir(f.parent().unwrap())?;
        fs::write(f, b"only my fixture")?;
    }
    let refs = files.each_ref().map(PathBuf::as_path);
    let layout = out.join("layout.json");
    let probe = Probe::new_in_at(&refs, true, Some(layout.clone()), |i| {
        [at(50, 35), at(50, 130), at(66, 385)][i]
    })?;
    seed_box(
        &probe,
        "取景测试",
        Bounds {
            x: 170,
            y: 60,
            width: 340,
            height: 265,
        },
        &refs[..2],
        1,
    )?;
    let s = state(&probe);
    let ids = refs.map(|f| item(&s, f)["id"].clone());
    let pts = refs.map(|f| point(&item(&s, f)["icon"]));
    let typed_shell = refs
        .map(|f| native_path(&probe, f))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(typed_shell, files);
    let body = bounds(&ui_box(&s, 0)["body"]);
    let from = at(body.left + 5, body.bottom - 46);
    let around_b = at(pts[1].x + 29, body.top + 2);
    let empty = at(from.x + 31, from.y + 9);
    assert!(hit_at(&probe, from).is_null() && hit_at(&probe, empty).is_null());
    let mut notes = Vec::new();
    let bytes = fs::read(&layout)?;
    assert_eq!(
        hit_at(&probe, pts[2]),
        ids[2],
        "the expected loose item is not the actual hit"
    );
    let focus_loose = |label: &str| -> Result<Value> {
        if state(&probe)["active"] == false {
            // A non-input WS_EX_NOACTIVATE fixture does not obtain the
            // input desktop's focus. Deliver its normal private notification.
            unsafe {
                SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
            }
        }
        let now = state(&probe);
        if now["focus"] != ids[2] || now["selected"] != json!([ids[2]]) {
            click(&probe, pts[2], 0);
        }
        let focusing = state(&probe);
        write_json(&out.join(format!("focus-{label}.json")), &focusing)?;
        Ok(focusing)
    };
    for (label, key, shift) in [
        ("apps", keys::VK_APPS, false),
        ("shift-f10", keys::VK_F10, true),
    ] {
        let c_before = focus_loose(label)?;
        assert_eq!(c_before["focus"], ids[2]);
        mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
        move_path(&probe, from, around_b, 1);
        assert_eq!(state(&probe)["selected"], json!([ids[0], ids[1]]));
        unsafe {
            SendMessageW(
                probe.hwnd,
                WM_KEYDOWN,
                Some(WPARAM(keys::VK_ESCAPE as usize)),
                Some(LPARAM(1)),
            );
        }
        let esc = state(&probe);
        assert_eq!(esc["selected"], json!([ids[2]]));
        assert_eq!(esc["focus"], ids[2]);
        mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
        move_path(&probe, from, around_b, 1);
        mouse(probe.hwnd, WM_LBUTTONUP, around_b, 0);
        let selected = state(&probe);
        assert_eq!(selected["selected"], json!([ids[0], ids[1]]));
        let rows =
            dismiss_key_popup(desk, &probe, key, shift)?.ok_or("No actual owned context menu")?;
        let after = state(&probe);
        assert!(!rows.is_empty());
        assert_eq!(after["last_action"]["kind"], "item-menu");
        assert_eq!(after["last_action"]["state"], "dismissed");
        let bound = after["last_action"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| &typed_shell[ids.iter().position(|candidate| candidate == id).unwrap()])
            .collect::<Vec<_>>();
        notes.push(
            json!({"key":label,"before_drag":c_before,"cancel_restores":esc,"before_key":selected,
            "native_popup_rows":rows,"actual_operands":bound,"after_dismiss":after}),
        );
    }
    let _ = focus_loose("empty")?;
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
    move_path(&probe, from, empty, 1);
    mouse(probe.hwnd, WM_LBUTTONUP, empty, 0);
    let no_selection = state(&probe);
    assert_eq!(no_selection["selected"], json!([]));
    let empty_popup = dismiss_key_popup(desk, &probe, keys::VK_APPS, false)?;
    let empty_after = state(&probe);
    assert_eq!(fs::read(&layout)?, bytes);
    for f in &files {
        assert_eq!(fs::read(f)?, b"only my fixture");
    }
    assert_eq!(empty_after["open_dispatches"], 0);
    let mut result = json!({"private_desktop":true,"baseline":baseline(),
        "native_item_menu":notes,"empty_selection_before_key":no_selection,"empty_popup_rows":empty_popup,
        "after_empty_key":empty_after,"layout_and_sources_unchanged":true,"native_shell_paths":typed_shell});
    write_json(&out.join("result.json"), &result)?;
    println!(
        "Actual private Win32 keyboard Shell targets: {}",
        out.display()
    );
    for row in notes {
        assert_eq!(
            row["actual_operands"],
            if baseline() {
                json!([typed_shell[2]])
            } else {
                json!([typed_shell[0], typed_shell[1]])
            },
        );
        if !baseline() {
            assert_eq!(row["after_dismiss"]["selected"], json!([ids[0], ids[1]]));
        }
    }
    if !baseline() {
        assert_ne!(empty_after["last_action"]["items"], json!([ids[2]]));
        assert_eq!(empty_after["selected"], json!([]));
        result["reference_box"] = reference_box(desk, &probe, refs, &out)?;
        write_json(&out.join("result.json"), &result)?;
    }
    Ok(())
}

fn reference_box(
    desk: &IsolatedDesktop,
    probe: &Probe,
    files: [&Path; 3],
    out: &Path,
) -> Result<Value> {
    let before = state(probe);
    let keys = files.map(|file| item(&before, file)["organizer_id"].clone());
    {
        let mut m = probe.state.model.borrow_mut();
        for cmd in [
            json!({"kind":"place_items","items":[{"item":keys[1]}],"home":{"kind":"desktop"}}),
            json!({"kind":"add_dock","title":"暂作 Dock",
                "bounds":{"x":540,"y":57,"width":241,"height":229},"settings":{"edge":"bottom","auto_hide":false}}),
            json!({"kind":"pin_items","id":2,"items":[keys[0],keys[1]]}),
            json!({"kind":"set_container_form","id":2,"form":"box"}),
            json!({"kind":"set_box_background","id":2,"background":"transparent"}),
            json!({"kind":"add_box","title":"引用目标","bounds":{"x":540,"y":326,"width":241,"height":182}}),
        ] {
            m.commit_organizer(serde_json::from_value::<Command>(cmd)?)?;
        }
    }
    unsafe {
        let _ = InvalidateRect(Some(probe.hwnd), None, false);
    }
    let original = state(probe);
    let source = &original["organizer"]["boxes"][1];
    assert_eq!(source["form"], "box");
    assert_eq!(source["members"], json!([]));
    assert_eq!(
        source["tiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tile| tile["item"].clone())
            .collect::<Vec<_>>(),
        keys[..2]
    );
    let decor = ui_box(&original, 1)["decorations"].as_array().unwrap();
    assert_eq!(decor.len(), 2);
    let instance_ids = [decor[0]["render_id"].clone(), decor[1]["render_id"].clone()];
    let real_entry_ids = files.map(|file| item(&original, file)["id"].clone());
    assert!(
        instance_ids
            .iter()
            .all(|id| id.is_u64() && !real_entry_ids.contains(id))
    );
    let home = |index: usize| {
        original["organizer"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == keys[index])
            .unwrap()["home"]
            .clone()
    };
    assert_eq!(home(0), json!({"kind":"box","box_id":1}));
    assert_eq!(home(1), json!({"kind":"desktop"}));
    let refs = [point(&decor[0]["icon"]), point(&decor[1]["icon"])];
    let own_icons = files.map(|f| point(&item(&original, f)["icon"]));
    assert_eq!(hit_at(probe, own_icons[0]), real_entry_ids[0]);
    assert_eq!(hit_at(probe, own_icons[1]), real_entry_ids[1]);
    let body = bounds(&ui_box(&original, 1)["body"]);
    let from = at(body.left + 6, body.bottom - 48);
    let to = at(refs[1].x + 29, body.top + 3);
    assert!(hit_at(probe, from).is_null());
    unsafe {
        SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
    }
    click(probe, own_icons[2], 0);
    assert_eq!(state(probe)["focus"], real_entry_ids[2]);
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
    move_path(probe, from, to, 1);
    let boxed_held = state(probe);
    write_json(&out.join("reference-held.json"), &boxed_held)?;
    assert_eq!(boxed_held["selected"], json!(instance_ids));
    assert!(!boxed_held["marquee"].is_null());
    let painted = frame_pixels(probe, &out.join("reference-box-marquee.bmp"))?;
    assert!(painted["marquee_blue_pixels"].as_u64().unwrap() > 50);
    mouse(probe.hwnd, WM_LBUTTONUP, to, 0);
    let rows = dismiss_key_popup(desk, probe, keys::VK_APPS, false)?
        .ok_or("References did not reach the actual private Shell menu")?;
    let menu = state(probe);
    assert_eq!(menu["selected"], json!(instance_ids));
    assert_eq!(menu["last_action"]["kind"], "item-menu");
    assert_eq!(menu["last_action"]["state"], "dismissed");
    let menu_ids = menu["last_action"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as usize)
        .collect::<Vec<_>>();
    let menu_paths = probe.state.model.borrow().paths(&menu_ids)?;
    assert_eq!(menu_paths, files[..2]);
    let shell_sources = menu_paths
        .iter()
        .map(|p| native_path(probe, p))
        .collect::<Result<Vec<_>>>()?;
    assert_eq!(shell_sources, files[..2]);
    let destination = bounds(&ui_box(&menu, 2)["body"]);
    let goal = at(destination.right - 36, destination.bottom - 57);
    mouse(probe.hwnd, WM_LBUTTONDOWN, refs[0], 1);
    move_path(probe, refs[0], goal, 1);
    let drop_held = state(probe);
    let receipt = release_on_private_desktop(desk, probe, goal)?;
    assert!(receipt["modal"].is_null());
    let after = state(probe);
    assert_eq!(rev(&after), rev(&original) + 1);
    assert_eq!(after["organizer"]["boxes"][1]["tiles"], json!([]));
    assert_eq!(after["organizer"]["boxes"][2]["members"], json!([]));
    assert_eq!(
        after["organizer"]["boxes"][2]["tiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["item"].clone())
            .collect::<Vec<_>>(),
        keys[..2]
    );
    assert_eq!(
        after["organizer"]["boxes"][0]["members"],
        original["organizer"]["boxes"][0]["members"]
    );
    for file in files {
        let prev = original["organizer"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == item(&original, file)["organizer_id"])
            .unwrap();
        let next = after["organizer"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == item(&after, file)["organizer_id"])
            .unwrap();
        assert_eq!(prev["home"], next["home"]);
        assert_eq!(item(&after, file)["cell"], item(&original, file)["cell"]);
        assert_eq!(fs::read(file)?, b"only my fixture");
    }
    assert_eq!(after["open_dispatches"], 0);
    frame_pixels(probe, &out.join("reference-box-after-move.bmp"))?;
    Ok(
        json!({"before":original,"held":boxed_held,"sel_instances":instance_ids,"main_item_ids":real_entry_ids,"native_shell_paths":shell_sources,
        "menu_dismissed":menu["last_action"],"popup_rows":rows,"drop_held":drop_held,"after":after,"main_owners_and_positions_unchanged":true}),
    )
}

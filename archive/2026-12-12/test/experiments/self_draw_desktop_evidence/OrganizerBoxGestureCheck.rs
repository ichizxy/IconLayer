//! Cursor and rubber-band behavior through the actual owned Win32 window.
use super::*;

#[path = "OrganizerBoxGestureR1Check.rs"]
mod r1;

fn at(x: i32, y: i32) -> Point {
    Point { x, y }
}

fn private(call: fn(&IsolatedDesktop) -> Result<()>) {
    std::thread::spawn(move || -> std::result::Result<(), String> {
        (|| -> Result<()> {
            let desk = IsolatedDesktop::enter()?;
            assert_ne!(desk.owned, desk.input);
            unsafe { OleInitialize(None)? };
            let _ole = Ole;
            call(&desk)
        })()
        .map_err(|error| error.to_string())
    })
    .join()
    .unwrap()
    .unwrap();
}

fn evidence(name: &str) -> Result<PathBuf> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("box-gesture-{name}-{}-{time}", std::process::id()));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    Ok(out)
}

fn state(probe: &Probe) -> Value {
    probe.state.model.borrow().inspect()
}

fn rev(s: &Value) -> u64 {
    s["organizer"]["revision"].as_u64().unwrap()
}

fn ui_box(s: &Value, i: usize) -> &Value {
    &s["organizer_ui"]["boxes"][i]
}

fn bounds(r: &Value) -> Rect {
    let c = |i: usize| r[i].as_i64().unwrap() as i32;
    Rect {
        left: c(0),
        top: c(1),
        right: c(2),
        bottom: c(3),
    }
}

fn rect_json(r: Rect) -> Value {
    json!([r.left, r.top, r.right, r.bottom])
}

fn aim(probe: &Probe) -> Value {
    probe
        .state
        .model
        .borrow()
        .organizer_aim
        .map_or(Value::Null, rect_json)
}

fn hit_at(probe: &Probe, at: Point) -> Value {
    let model = probe.state.model.borrow();
    json!(model.input.hit(&model.hit_layout(), at))
}

fn click(probe: &Probe, p: Point, mods: usize) {
    mouse(probe.hwnd, WM_LBUTTONDOWN, p, 1 | mods);
    mouse(probe.hwnd, WM_LBUTTONUP, p, mods);
}

fn move_path(probe: &Probe, from: Point, to: Point, buttons: usize) {
    for part in 1..=4 {
        mouse(
            probe.hwnd,
            WM_MOUSEMOVE,
            at(
                from.x + (to.x - from.x) * part / 4,
                from.y + (to.y - from.y) * part / 4,
            ),
            buttons,
        );
    }
}

fn held_cursor() -> Result<&'static str> {
    // Observe the cursor of this owned private thread, not GetCursorInfo on
    // the input desktop. No global cursor movement or button injection.
    let installed = unsafe { GetCursor() };
    let cursor_name = if installed == unsafe { LoadCursorW(None, IDC_ARROW)? } {
        "arrow"
    } else if installed == unsafe { LoadCursorW(None, IDC_SIZEALL)? } {
        "sizeall"
    } else if installed == unsafe { LoadCursorW(None, IDC_SIZENWSE)? } {
        "sizenwse"
    } else if installed == unsafe { LoadCursorW(None, IDC_IBEAM)? } {
        "ibeam"
    } else if installed.0.is_null() {
        "unobserved"
    } else {
        "other"
    };
    Ok(cursor_name)
}

fn cursor(probe: &Probe) -> Result<Value> {
    let res = unsafe {
        SendMessageW(
            probe.hwnd,
            WM_SETCURSOR,
            Some(WPARAM(probe.hwnd.0 as usize)),
            Some(LPARAM(((WM_MOUSEMOVE as isize) << 16) | HTCLIENT as isize)),
        )
    };
    Ok(json!({"cursor":held_cursor()?,"wm_setcursor_consumed":res.0!=0}))
}

fn hit_test_message(probe: &Probe, p: Point) -> Result<isize> {
    let mut screen = POINT { x: p.x, y: p.y };
    if !unsafe { ClientToScreen(probe.hwnd, &mut screen) }.as_bool() {
        return Err("cannot map owned fixture point".into());
    }
    let packed = (screen.x as u16 as u32 | ((screen.y as u16 as u32) << 16)) as isize;
    Ok(unsafe { SendMessageW(probe.hwnd, WM_NCHITTEST, None, Some(LPARAM(packed))) }.0)
}

fn frame_pixels(probe: &Probe, dest: &Path) -> Result<Value> {
    // Let the pending real WM_PAINT submit. Do not call Model::paint here,
    // because that could hide a missed invalidation leaving a stale frame.
    unsafe {
        let _ = UpdateWindow(probe.hwnd);
    }
    let raw = probe.state.model.borrow().render.presented_rgba(CANVAS)?;
    let marquee = raw
        .chunks_exact(4)
        .filter(|p| {
            p[0] <= 10 && p[1] >= 100 && p[1] <= 140 && p[2] >= 200 && p[2] <= 235 && p[3] >= 245
        })
        .count();
    let shape = raw
        .chunks_exact(4)
        .filter(|p| {
            p[0] >= 105 && p[0] <= 120 && p[1] >= 180 && p[1] <= 201 && p[2] >= 245 && p[3] >= 245
        })
        .count();
    let pixels = raw
        .chunks_exact(4)
        .map(|p| {
            let behind = (210 * (255 - u16::from(p[3])) + 127) / 255;
            let c = |i| (u16::from(p[i]) + behind).min(255) as u8;
            u32::from_le_bytes([c(0), c(1), c(2), 255])
        })
        .collect::<Vec<_>>();
    write_bitmap(dest, CANVAS, &pixels)?;
    Ok(json!({"marquee_blue_pixels":marquee,"shape_blue_pixels":shape}))
}

fn seed_box(probe: &Probe, title: &str, r: Bounds, files: &[&Path], id: u64) -> Result<()> {
    let mut m = probe.state.model.borrow_mut();
    m.commit_organizer(Command::AddBox {
        title: title.into(),
        bounds: r,
    })?;
    m.commit_organizer(serde_json::from_value(
        json!({"kind":"set_box_background","id":id,"background":"transparent"}),
    )?)?;
    for file in files {
        let item = m
            .entries
            .iter()
            .find(|e| e.path == *file)
            .ok_or("Fixture Shell source absent")?
            .identity
            .clone();
        m.commit_organizer(Command::Place {
            item,
            home: Home::Box(BoxId(id)),
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "reads the actual private-thread Win32 cursor and compositor around box gestures"]
fn organizer_box_shape_cursor_returns_to_arrow_after_release() {
    private(shape_cursor);
}

fn shape_cursor(desk: &IsolatedDesktop) -> Result<()> {
    let out = evidence("cursor")?;
    let asset = out.join("A-owned.txt");
    fs::write(&asset, b"owned gesture fixture")?;
    let layout = out.join("layout.json");
    let old = std::env::var_os("DESKTOP_BOX_GESTURE_BASELINE").is_some();
    let probe = Probe::new_in(&[&asset], true, Some(layout.clone()))?;
    seed_box(
        &probe,
        "移动与尺寸",
        Bounds {
            x: 220,
            y: 95,
            width: 301,
            height: 240,
        },
        &[&asset],
        1,
    )?;
    unsafe {
        let _ = InvalidateRect(Some(probe.hwnd), None, false);
    }
    frame_pixels(&probe, &out.join("00-initial.bmp"))?;
    let mut records = vec![];
    for (label, expected, is_resize) in [("title", "sizeall", false), ("resize", "sizenwse", true)]
    {
        let s0 = state(&probe);
        let q = ui_box(&s0, 0);
        let r = bounds(&q[if is_resize { "resize" } else { "header" }]);
        let grab = if is_resize {
            at(r.left + 5, r.top + 5)
        } else {
            at(r.left + 24, r.top + 12)
        };
        mouse(probe.hwnd, WM_MOUSEMOVE, grab, 0);
        let on_handle = if old {
            cursor(&probe)?
        } else {
            json!({"cursor":held_cursor()?})
        };
        let end = at(grab.x + 43, grab.y + 29);
        mouse(probe.hwnd, WM_LBUTTONDOWN, grab, 1);
        move_path(&probe, grab, end, 1);
        let outline = aim(&probe);
        assert!(!outline.is_null());
        let held_pixels = frame_pixels(&probe, &out.join(format!("{label}-01-held.bmp")))?;
        let release = release_on_private_desktop(desk, &probe, end)?;
        let dropped = state(&probe);
        assert_eq!(release["modal"], Value::Null);
        assert_eq!(rev(&dropped), rev(&s0) + 1);
        assert_eq!(ui_box(&dropped, 0)["rect"], outline);
        assert!(aim(&probe).is_null());
        assert_eq!(dropped["captured"], false);
        let body = bounds(&ui_box(&dropped, 0)["body"]);
        let blank_body = at(body.left + 19, body.bottom - 53);
        assert!(hit_at(&probe, blank_body).is_null());
        // The native ordering hit-test → SETCURSOR can precede the next
        // MOUSEMOVE. Also ask again after the new client point is published.
        let hit_test = hit_test_message(&probe, blank_body)?;
        let private_position_available = unsafe { GetCursorPos(&mut POINT::default()) }.is_ok();
        let early = cursor(&probe)?;
        mouse(probe.hwnd, WM_MOUSEMOVE, blank_body, 0);
        let body_cursor = if old {
            cursor(&probe)?
        } else {
            json!({"cursor":held_cursor()?})
        };
        let wallpaper = at(724, 468);
        assert!(hit_at(&probe, wallpaper).is_null());
        let _ = hit_test_message(&probe, wallpaper)?;
        mouse(probe.hwnd, WM_MOUSEMOVE, wallpaper, 0);
        let wallpaper_cursor = if old {
            cursor(&probe)?
        } else {
            json!({"cursor":held_cursor()?})
        };
        let still = state(&probe);
        assert_eq!(still["organizer"], dropped["organizer"]);
        assert!(aim(&probe).is_null());
        let settled_pixels = frame_pixels(&probe, &out.join(format!("{label}-02-idle.bmp")))?;
        assert!(held_pixels["shape_blue_pixels"].as_u64().unwrap() > 50);
        assert_eq!(settled_pixels["shape_blue_pixels"], 0);
        let current = bounds(&ui_box(&still, 0)[if is_resize { "resize" } else { "header" }]);
        let back_on_handle = if is_resize {
            at(current.left + 5, current.top + 5)
        } else {
            at(current.left + 24, current.top + 12)
        };
        let _ = hit_test_message(&probe, back_on_handle)?;
        mouse(probe.hwnd, WM_MOUSEMOVE, back_on_handle, 0);
        let restored = if old {
            cursor(&probe)?
        } else {
            json!({"cursor":held_cursor()?})
        };
        records.push(json!({"type":label,"before":s0,"held_aim":outline,"held_pixels":held_pixels,"with_cursor":on_handle,
            "normal_release":dropped,"body_hit_test":hit_test,"before_body_move":early,
            "private_screen_cursor_available":private_position_available,
            "after_body_move":body_cursor,"on_wallpaper":wallpaper_cursor,"idle_pixels":settled_pixels,
            "back_on_handle":restored}));
        assert_eq!(on_handle["cursor"], expected);
        assert_eq!(restored["cursor"], expected);
        if old {
            assert_eq!(early["cursor"], expected);
            assert_eq!(body_cursor["cursor"], expected);
            assert_eq!(wallpaper_cursor["cursor"], expected);
        } else {
            if !private_position_available {
                assert_eq!(early["cursor"], "arrow");
            }
            assert_eq!(body_cursor["cursor"], "arrow");
            assert_eq!(wallpaper_cursor["cursor"], "arrow");
        }
    }
    // Discriminate a lost UP from the user's normal-release cursor report.
    let before = state(&probe);
    let header = bounds(&ui_box(&before, 0)["header"]);
    let start = at(header.left + 27, header.top + 12);
    let held = at(start.x + 39, start.y + 27);
    mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1);
    mouse(probe.hwnd, WM_MOUSEMOVE, held, 1);
    let before_lost_up = aim(&probe);
    mouse(probe.hwnd, WM_MOUSEMOVE, at(held.x + 30, held.y + 12), 0);
    let after_lost_up = aim(&probe);
    let no_buttons = state(&probe);
    let no_button_pixels = frame_pixels(&probe, &out.join("03-no-button-after-unseen-up.bmp"))?;
    unsafe {
        SendMessageW(probe.hwnd, WM_CANCELMODE, None, None);
    }
    let after_cancel = state(&probe);
    assert!(aim(&probe).is_null());
    assert_eq!(after_cancel["organizer"], before["organizer"]);
    // Taking capture through a different known private HWND generates the
    // actual WM_CAPTURECHANGED rather than forging a desktop-device event.
    let sink = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            w!("Owned capture sink"),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        )?
    };
    mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1);
    mouse(probe.hwnd, WM_MOUSEMOVE, held, 1);
    assert!(!aim(&probe).is_null());
    let from_capture = unsafe { keys::SetCapture(sink.0) };
    assert_eq!(from_capture, probe.hwnd.0);
    assert!(aim(&probe).is_null());
    unsafe {
        keys::ReleaseCapture();
        DestroyWindow(sink)?;
    }
    mouse(probe.hwnd, WM_MOUSEMOVE, at(740, 471), 0);
    let after_capture_loss = state(&probe);
    assert_eq!(after_capture_loss["organizer"], before["organizer"]);
    let after_loss_pixels = frame_pixels(&probe, &out.join("04-after-real-capture-loss.bmp"))?;
    assert_eq!(after_loss_pixels["shape_blue_pixels"], 0);
    assert_eq!(fs::read(asset)?, b"owned gesture fixture");
    write_json(
        &out.join("result.json"),
        &json!({"baseline":old,"private_desktop":true,
        "cursor_observer":"GetCursor on the owned private UI thread after real WM_SETCURSOR",
        "shape_gestures":records,"no_up":{"before_aim":before_lost_up,"after_no_button_aim":after_lost_up,
        "state":no_buttons,"pixels":no_button_pixels},"real_capture_loss":{"layout":after_capture_loss,"pixels":after_loss_pixels}}),
    )?;
    println!("Private box shape cursor evidence: {}", out.display());
    if old {
        assert!(!after_lost_up.is_null());
    } else {
        assert!(after_lost_up.is_null());
        assert_eq!(no_buttons["captured"], false);
        assert_eq!(no_button_pixels["shape_blue_pixels"], 0);
    }
    Ok(())
}

#[test]
#[ignore = "selects and moves disposable members through an owned transparent-box window"]
fn organizer_box_marquee_selects_only_members_in_its_origin_box() {
    private(box_marquee);
}

fn box_marquee(desk: &IsolatedDesktop) -> Result<()> {
    let out = evidence("marquee")?;
    let files = [
        "A-member.txt",
        "B-member.txt",
        "C-loose-through-transparent.txt",
        "D-other-box.txt",
        "E-wallpaper.txt",
    ]
    .map(|n| out.join(n));
    for file in &files {
        fs::write(file, file.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    let paths = files.each_ref().map(PathBuf::as_path);
    let old = std::env::var_os("DESKTOP_BOX_GESTURE_BASELINE").is_some();
    let native = [
        at(50, 50),
        at(50, 150),
        at(390, 124),
        at(50, 248),
        at(72, 395),
    ];
    let probe = Probe::new_in_at(&paths, true, Some(out.join("layout.json")), |i| native[i])?;
    seed_box(
        &probe,
        "透明来源盒",
        Bounds {
            x: 160,
            y: 70,
            width: 326,
            height: 260,
        },
        &paths[..2],
        1,
    )?;
    seed_box(
        &probe,
        "另一盒",
        Bounds {
            x: 515,
            y: 70,
            width: 243,
            height: 260,
        },
        &[paths[3]],
        2,
    )?;
    unsafe {
        let _ = InvalidateRect(Some(probe.hwnd), None, false);
    }
    frame_pixels(&probe, &out.join("00-initial.bmp"))?;
    let before = state(&probe);
    let body = bounds(&ui_box(&before, 0)["body"]);
    let body2 = bounds(&ui_box(&before, 1)["body"]);
    let pts = paths.map(|f| point(&item(&before, f)["icon"]));
    let ids = paths.map(|f| item(&before, f)["id"].clone());
    let stable = paths.map(|f| item(&before, f)["organizer_id"].clone());
    let start = at(body.left + 6, body.bottom - 65);
    let end = at(
        pts[3].x + 12,
        bounds(&item(&before, paths[0])["icon"]).top - 4,
    );
    let unscoped = Rect {
        left: start.x,
        top: end.y,
        right: end.x,
        bottom: start.y,
    };
    assert!(body.contains(start) && hit_at(&probe, start).is_null());
    for index in 0..4 {
        assert!(unscoped.contains(pts[index]));
        assert_eq!(hit_at(&probe, pts[index]), ids[index]);
    }
    // Ordinary wallpaper range remains usable outside both boxes.
    let wall_start = at(9, 359);
    let wall_end = at(pts[4].x + 31, pts[4].y + 29);
    assert!(hit_at(&probe, wall_start).is_null());
    mouse(probe.hwnd, WM_LBUTTONDOWN, wall_start, 1);
    move_path(&probe, wall_start, wall_end, 1);
    let wallpaper_held = state(&probe);
    mouse(probe.hwnd, WM_LBUTTONUP, wall_end, 0);
    let wallpaper_after = state(&probe);
    assert_eq!(wallpaper_after["selected"], json!([ids[4]]));
    assert!(!wallpaper_held["marquee"].is_null());
    assert!(wallpaper_after["marquee"].is_null());
    let begin = |mods: usize| {
        mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1 | mods);
        move_path(&probe, start, end, 1 | mods);
        state(&probe)
    };
    let held = begin(0);
    let drawn = frame_pixels(&probe, &out.join("01-box-body-held.bmp"))?;
    mouse(probe.hwnd, WM_LBUTTONUP, end, 0);
    let after = state(&probe);
    frame_pixels(&probe, &out.join("02-box-body-release.bmp"))?;
    let record = out.join("result.json");
    let initial_record = json!({"baseline":old,"private_desktop":true,"true_empty_press":[start.x,start.y],
        "out_of_box_release":[end.x,end.y],"interfering_loose_and_other_box_ids":[ids[2],ids[3]],
        "source_body":rect_json(body),"unscoped_rect":rect_json(unscoped),
        "before":before,"wallpaper_held":wallpaper_held,"wallpaper_after":wallpaper_after,
        "box_held":held,"actual_held_pixels":drawn,"box_after":after});
    write_json(&record, &initial_record)?;
    println!(
        "Private transparent body marquee evidence: {}",
        out.display()
    );
    if old {
        assert!(held["marquee"].is_null());
        assert_eq!(drawn["marquee_blue_pixels"], 0);
        assert_eq!(held["selected"], json!([ids[4]]));
        assert_eq!(after["selected"], json!([ids[4]]));
        return Ok(());
    }
    assert_eq!(held["captured"], true);
    assert_eq!(held["selected"], json!([ids[0], ids[1]]));
    assert_eq!(after["selected"], json!([ids[0], ids[1]]));
    assert_eq!(after["captured"], false);
    assert!(after["marquee"].is_null());
    assert_eq!(rev(&after), rev(&before));
    let visible_band = bounds(&held["marquee"]);
    assert_eq!(visible_band.intersection(body), Some(visible_band));
    assert!(visible_band.contains(pts[0]) && visible_band.contains(pts[1]));
    assert!(drawn["marquee_blue_pixels"].as_u64().unwrap() > 50);
    // Transparent box still passes a real click through to an actually
    // visible loose icon, without treating it as a box member.
    click(&probe, pts[2], 0);
    assert_eq!(state(&probe)["selected"], json!([ids[2]]));
    click(&probe, pts[0], 0);
    let ctrl = begin(8);
    assert_eq!(ctrl["selected"], json!([ids[1]]));
    mouse(probe.hwnd, WM_LBUTTONUP, end, 8);
    let ctrl_after = state(&probe);
    assert_eq!(ctrl_after["selected"], json!([ids[1]]));
    click(&probe, pts[0], 0);
    let cancel_held = begin(0);
    assert_eq!(cancel_held["selected"], json!([ids[0], ids[1]]));
    unsafe {
        SendMessageW(probe.hwnd, WM_CANCELMODE, None, None);
    }
    let cancelled = state(&probe);
    assert_eq!(cancelled["selected"], json!([ids[0]]));
    assert!(cancelled["marquee"].is_null());
    assert_eq!(cancelled["captured"], false);
    begin(0);
    mouse(probe.hwnd, WM_LBUTTONUP, end, 0);
    assert_eq!(state(&probe)["selected"], json!([ids[0], ids[1]]));
    let drop = at(body2.right - 35, body2.bottom - 39);
    assert!(hit_at(&probe, drop).is_null());
    mouse(probe.hwnd, WM_LBUTTONDOWN, pts[0], 1);
    move_path(&probe, pts[0], drop, 1);
    let multi_held = state(&probe);
    let release = release_on_private_desktop(desk, &probe, drop)?;
    assert!(release["modal"].is_null());
    let moved = state(&probe);
    assert_eq!(moved["organizer"]["boxes"][0]["members"], json!([]));
    assert_eq!(
        moved["organizer"]["boxes"][1]["members"],
        json!([stable[3], stable[0], stable[1]])
    );
    assert_eq!(
        item(&moved, paths[2])["cell"],
        item(&before, paths[2])["cell"]
    );
    assert_eq!(
        item(&moved, paths[3])["cell"],
        item(&before, paths[3])["cell"]
    );
    assert_eq!(
        item(&moved, paths[4])["cell"],
        item(&before, paths[4])["cell"]
    );
    assert_eq!(rev(&moved), rev(&before) + 1);
    assert_eq!(moved["open_dispatches"], 0);
    for f in &files {
        assert_eq!(
            fs::read(f)?,
            f.file_name().unwrap().to_string_lossy().as_bytes()
        );
    }
    frame_pixels(&probe, &out.join("03-multi-move-resolved.bmp"))?;
    let mut result = initial_record;
    result["modifiers_and_cancel"] =
        json!({"ctrl_held":ctrl,"ctrl_after":ctrl_after,"cancelled":cancelled});
    result["multi"] = json!({"held":multi_held,"after":moved,"source_files_unchanged":true});
    write_json(&record, &result)?;
    Ok(())
}

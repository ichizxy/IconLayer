//! Private-window acceptance for dense native loose placement.
use super::*;
use crate::input;

#[path = "OrganizerOriginReturnR1Check.rs"]
mod r1;

fn placement_mode(probe: &Probe, name: &str) -> Result<Value> {
    let command = serde_json::from_value::<Command>(
        json!({"kind":"set_desktop_placement_mode","mode":name}),
    )?;
    let mut model = probe.state.model.borrow_mut();
    model.commit_organizer(command)?;
    let state = model.inspect();
    assert_eq!(state["organizer"]["desktop_placement_mode"], name);
    assert_eq!(state["organizer_ui"]["desktop_placement_mode"], name);
    Ok(state)
}

fn cell(state: &Value, path: &Path) -> Point {
    let t = &item(state, path)["cell"];
    Point {
        x: t[0].as_i64().unwrap() as i32,
        y: t[1].as_i64().unwrap() as i32,
    }
}

fn same_cells(a: &Value, b: &Value, paths: &[PathBuf]) {
    for path in paths {
        assert_eq!(
            item(a, path)["cell"],
            item(b, path)["cell"],
            "{}",
            path.display()
        );
    }
}

fn safe_preview(held: &Value) {
    assert_ne!(held["preview"]["state"], "blocked");
    assert!(held["preview"]["reason"].is_null());
    assert_eq!(held["opaque_red_pixels"], 0);
}

fn calibrate(probe: &Probe, dpi: u32, grid: input::Grid) -> Result<()> {
    let mut model = probe.state.model.borrow_mut();
    // Set only the owned fixture's geometry before any input, then rebuild
    // from the same real disposable Shell entries. No live desktop query.
    let mut profile = Profile::standalone(model.area, dpi);
    profile.grid = grid;
    profile.inset.x = (grid.step.x - profile.icon) / 2;
    profile.limits.single_click = false;
    model.text = Text::new(&profile)?;
    model.profile = profile;
    model.positions.clear();
    model.reload(&*probe.host)
}

fn hit(probe: &Probe, at: Point) -> Result<Value> {
    let m = probe.state.model.borrow();
    Ok(serde_json::to_value(m.input.hit(&m.hit_layout(), at))?)
}

fn fixture_pixels(probe: &Probe, frame: Rect, path: &Path) -> Result<()> {
    let mut model = probe.state.model.borrow_mut();
    model.paint(probe.hwnd, &*probe.host)?;
    let raw = model.render.presented_rgba(frame)?;
    let pixels = raw
        .chunks_exact(4)
        .map(|p| {
            let behind = (228 * (255 - u16::from(p[3])) + 127) / 255;
            let color = |i| (u16::from(p[i]) + behind).min(255) as u8;
            u32::from_le_bytes([color(0), color(1), color(2), 255])
        })
        .collect::<Vec<_>>();
    write_bitmap(path, frame, &pixels)
}

#[test]
#[ignore = "uses only a private Win32 desktop with calibrated native positions and disposable sources"]
fn organizer_loose_icon_returns_to_dense_native_origin() {
    std::thread::spawn(|| dense_native_return().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn dense_native_return() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _ole = Ole;
    let baseline = std::env::var_os("DESKTOP_NATIVE_RETURN_BASELINE").is_some();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/dense-native-return-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let paths =
        ["A-return.txt", "B-tight-neighbor.txt", "C-untouched.txt"].map(|name| out.join(name));
    for path in &paths {
        fs::write(path, path.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    // Explorer reports icon-left coordinates. At 144 DPI the native field's
    // 115 px stride and the 72 px icon give exactly 21 px of horizontal inset.
    let native = |i| {
        [
            Point { x: 46, y: 152 },
            Point { x: 46, y: 302 },
            Point {
                x: if baseline { 257 } else { 291 },
                y: 115,
            },
        ][i]
    };
    let refs = paths.each_ref().map(PathBuf::as_path);
    let layout = out.join("layout.json");
    let make_probe = |store: PathBuf| -> Result<Probe> {
        let probe = Probe::new_in_at(&refs, true, Some(store), native)?;
        calibrate(
            &probe,
            144,
            input::Grid {
                origin: Point { x: 25, y: 2 },
                step: Point { x: 115, y: 150 },
                bounds: CANVAS,
            },
        )?;
        Ok(probe)
    };
    let probe = make_probe(layout.clone())?;
    let read = || probe.state.model.borrow().inspect();
    let original = read();
    assert_eq!(item(&original, &paths[0])["cell"], json!([25, 152]));
    assert_eq!(item(&original, &paths[1])["cell"], json!([25, 302]));
    assert_eq!(original["dpi"], 144);
    assert_eq!(original["grid"]["spacing"], json!([115, 150]));
    if !baseline {
        assert_eq!(original["organizer"]["desktop_placement_mode"], "grid");
        assert_eq!(original["organizer_ui"]["desktop_placement_mode"], "grid");
    }
    assert!(
        original["organizer"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["position"].is_null())
    );
    let origin = Point { x: 25, y: 152 };
    let far = Point { x: 372, y: 336 };
    let neighbor = Point { x: 25, y: 302 };
    let first_offset = Point { x: 76, y: 60 };
    let second_offset = Point { x: 39, y: 45 };
    let add = |p: Point, offset: Point| Point {
        x: p.x + offset.x,
        y: p.y + offset.y,
    };
    let begin = |state: &Value, cell: Point, offset: Point| {
        let from = add(cell, offset);
        let model = probe.state.model.borrow();
        assert_eq!(
            serde_json::to_value(model.input.hit(&model.hit_layout(), from)).unwrap(),
            item(state, &paths[0])["id"]
        );
        drop(model);
        mouse(probe.hwnd, WM_LBUTTONDOWN, from, 1);
        from
    };
    let motion = |from: Point, to: Point| {
        for i in [1, 2, 3, 4] {
            let at = Point {
                x: from.x + (to.x - from.x) * i / 4,
                y: from.y + (to.y - from.y) * i / 4,
            };
            mouse(probe.hwnd, WM_MOUSEMOVE, at, 1);
        }
    };
    let held = |label: &str, from: Point, at: Point, offset: Point| -> Result<Value> {
        let state = read();
        let model = probe.state.model.borrow();
        let hit = model.input.hit(&model.hit_layout(), at);
        drop(model);
        frame(&probe, &out.join(format!("{label}.bmp")))?;
        let preview = &state["drag"]["desktop_preview"];
        let red_pixels = if let Some(r) = preview["rects"][0].as_array() {
            let v = |i: usize| r[i].as_i64().unwrap() as i32;
            probe
                .state
                .model
                .borrow()
                .render
                .presented_rgba(Rect {
                    left: v(0),
                    top: v(1),
                    right: v(2),
                    bottom: v(3),
                })?
                .chunks_exact(4)
                .filter(|pixel| {
                    pixel[0] >= 230 && pixel[1] <= 100 && pixel[2] <= 100 && pixel[3] >= 240
                })
                .count()
        } else {
            0
        };
        Ok(
            json!({"press":[from.x,from.y],"pointer":[at.x,at.y],"grab_offset":[offset.x,offset.y],
            "preview":preview,"delta":state["drag"]["delta"],"hit_under_pointer":hit,
            "opaque_red_pixels":red_pixels,"captured":state["captured"]}),
        )
    };
    let end = |at| -> Result<Value> {
        let receipt = release_on_private_desktop(&isolated, &probe, at)?;
        assert!(receipt["modal"].is_null());
        Ok(read())
    };
    frame(&probe, &out.join("00-native-dense.bmp"))?;
    let from = begin(&original, origin, first_offset);
    let pixels = |rect| probe.state.model.borrow().render.presented_rgba(rect);
    // This region is inside B's future image in the following column.
    let future_b = Rect {
        left: 170,
        top: 18,
        right: 220,
        bottom: 66,
    };
    let empty_before = pixels(future_b)?;
    let b_name = Rect {
        left: 31,
        top: 385,
        right: 133,
        bottom: 423,
    };
    let name_before = pixels(b_name)?;
    if !baseline {
        // Sample the interior of A's actual Shell artwork, away from the guide.
        // Both pointer positions resolve to the same cell; only the ghost moves.
        let crop = Rect {
            left: 58,
            top: 164,
            right: 106,
            bottom: 218,
        };
        let mut samples = Vec::new();
        for dx in [437, 444] {
            let delta = Point { x: dx, y: 0 };
            let at = add(from, delta);
            mouse(probe.hwnd, WM_MOUSEMOVE, at, 1);
            let guide = read()["drag"]["desktop_preview"]["guide"].clone();
            frame(&probe, &out.join(format!("slow-{dx}.bmp")))?;
            samples.push((guide, pixels(crop.translated(delta))?));
        }
        assert!(!samples[0].0.is_null());
        assert_eq!(samples[0].0, samples[1].0);
        assert!(samples[0].1.chunks_exact(4).any(|pixel| pixel[3] > 100));
        assert_eq!(
            samples[0].1, samples[1].1,
            "artwork translated exactly seven pixels"
        );
        assert_ne!(
            samples[0].1,
            pixels(crop.translated(Point { x: 437, y: 0 }))?,
            "artwork did not stay at the old cursor or snap to the guide"
        );
    }
    let far_first = add(far, first_offset);
    motion(from, far_first);
    let away_held = held("01-held-away", from, far_first, first_offset)?;
    motion(far_first, from);
    let held_return = held("02-held-at-original", from, from, first_offset)?;
    let same = end(from)?;
    let from = begin(&same, origin, first_offset);
    motion(from, far_first);
    let away = end(far_first)?;
    let far_placed = cell(&away, &paths[0]);
    let promised_far = &away_held["preview"]["rects"][0];
    assert_eq!(
        json!([far_placed.x, far_placed.y]),
        json!([promised_far[0], promised_far[1]])
    );
    let from_far = begin(&away, far_placed, second_offset);
    let back = add(origin, second_offset);
    motion(from_far, back);
    let free_return = held(
        "03-return-after-releasing-away",
        from_far,
        back,
        second_offset,
    )?;
    let back_result = end(back)?;
    let cell_before_conflict = cell(&back_result, &paths[0]);
    let occupied_start = begin(&back_result, cell_before_conflict, second_offset);
    let at_occupied = add(neighbor, second_offset);
    motion(occupied_start, at_occupied);
    let occupied = held(
        "04-genuinely-occupied",
        occupied_start,
        at_occupied,
        second_offset,
    )?;
    write_json(&out.join("04-while-held.json"), &occupied)?;
    if !baseline {
        assert_eq!(
            pixels(future_b)?,
            empty_before,
            "B must not move while held"
        );
    }
    if !baseline {
        assert!(name_before.chunks_exact(4).any(|pixel| pixel[3] > 100));
        assert_eq!(
            pixels(b_name)?,
            name_before,
            "leave B's name readable under the ghost"
        );
    }
    let occupied_after = end(at_occupied)?;
    write_json(&out.join("05-after-occupied.json"), &occupied_after)?;
    frame(&probe, &out.join("05-after-occupied.bmp"))?;
    if !baseline {
        assert_ne!(
            pixels(future_b)?,
            empty_before,
            "B should enter its new seat on release"
        );
    }
    let accepted_path = out.join("accepted-before-undo.json");
    fs::copy(&layout, &accepted_path)?;
    undo(&probe)?;
    let reverted = read();
    let free_result = if baseline {
        None
    } else {
        let free = placement_mode(&probe, "free")?;
        same_cells(&reverted, &free, &paths);
        let safe = Point { x: 379, y: 337 };
        let free_from = begin(&free, origin, first_offset);
        let free_away = add(safe, first_offset);
        motion(free_from, free_away);
        motion(free_away, free_from);
        let free_held_return = held("06-free-held-original", free_from, free_from, first_offset)?;
        let free_held_after = end(free_from)?;
        assert_eq!(free_held_after["organizer"], free["organizer"]);
        safe_preview(&free_held_return);
        let free_from = begin(&free_held_after, origin, first_offset);
        motion(free_from, free_away);
        let arbitrary = held("07-free-off-grid", free_from, free_away, first_offset)?;
        let free_moved = end(free_away)?;
        safe_preview(&arbitrary);
        assert_eq!(
            arbitrary["preview"]["rects"][0],
            json!([379, 337, 494, 487])
        );
        assert_eq!(cell(&free_moved, &paths[0]), safe);
        let free_far_from = begin(&free_moved, safe, second_offset);
        motion(free_far_from, back);
        let free_home = held(
            "08-free-return-original",
            free_far_from,
            back,
            second_offset,
        )?;
        let free_home_after = end(back)?;
        safe_preview(&free_home);
        assert_eq!(cell(&free_home_after, &paths[0]), origin);
        let stage_stack = begin(&free_home_after, origin, second_offset);
        motion(stage_stack, at_occupied);
        let stacking = held("09-free-stack", stage_stack, at_occupied, second_offset)?;
        safe_preview(&stacking);
        assert_eq!(stacking["hit_under_pointer"], item(&free, &paths[1])["id"]);
        let stacked = end(at_occupied)?;
        assert_eq!(cell(&stacked, &paths[0]), neighbor);
        assert_eq!(
            stacked["organizer"]["desktop_stack"]
                .as_array()
                .unwrap()
                .last(),
            Some(&item(&stacked, &paths[0])["organizer_id"]),
        );
        for neighbor_path in &paths[1..] {
            assert_eq!(
                cell(&stacked, neighbor_path),
                cell(&original, neighbor_path)
            );
        }
        frame(&probe, &out.join("10-free-stacked.bmp"))?;
        let free_layout = out.join("free-stack-on-disk.json");
        fs::copy(&layout, &free_layout)?;
        let lift_start = begin(&stacked, neighbor, second_offset); // A, not B, now wins the same hit.
        motion(lift_start, back);
        let lifted = end(back)?;
        assert_eq!(cell(&lifted, &paths[0]), origin);
        let hit_after_lift = {
            let m = probe.state.model.borrow();
            serde_json::to_value(m.input.hit(&m.hit_layout(), at_occupied))?
        };
        assert_eq!(hit_after_lift, item(&lifted, &paths[1])["id"]);
        let grid_again = placement_mode(&probe, "grid")?;
        same_cells(&lifted, &grid_again, &paths);
        undo(&probe)?;
        let undo_lift = read();
        // Changing the preference is not a layout Undo. The last actual drag
        // is undone, including z-order, while the selected mode stays grid.
        assert_eq!(undo_lift["organizer"]["desktop_placement_mode"], "grid");
        same_cells(&stacked, &undo_lift, &paths);
        assert_eq!(undo_lift["open_dispatches"], 0);
        Some((
            free_layout,
            json!({"switched_without_layout_move":free,"held_home":free_held_return,
            "off_grid":arbitrary,"off_grid_saved":free_moved,"return_to_native":free_home,
            "stack_held":stacking,"stacked":stacked,"lifted":lifted,"revealed_hit":hit_after_lift,
            "switched_back_without_layout_move":grid_again,"undo_restored_stack_but_kept_grid":undo_lift}),
        ))
    };
    drop(probe);
    let cold = make_probe(accepted_path)?;
    let cold_state = cold.state.model.borrow().inspect();
    drop(cold);
    let free_result = if let Some((store, mut result)) = free_result {
        let cold_free = make_probe(store)?;
        let state = cold_free.state.model.borrow().inspect();
        assert_eq!(state["organizer"]["desktop_placement_mode"], "free");
        same_cells(&result["stacked"], &state, &paths);
        {
            let m = cold_free.state.model.borrow();
            let top = serde_json::to_value(m.input.hit(&m.hit_layout(), at_occupied))?;
            assert_eq!(top, item(&state, &paths[0])["id"]);
        }
        result["cold_free_stack"] = state;
        Some(result)
    } else {
        None
    };
    write_json(
        &out.join("result.json"),
        &json!({"baseline":baseline,"private_desktop":true,"device_input_used":false,
            "dpi":144,"actual_grid_footprint":[115,150],"original":original,
            "held_away":away_held,"held_return":held_return,"after_held_return":same,
            "released_away":away,"return_after_release":free_return,"after_return_after_release":back_result,
            "occupied":occupied,"after_occupied":occupied_after,"undo":reverted,
            "cold_window":cold_state,"free_mode":free_result}),
    )?;
    println!(
        "Dense native original desktop position evidence: {}",
        out.display()
    );
    assert_eq!(held_return["delta"], json!([0, 0]));
    assert_eq!(
        held_return["hit_under_pointer"],
        item(&original, &paths[0])["id"]
    );
    assert!(
        free_return["hit_under_pointer"].is_null(),
        "original pointer target is no longer empty"
    );
    assert_eq!(same["organizer"], original["organizer"]);
    assert_eq!(away_held["preview"]["state"], "available");
    if baseline {
        assert_eq!(occupied["preview"]["state"], "blocked");
        assert!(occupied["opaque_red_pixels"].as_u64().unwrap() > 50);
        assert_eq!(occupied_after["last_action"]["kind"], "drop-blocked");
        assert_eq!(occupied_after["last_action"]["message"], CONFLICT);
        assert_eq!(occupied_after["organizer"], back_result["organizer"]);
        for stamp in [&held_return, &free_return] {
            assert_eq!(stamp["preview"]["rects"][0], json!([24, 156, 139, 306]));
            assert_eq!(stamp["preview"]["state"], "blocked");
            assert!(stamp["opaque_red_pixels"].as_u64().unwrap() > 50);
        }
        assert_eq!(same["last_action"]["kind"], "drop-blocked");
        assert_eq!(same["last_action"]["message"], CONFLICT);
        assert_eq!(back_result["last_action"]["message"], CONFLICT);
        assert_eq!(back_result["organizer"], away["organizer"]);
        assert_eq!(
            item(&reverted, &paths[0])["cell"],
            json!([origin.x, origin.y])
        );
    } else {
        for snapshot in [&held_return, &free_return, &occupied] {
            safe_preview(snapshot);
        }
        // The non-square native step is 115 × 150 at this DPI. An empty
        // drag lands at (25 + 3*115, 2 + 2*150), not on an 8 DIP sub-grid.
        assert_eq!(
            away_held["preview"]["rects"][0],
            json!([370, 302, 485, 452])
        );
        assert_eq!(cell(&away, &paths[0]), Point { x: 370, y: 302 });
        assert_eq!(
            free_return["preview"]["rects"][0],
            json!([25, 152, 140, 302])
        );
        assert_eq!(cell(&back_result, &paths[0]), origin);
        assert_eq!(occupied["preview"]["rects"][0], json!([25, 302, 140, 452]));
        assert_eq!(cell(&occupied_after, &paths[0]), neighbor);
        assert_eq!(
            occupied["preview"]["displaced"],
            json!([{"item":item(&back_result,&paths[1])["organizer_id"],"rect":[140,2,255,152]}])
        );
        assert_eq!(cell(&occupied_after, &paths[1]), Point { x: 140, y: 2 });
        assert_eq!(
            occupied_after["organizer"]["revision"].as_u64().unwrap(),
            back_result["organizer"]["revision"].as_u64().unwrap() + 1
        );
        same_cells(&back_result, &reverted, &paths);
        assert_eq!(cold_state["organizer"]["desktop_placement_mode"], "grid");
    }
    for (i, path) in paths.iter().enumerate() {
        assert_eq!(
            fs::read(path)?,
            path.file_name().unwrap().to_string_lossy().as_bytes()
        );
        assert_eq!(
            item(&cold_state, path)["cell"],
            item(&occupied_after, path)["cell"]
        );
        if i > 0 {
            for s in [&same, &away, &back_result, &reverted] {
                assert_eq!(item(s, path)["cell"], item(&original, path)["cell"]);
                assert_eq!(s["open_dispatches"], 0);
            }
            if baseline || i > 1 {
                for s in [&occupied_after, &cold_state] {
                    assert_eq!(cell(s, path), cell(&original, path));
                }
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "uses three disposable items in a full grid on a private non-input Win32 desktop"]
fn organizer_grid_inserts_through_a_full_native_row() {
    std::thread::spawn(|| full_grid().map_err(|e| e.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn full_grid() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe { OleInitialize(None)? };
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/self-draw-desktop/full-native-grid-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(out.parent().unwrap())?;
    fs::create_dir(&out)?;
    let paths = ["A-last.txt", "B-first.txt", "D-middle.txt"].map(|name| out.join(name));
    for path in &paths {
        fs::write(path, path.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    let refs = paths.each_ref().map(PathBuf::as_path);
    let layout = out.join("layout.json");
    let bounds = Rect {
        left: 0,
        top: 0,
        right: 345,
        bottom: 150,
    };
    let native = |i| Point {
        x: [263, 33, 148][i],
        y: 0,
    };
    let make_probe = |store: PathBuf| -> Result<Probe> {
        let probe = Probe::new_in_at(&refs, true, Some(store), native)?;
        let work = RECT {
            left: 0,
            top: 0,
            right: 345,
            bottom: 150,
        };
        probe.state.model.borrow_mut().area = Area {
            work,
            monitor: work,
        };
        // The HWND and the profile agree on the only three legal slots.
        unsafe {
            SetWindowPos(
                probe.hwnd,
                None,
                0,
                0,
                345,
                150,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        calibrate(
            &probe,
            96,
            input::Grid {
                bounds,
                origin: Point { x: 0, y: 0 },
                step: Point { x: 115, y: 150 },
            },
        )?;
        Ok(probe)
    };
    let probe = make_probe(layout.clone())?;
    let read = || probe.state.model.borrow().inspect();
    let before = read();
    let mut client = RECT::default();
    unsafe { GetClientRect(probe.hwnd, &mut client)? };
    assert_eq!((client.right, client.bottom), (345, 150));
    let cells = |state: &Value| {
        paths
            .each_ref()
            .map(|path| item(state, path)["cell"].clone())
    };
    assert_eq!(
        cells(&before),
        [json!([230, 0]), json!([0, 0]), json!([115, 0])]
    );
    let item_ids = paths
        .each_ref()
        .map(|path| item(&before, path)["organizer_id"].clone());
    let rendered = paths
        .each_ref()
        .map(|path| item(&before, path)["id"].clone());
    let before_disk = fs::read(&layout).ok();
    let start = Point { x: 282, y: 38 };
    let target = Point { x: 52, y: 38 };
    let run = || -> Result<Value> {
        assert_eq!(hit(&probe, start)?, rendered[0]);
        mouse(probe.hwnd, WM_LBUTTONDOWN, start, 1);
        for x in [214, 136, 52] {
            mouse(probe.hwnd, WM_MOUSEMOVE, Point { x, y: 38 }, 1);
        }
        let held = read();
        write_json(&out.join("01-full-grid-raw-hold.json"), &held)?;
        assert!(held["captured"].as_bool().unwrap());
        assert_eq!(
            held["drag"]["desktop_preview"]["rects"],
            json!([[0, 0, 115, 150]])
        );
        assert_eq!(held["drag"]["desktop_preview"]["state"], "available");
        assert_eq!(
            held["drag"]["desktop_preview"]["displaced"],
            json!([{"item":item_ids[1],"rect":[115,0,230,150]},{"item":item_ids[2],"rect":[230,0,345,150]}])
        );
        same_cells(&before, &held, &paths);
        assert_eq!(held["organizer"], before["organizer"]);
        assert_eq!(fs::read(&layout).ok(), before_disk);
        Ok(held)
    };
    let held_for_cancel = run()?;
    fixture_pixels(&probe, bounds, &out.join("01-full-grid-push-preview.bmp"))?;
    let red = probe
        .state
        .model
        .borrow()
        .render
        .presented_rgba(bounds)?
        .chunks_exact(4)
        .any(|p| p[0] >= 230 && p[1] <= 100 && p[2] <= 100 && p[3] >= 240);
    assert!(!red);
    unsafe {
        SendMessageW(probe.hwnd, WM_CANCELMODE, None, None);
    }
    let cancelled = read();
    assert_eq!(cancelled["organizer"], before["organizer"]);
    same_cells(&before, &cancelled, &paths);
    assert_eq!(fs::read(&layout).ok(), before_disk);
    assert!(cancelled["drag"].is_null());
    let held_before_drop = run()?;
    let release = release_on_private_desktop(&isolated, &probe, target)?;
    assert!(release["modal"].is_null());
    let accepted = read();
    assert_eq!(
        cells(&accepted),
        [json!([0, 0]), json!([115, 0]), json!([230, 0])]
    );
    assert_eq!(
        accepted["organizer"]["revision"].as_u64().unwrap(),
        before["organizer"]["revision"].as_u64().unwrap() + 1,
    );
    for (i, at) in [target, Point { x: 167, y: 38 }, start]
        .into_iter()
        .enumerate()
    {
        assert_eq!(hit(&probe, at)?, rendered[i]);
    }
    assert_eq!(accepted["open_dispatches"], 0);
    fixture_pixels(&probe, bounds, &out.join("02-full-grid-after.bmp"))?;
    let snapshot = out.join("accepted-layout.json");
    fs::copy(&layout, &snapshot)?;
    undo(&probe)?;
    let reverted = read();
    same_cells(&before, &reverted, &paths);
    assert_eq!(
        reverted["organizer"]["revision"].as_u64().unwrap(),
        accepted["organizer"]["revision"].as_u64().unwrap() + 1
    );
    drop(probe);
    let fresh = make_probe(snapshot)?;
    let cold = fresh.state.model.borrow().inspect();
    same_cells(&accepted, &cold, &paths);
    assert_eq!(cold["organizer"], accepted["organizer"]);
    for path in &paths {
        assert_eq!(
            fs::read(path)?,
            path.file_name().unwrap().to_string_lossy().as_bytes()
        );
    }
    write_json(
        &out.join("result.json"),
        &json!({
            "real_private_hwnd":true,"physical_device_input":false,"capacity":3,"occupied_before":3,
            "before":before,"held_for_cancel":held_for_cancel,"cancel":cancelled,
            "held_for_commit":held_before_drop,"after":accepted,"undo":reverted,"cold":cold,
            "red_preview_pixels":false,"source_bytes_unchanged":true,
        }),
    )?;
    println!(
        "Full native grid pushes amid no extra cells: {}",
        out.display()
    );
    Ok(())
}

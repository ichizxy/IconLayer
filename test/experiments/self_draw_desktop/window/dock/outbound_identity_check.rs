use super::*;
use std::cell::Cell;
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINTL},
    System::SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
};

#[test]
#[ignore = "drives production drag source identity on a private HWND and disposable files"]
fn organizer_outbound_pin_rejects_a_stale_source_before_and_during_ole() {
    std::thread::spawn(|| check().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "uses the private production HWND and exact local OLE registration"]
fn organizer_outbound_reference_reenters_without_changing_home() {
    std::thread::spawn(|| check_returning().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn mouse(window: HWND, message: u32, point: Point, flags: MODIFIERKEYS_FLAGS) {
    let l = (point.x & 0xffff) as isize | (((point.y & 0xffff) as isize) << 16);
    unsafe {
        SendMessageW(
            window,
            message,
            Some(WPARAM(flags.0 as usize)),
            Some(LPARAM(l)),
        );
    }
}

fn gesture(probe: &Probe, from: Point, to: Point, mods: MODIFIERKEYS_FLAGS) {
    let mut old = [0u8; 256];
    unsafe {
        assert_ne!(keys::GetKeyboardState(old.as_mut_ptr()), 0);
    }
    struct KeyRestore([u8; 256]);
    impl Drop for KeyRestore {
        fn drop(&mut self) {
            unsafe {
                keys::SetKeyboardState(self.0.as_ptr());
            }
        }
    }
    let _restore = KeyRestore(old);
    old[keys::VK_LBUTTON as usize] |= 0x80;
    unsafe {
        assert_ne!(keys::SetKeyboardState(old.as_ptr()), 0);
    }
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, MK_LBUTTON);
    mouse(probe.hwnd, WM_MOUSEMOVE, to, mods | MK_LBUTTON);
    mouse(probe.hwnd, WM_LBUTTONUP, to, mods);
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn read_rect(value: &Value) -> Rect {
    let px = |index: usize| value[index].as_i64().unwrap() as i32;
    Rect {
        left: px(0),
        top: px(1),
        right: px(2),
        bottom: px(3),
    }
}

fn check_returning() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, DockEdge, DockSettings};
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
    let output = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("outbound-return-{}-{stamp}", std::process::id()));
    let folder = output.join("native directory");
    fs::create_dir_all(&folder)?;
    let (executable, marker, token) = dock_m3::canary(&output, stamp)?;
    let source = output.join("original.lnk");
    let other = output.join("second.txt");
    shortcut(&source, &executable, Some(Path::new(&token)))?;
    let original_bytes = fs::read(&source)?;
    fs::write(&other, b"neighbor")?;
    let store = output.join("layout.json");
    let probe = Probe::new_in(&[&source, &other, &folder], true, Some(store.clone()))?;
    probe.state.bind_transfer(probe.hwnd)?;
    let (aid, bid, folder_at) = {
        let mut model = probe.state.model.borrow_mut();
        let identity = |p: &Path| {
            model
                .entries
                .iter()
                .find(|e| e.path == p)
                .unwrap()
                .identity
                .clone()
        };
        let (aid, bid) = (identity(&source), identity(&other));
        model.commit_organizer(Command::AddBox {
            title: "Owner".into(),
            bounds: Bounds {
                x: 326,
                y: 95,
                width: 275,
                height: 240,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: aid.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        for edge in [DockEdge::Bottom, DockEdge::Top] {
            model.commit_organizer(Command::AddDock {
                title: "Dock".into(),
                bounds: Bounds::default(),
                settings: DockSettings {
                    edge,
                    auto_hide: false,
                },
            })?;
        }
        model.commit_organizer(Command::PinItems {
            id: BoxId(2),
            items: vec![aid.clone(), bid.clone()],
            sources: vec![],
            before: None,
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
        let folder_at = center(
            model
                .visuals
                .iter()
                .find(|visual| visual.item.folder)
                .unwrap()
                .icon,
        );
        assert_eq!(model.physical_folder_hit(folder_at).unwrap().path, folder);
        (aid, bid, folder_at)
    };
    let dock_point = |id: u64, item: &organizer::ItemId| {
        let ui = probe.state.model.borrow().inspect_docks();
        let dock = ui["docks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["id"] == id)
            .unwrap();
        center(read_rect(
            &dock["tiles"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["key"]["item"] == item.as_str())
                .unwrap()["hit"],
        ))
    };
    let outside = || {
        probe
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot()
    };
    let no_keys = MODIFIERKEYS_FLAGS(0);
    let press_at = dock_point(2, &aid);
    // A click below the threshold still uses the usual Shell launcher once.
    let one_pixel = Point {
        x: press_at.x + 1,
        ..press_at
    };
    gesture(&probe, press_at, one_pixel, no_keys);
    let deadline = Instant::now() + Duration::from_secs(4);
    while fs::read_to_string(&marker).is_err() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(probe.state.model.borrow().open_dispatches, 1);
    assert_eq!(fs::read_to_string(&marker)?.lines().count(), 1);

    // An internal Dock reorder never prepares a Shell data object.
    let unexpected = Rc::new(Cell::new(false));
    let called = unexpected.clone();
    let neighbor = dock_point(2, &bid);
    shell::drag_drop::with_drag_driver_for_test(
        move |_, _, _| {
            called.set(true);
            Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
        },
        || {
            gesture(
                &probe,
                press_at,
                Point {
                    x: neighbor.x + 10,
                    ..neighbor
                },
                no_keys,
            )
        },
    );
    assert!(!unexpected.get());
    let reordered = outside();
    assert_eq!(reordered.boxes[1].tiles[0].item(), Some(&bid));
    assert_eq!(reordered.boxes[1].tiles[1].item(), Some(&aid));
    let reordered_layout = fs::read(&store)?;

    let registered = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let return_from_ole = |target: Point, hover: DROPEFFECT| {
        let dest = screen(probe.hwnd, target);
        let dest = POINTL {
            x: dest.x,
            y: dest.y,
        };
        let receiver = registered.clone();
        let invoked = Rc::new(Cell::new(false));
        let checked = invoked.clone();
        shell::drag_drop::with_drag_driver_for_test(
            move |data, drop_source, allowed| {
                let mut effect = allowed;
                unsafe {
                    receiver.DragEnter(data, MK_LBUTTON | MK_CONTROL, dest, &mut effect)?;
                }
                if effect != hover {
                    return Err(format!("Unexpected before-release effect: {}", effect.0).into());
                }
                let status = unsafe { drop_source.QueryContinueDrag(false, no_keys) };
                if status != DRAGDROP_S_DROP {
                    return Err("The unchanged source refused release".into());
                }
                effect = allowed;
                unsafe {
                    receiver.Drop(data, no_keys, dest, &mut effect)?;
                }
                checked.set(true);
                Ok((status, effect))
            },
            || gesture(&probe, dock_point(2, &aid), folder_at, MK_CONTROL),
        );
        assert!(
            invoked.get(),
            "actual registration did not complete the case: {:?}",
            probe.state.model.borrow().last
        );
        probe.state.model.borrow().last["effect"].clone()
    };
    // No DragOver after Ctrl is released: the actual final target rejects.
    assert_eq!(return_from_ole(folder_at, DROPEFFECT_COPY), "none");
    assert_eq!(
        return_from_ole(Point { x: 200, y: 380 }, DROPEFFECT_NONE),
        "none"
    );
    assert_eq!(
        return_from_ole(Point { x: 500, y: 260 }, DROPEFFECT_NONE),
        "none"
    );
    assert_eq!(outside(), reordered);
    assert_eq!(fs::read(&store)?, reordered_layout);

    let top_menu = {
        let view = probe.state.model.borrow().inspect_docks();
        center(read_rect(
            &view["docks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["id"] == 3)
                .unwrap()["menu"],
        ))
    };
    assert_eq!(return_from_ole(top_menu, DROPEFFECT_LINK), "link");
    let pinned = outside();
    assert_eq!(pinned.boxes[2].tiles[0].item(), Some(&aid));
    assert_eq!(pinned.boxes[1].tiles, reordered.boxes[1].tiles);
    assert_eq!(pinned.boxes[0].members, vec![aid.clone()]);
    assert_eq!(
        pinned
            .items
            .iter()
            .find(|row| row.item.id == aid)
            .unwrap()
            .home,
        Home::Box(BoxId(1))
    );
    assert_eq!(fs::read(&source)?, original_bytes);
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    assert_eq!(probe.state.model.borrow().open_dispatches, 1);
    let result = output.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(
            &json!({"private_registration":true,"late_release_rejected":true,"blank_and_box_return_no_commit":true,
        "inside_reorder_no_ole":true,"return_to_second_dock_only_pinned":true,"source_stayed_in_owner_box":true,"source_bytes_unchanged":true,"destination_empty":true,"only_under_threshold_click_opened_once":true}),
        )?,
    )?;
    println!("{}", result.display());
    Ok(())
}

fn check() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, DockSettings};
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
    let output = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("outbound-source-{}-{stamp}", std::process::id()));
    let folder = output.join("native directory");
    fs::create_dir_all(&folder)?;
    let source = output.join("original.txt");
    let archived = output.join("saved-original.txt");
    let replacement = output.join("saved-replacement.txt");
    fs::write(&source, b"the only pressed original")?;

    let probe = Probe::new_in(&[&source, &folder], true, Some(output.join("layout.json")))?;
    probe.state.bind_transfer(probe.hwnd)?;
    let (at, destination, stable_id) = {
        let mut model = probe.state.model.borrow_mut();
        let entry = model
            .entries
            .iter()
            .find(|entry| entry.path == source)
            .unwrap();
        let id = entry.identity.clone();
        assert!(model.ids.displayed_file_key(entry).is_some());
        model.commit_organizer(Command::AddDock {
            title: "源核对".into(),
            bounds: Bounds::default(),
            settings: DockSettings::default(),
        })?;
        model.commit_organizer(Command::PinItems {
            id: BoxId(1),
            items: vec![id.clone()],
            sources: vec![],
            before: None,
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
        let center = |r: Rect| Point {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let ui = model.inspect_docks();
        let array = &ui["docks"][0]["tiles"][0]["hit"];
        let px = |i: usize| array[i].as_i64().unwrap() as i32;
        (
            center(Rect {
                left: px(0),
                top: px(1),
                right: px(2),
                bottom: px(3),
            }),
            center(model.visuals.iter().find(|v| v.item.folder).unwrap().icon),
            id,
        )
    };
    assert_eq!(
        probe
            .state
            .model
            .borrow()
            .physical_folder_hit(destination)
            .unwrap()
            .path,
        folder
    );
    let pointer = |message, point: Point, flags| unsafe {
        let l = (point.x & 0xffff) as isize | (((point.y & 0xffff) as isize) << 16);
        SendMessageW(probe.hwnd, message, Some(WPARAM(flags)), Some(LPARAM(l)));
    };
    let drop_intent = || {
        let mut old = [0u8; 256];
        unsafe {
            assert_ne!(keys::GetKeyboardState(old.as_mut_ptr()), 0);
        }
        struct KeyRestore([u8; 256]);
        impl Drop for KeyRestore {
            fn drop(&mut self) {
                unsafe {
                    keys::SetKeyboardState(self.0.as_ptr());
                }
            }
        }
        let _restore = KeyRestore(old);
        old[keys::VK_LBUTTON as usize] |= 0x80;
        unsafe {
            assert_ne!(keys::SetKeyboardState(old.as_ptr()), 0);
        }
        pointer(
            WM_MOUSEMOVE,
            destination,
            (MK_CONTROL | MK_LBUTTON).0 as usize,
        );
        pointer(WM_LBUTTONUP, destination, MK_CONTROL.0 as usize);
    };
    let press = || pointer(WM_LBUTTONDOWN, at, MK_LBUTTON.0 as usize);

    // Replace the visible native entry after WM_LBUTTONDOWN but before the
    // gesture crosses the threshold. The old inventory still has its PIDL.
    let received = Rc::new(Cell::new(false));
    press();
    fs::rename(&source, &archived)?;
    fs::write(&source, b"same name, different file")?;
    let called = received.clone();
    shell::drag_drop::with_drag_driver_for_test(
        move |_, _, _| {
            called.set(true);
            Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
        },
        drop_intent,
    );
    assert!(
        !received.get(),
        "a same-name replacement reached the outgoing Shell loop"
    );
    let before = probe.state.model.borrow().last.clone();
    assert_eq!(before["kind"], "external-drag");
    assert_eq!(before["effect"], "none");
    assert!(
        before["error"]
            .as_str()
            .is_some_and(|error| error.contains("替换"))
    );
    fs::rename(&source, &replacement)?;
    fs::rename(&archived, &source)?;

    // Then invalidate the same exact source once the Shell object is active.
    // OLE may transfer only if the production source allows final release.
    let mut cases = Vec::new();
    for replaces in [false, true] {
        press();
        let (path, aside) = (source.clone(), archived.clone());
        let queried = Rc::new(Cell::new(false));
        let checked = queried.clone();
        shell::drag_drop::with_drag_driver_for_test(
            move |_, drop_source, _| {
                unsafe {
                    drop_source.QueryContinueDrag(false, MK_LBUTTON).ok()?;
                }
                fs::rename(&path, &aside)?;
                if replaces {
                    fs::write(&path, b"changed during OLE")?;
                }
                let verdict = unsafe { drop_source.QueryContinueDrag(false, MK_CONTROL) };
                checked.set(verdict == DRAGDROP_S_CANCEL);
                Ok((verdict, DROPEFFECT_NONE))
            },
            drop_intent,
        );
        assert!(queried.get(), "source release did not cancel");
        let after = probe.state.model.borrow().last.clone();
        assert_eq!(after["effect"], "none");
        assert!(
            after["error"]
                .as_str()
                .is_some_and(|error| error.contains("未提交投放"))
        );
        cases.push(json!({"replacement":replaces,"report":after}));
        if replaces {
            fs::rename(&source, output.join("shell-time-replacement.txt"))?;
        }
        fs::rename(&archived, &source)?;
    }

    let state = probe.state.model.borrow();
    assert_eq!(state.open_dispatches, 0);
    let layout = state.organizer.as_ref().unwrap().model.snapshot();
    assert_eq!(layout.boxes[0].tiles[0].item(), Some(&stable_id));
    assert_eq!(
        layout
            .items
            .iter()
            .find(|item| item.item.id == stable_id)
            .unwrap()
            .home,
        Home::Desktop
    );
    assert_eq!(fs::read(&source)?, b"the only pressed original");
    assert_eq!(fs::read(&replacement)?, b"same name, different file");
    assert_eq!(fs::read_dir(&folder)?.count(), 0);
    let result = output.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(
            &json!({"private_hwnd":true,"before_ole":before,"final_query_cases":cases,
        "source_original_preserved":true,"destination_empty":true,"pinned_identity_and_home_unchanged":true,"open_dispatches":state.open_dispatches}),
        )?,
    )?;
    println!("{}", result.display());
    Ok(())
}

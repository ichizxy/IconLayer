#[path = "recycle_drop_check.rs"]
mod recycle_drop_check;
use super::*;
use std::cell::Cell;
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINTL},
    System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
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

#[test]
#[ignore = "private production HWND, local registered target and disposable Shell sources"]
fn organizer_outbound_members_return_to_the_same_box_and_desktop_placement() {
    std::thread::spawn(|| check_managed_return().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "private production HWND, registered local OLE return and disposable Shell sources"]
fn organizer_outbound_grid_group_keeps_its_pressed_anchor() {
    std::thread::spawn(|| check_grid_anchor_return().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_grid_anchor_return() -> Result<()> {
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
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
        .join(format!(
            "grid-placement-anchor-ole-{}-{stamp}",
            std::process::id()
        ));
    fs::create_dir_all(&out)?;
    let files = ["A.txt", "B.txt", "C.txt", "D.txt"].map(|name| out.join(name));
    for file in &files {
        fs::write(file, file.file_name().unwrap().to_string_lossy().as_bytes())?;
    }
    let gate = out.join("native folder");
    fs::create_dir(&gate)?;
    let roster = [&files[0], &files[1], &files[2], &files[3], &gate].map(PathBuf::as_path);
    let work = RECT {
        left: 0,
        top: 0,
        right: 800,
        bottom: 620,
    };
    let point = |x, y| Point { x, y };
    let cells = [
        point(100, 120),
        point(305, 300),
        point(597, 300),
        point(277, 120),
        point(20, 450), // OLE entry gate, deliberately outside C's shift chain.
    ];
    let inset = (115
        - Profile::standalone(
            Area {
                monitor: work,
                work,
            },
            144,
        )
        .icon)
        / 2;
    let probe = Probe::new_in_area(
        &roster,
        true,
        Some(out.join("layout.json")),
        (work, 144),
        |i| point(cells[i].x + inset, cells[i].y),
    )?;
    let (render_ids, stable_ids) = {
        let mut model = probe.state.model.borrow_mut();
        let mut profile = Profile::standalone(model.area, 144);
        profile.grid.step = point(115, 150);
        profile.inset.x = inset;
        profile.limits.single_click = false;
        model.text = Text::new(&profile)?;
        model.profile = profile;
        model.positions.clear();
        model.reload(&*probe.host)?;
        (
            roster.map(|path| {
                model
                    .entries
                    .iter()
                    .find(|row| row.path == path)
                    .unwrap()
                    .id
            }),
            roster.map(|path| {
                model
                    .entries
                    .iter()
                    .find(|row| row.path == path)
                    .unwrap()
                    .identity
                    .clone()
            }),
        )
    };
    probe.state.bind_transfer(probe.hwnd)?;
    let visible = |id| {
        probe
            .state
            .model
            .borrow()
            .visuals
            .iter()
            .find(|row| row.item.id == id)
            .unwrap()
            .item
    };
    assert_eq!(render_ids.map(|id| visible(id).cell), cells);
    let first = center(visible(render_ids[0]).image);
    let grab = center(visible(render_ids[1]).image);
    let gate_at = center(visible(render_ids[4]).image);
    mouse(probe.hwnd, WM_LBUTTONDOWN, first, MK_LBUTTON);
    mouse(probe.hwnd, WM_LBUTTONUP, first, MODIFIERKEYS_FLAGS(0));
    mouse(probe.hwnd, WM_LBUTTONDOWN, grab, MK_LBUTTON | MK_CONTROL);
    mouse(probe.hwnd, WM_LBUTTONUP, grab, MK_CONTROL);
    assert_eq!(
        probe.state.model.borrow().input.selected(),
        &BTreeSet::from([render_ids[0], render_ids[1]])
    );
    let registered = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let ret = screen(probe.hwnd, point(grab.x + 292, grab.y));
    let dest = POINTL { x: ret.x, y: ret.y };
    let leave = screen(probe.hwnd, point(-45, -45));
    let preview = Rc::new(RefCell::new(Value::Null));
    let observed = preview.clone();
    let state = probe.state.clone();
    let hwnd = probe.hwnd;
    let inspect = || probe.state.model.borrow().inspect();
    let revision = inspect()["organizer"]["revision"].as_u64().unwrap();
    shell::drag_drop::with_drag_driver_for_test(
        move |data, source, offered| {
            let mut effect = offered;
            unsafe {
                registered.DragEnter(
                    data,
                    MK_LBUTTON,
                    POINTL {
                        x: leave.x,
                        y: leave.y,
                    },
                    &mut effect,
                )?;
                assert_eq!(effect, DROPEFFECT_NONE);
                registered.DragLeave()?;
                effect = offered;
                registered.DragEnter(data, MK_LBUTTON, dest, &mut effect)?;
                assert_eq!(effect, DROPEFFECT_LINK);
                let mut model = state.model.borrow_mut();
                model.paint(hwnd, &*state.host)?;
                *observed.borrow_mut() = model.inspect()["drag"]["desktop_preview"].clone();
            }
            let keys = MODIFIERKEYS_FLAGS(0);
            let status = unsafe { source.QueryContinueDrag(false, keys) };
            assert_eq!(status, DRAGDROP_S_DROP);
            effect = offered;
            unsafe { registered.Drop(data, keys, dest, &mut effect)? };
            assert_eq!(effect, DROPEFFECT_LINK);
            Ok((status, effect))
        },
        || gesture(&probe, grab, gate_at, MK_CONTROL),
    );
    let preview = preview.borrow();
    // Grid origin (18,15). B projects to (248,315) and lands on C's
    // nominal (593,315); A starts one nominal column and one row before B.
    assert_eq!(preview["ghost_delta"], json!([292, 0]));
    assert_eq!(preview["guide"], json!([593, 315, 708, 465]));
    assert_eq!(
        preview["rects"],
        json!([[478, 165, 593, 315], [593, 315, 708, 465]])
    );
    assert_eq!(preview["displaced"].as_array().unwrap().len(), 1);
    assert_eq!(preview["displaced"][0]["item"], stable_ids[2].as_str());
    let after = render_ids.map(|id| visible(id).cell);
    assert_eq!(
        [after[0], after[1], after[3], after[4]],
        [point(478, 165), point(593, 315), cells[3], cells[4]]
    );
    let c = read_rect(&preview["displaced"][0]["rect"]);
    assert_eq!(after[2], point(c.left, c.top));
    assert_eq!(inspect()["organizer"]["revision"], revision + 1);
    assert_eq!(probe.state.model.borrow().open_dispatches, 0);
    probe
        .state
        .model
        .borrow_mut()
        .commit_organizer(organizer::Command::Undo)?;
    assert_eq!(render_ids.map(|id| visible(id).cell), cells);
    assert_eq!(fs::read_dir(&gate)?.count(), 0);
    for file in &files {
        assert_eq!(
            fs::read(file)?,
            file.file_name().unwrap().to_string_lossy().as_bytes()
        );
    }
    let path = out.join("result.json");
    fs::write(
        &path,
        serde_json::to_vec_pretty(&json!({
            "private_registered_target": true, "dpi": 144, "physical_mouse_delivery": false,
            "grid_step": [115, 150], "anchor": "B", "preview": *preview, "after": after.map(|p| [p.x, p.y]),
            "only_c_gave_way": true, "undo_restored_all": true, "disk_unchanged": true
        }))?,
    )?;
    println!("{}", path.display());
    Ok(())
}

fn check_managed_return() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, TileKey};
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
        .join(format!(
            "outbound-managed-return-{}-{stamp}",
            std::process::id()
        ));
    fs::create_dir_all(&out)?;
    let files = ["A.txt", "next-A.txt", "B.txt", "untouched-C.txt"].map(|name| out.join(name));
    let original = files
        .each_ref()
        .map(|path| path.file_name().unwrap().to_string_lossy().into_owned());
    for (file, text) in files.iter().zip(&original) {
        fs::write(file, text)?;
    }
    let folder = out.join("explicit native directory");
    fs::create_dir(&folder)?;
    let mut roster = files.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    roster.push(&folder);
    let store = out.join("layout.json");
    let probe = Probe::new_in(&roster, true, Some(store.clone()))?;
    probe.state.bind_transfer(probe.hwnd)?;
    let owner = BoxId(1);
    let target = BoxId(2);
    let [a, next, b, c] = {
        let mut model = probe.state.model.borrow_mut();
        let identities = files.each_ref().map(|path| {
            model
                .entries
                .iter()
                .find(|entry| entry.path == *path)
                .unwrap()
                .identity
                .clone()
        });
        for (x, name) in [(130, "Source"), (430, "Target")] {
            model.commit_organizer(Command::AddBox {
                title: name.into(),
                bounds: Bounds {
                    x,
                    y: 75,
                    width: 245,
                    height: 220,
                },
            })?;
        }
        for (item, id) in [
            (&identities[0], owner),
            (&identities[1], owner),
            (&identities[2], target),
        ] {
            model.commit_organizer(Command::Place {
                item: item.clone(),
                home: Home::Box(id),
            })?;
        }
        model.paint(probe.hwnd, &*probe.host)?;
        identities
    };
    // WindowFromPoint cannot reliably resolve a separate receiver on an
    // inactive desktop. Arm native drag via the visible native folder;
    // only its loop/return motion is driven, not the production targets.
    let folder_at = center(
        probe
            .state
            .model
            .borrow()
            .visuals
            .iter()
            .find(|visual| visual.item.folder)
            .unwrap()
            .icon,
    );
    assert_eq!(
        probe
            .state
            .model
            .borrow()
            .shell_item_hit(folder_at)
            .unwrap()
            .path,
        folder
    );
    let snapshot = || {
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
    let item = |id: &organizer::ItemId| {
        let model = probe.state.model.borrow();
        let entry = model.entries.iter().find(|e| e.identity == *id).unwrap();
        model
            .visuals
            .iter()
            .find(|v| v.item.id == entry.id)
            .unwrap()
            .item
    };
    let box_left = || {
        let item = item(&b);
        Point {
            x: item.cell.x + 12,
            y: item.image.top + 16,
        }
    };
    let initial_c = item(&c).cell;
    let initial_a = item(&a).cell;
    let native = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let run = |from: Point,
               to: Point,
               expected: DROPEFFECT,
               replacement: Option<PathBuf>|
     -> Result<Value> {
        let receiver = native.clone();
        let hovered = Rc::new(RefCell::new(Value::Null));
        let observed = hovered.clone();
        let state = probe.state.clone();
        let hwnd = probe.hwnd;
        let at = screen(hwnd, to);
        let dest = POINTL { x: at.x, y: at.y };
        let left = screen(hwnd, Point { x: -45, y: -45 });
        shell::drag_drop::with_drag_driver_for_test(
            move |data, drop_source, offered| {
                let no_keys = MODIFIERKEYS_FLAGS(0);
                let mut effect = offered;
                unsafe {
                    receiver.DragEnter(
                        data,
                        MK_LBUTTON,
                        POINTL {
                            x: left.x,
                            y: left.y,
                        },
                        &mut effect,
                    )?;
                }
                assert_eq!(effect, DROPEFFECT_NONE);
                unsafe {
                    receiver.DragLeave()?;
                }
                effect = offered;
                unsafe {
                    receiver.DragEnter(data, MK_LBUTTON, dest, &mut effect)?;
                }
                assert_eq!(effect, expected);
                {
                    let mut model = state.model.borrow_mut();
                    model.paint(hwnd, &*state.host)?;
                    let inspected = model.inspect();
                    if let Some(r) = inspected["drag"]["box_insertion"]["rect"].as_array() {
                        let frame = read_rect(&json!(r));
                        assert!(
                            model
                                .render
                                .presented_rgba(frame)?
                                .chunks_exact(4)
                                .any(|rgba| rgba == [112, 190, 255, 255])
                        );
                    }
                    *observed.borrow_mut() = inspected["drag"].clone();
                }
                let status = unsafe { drop_source.QueryContinueDrag(false, no_keys) };
                assert_eq!(status, DRAGDROP_S_DROP);
                let stale = replacement.is_some();
                if let Some(path) = replacement {
                    fs::rename(&path, path.with_extension("original"))?;
                    fs::write(&path, b"new same-name fixture, not the dragged object")?;
                }
                effect = offered;
                unsafe {
                    receiver.Drop(data, no_keys, dest, &mut effect)?;
                }
                assert_eq!(effect, if stale { DROPEFFECT_NONE } else { expected });
                Ok((status, effect))
            },
            || gesture(&probe, from, folder_at, MK_CONTROL),
        );
        let measured = hovered.borrow().clone();
        assert!(
            !measured.is_null(),
            "no production outgoing drag reached the target: {:?}",
            probe.state.model.borrow().last
        );
        Ok(measured)
    };
    let before = snapshot();
    let boxed = run(center(item(&a).image), box_left(), DROPEFFECT_LINK, None)?;
    assert_eq!(boxed["box_insertion"]["before"]["item"], b.as_str());
    let after = snapshot();
    assert_eq!(after.revision, before.revision + 1);
    assert_eq!(after.boxes[0].members, std::slice::from_ref(&next));
    assert_eq!(after.boxes[1].members, [a.clone(), b.clone()]);
    assert_eq!(item(&next).cell, initial_a);
    assert_eq!(item(&c).cell, initial_c);

    let opened = item(&a);
    let origin = center(opened.image);
    let wanted = Point { x: 616, y: 368 };
    let loose_at = Point {
        x: origin.x + wanted.x - opened.cell.x,
        y: origin.y + wanted.y - opened.cell.y,
    };
    let desktop = run(origin, loose_at, DROPEFFECT_LINK, None)?;
    let footprint = read_rect(&desktop["desktop_preview"]["rects"][0]);
    assert_eq!(
        Point {
            x: footprint.left,
            y: footprint.top
        },
        wanted
    );
    assert_eq!(item(&a).cell, wanted);
    assert_eq!(item(&c).cell, initial_c);

    let now = snapshot();
    let occupied = run(
        center(item(&a).image),
        center(item(&c).image),
        DROPEFFECT_LINK,
        None,
    )?;
    assert_eq!(
        occupied["desktop_preview"]["displaced"][0]["item"],
        c.as_str()
    );
    assert_eq!(item(&a).cell, initial_c);
    assert_ne!(item(&c).cell, initial_c);
    assert_eq!(snapshot().revision, now.revision + 1);
    probe
        .state
        .model
        .borrow_mut()
        .commit_organizer(Command::Undo)?;
    assert_eq!(snapshot().items, now.items);
    assert_eq!(item(&c).cell, initial_c);

    let ref_icon = {
        let mut model = probe.state.model.borrow_mut();
        model.commit_organizer(Command::PinItems {
            id: owner,
            items: vec![a.clone()],
            sources: Vec::new(),
            before: None,
        })?;
        center(
            model.geometry.panels[0].decorations[0]
                .visual
                .as_ref()
                .unwrap()
                .icon,
        )
    };
    let reference = run(ref_icon, box_left(), DROPEFFECT_LINK, None)?;
    assert_eq!(reference["reference"], true);
    let after = snapshot();
    assert!(
        after.boxes[0]
            .tiles
            .iter()
            .all(|tile| tile.item() != Some(&a))
    );
    assert_eq!(
        after.boxes[1].tiles[0].key(),
        TileKey::Item { item: a.clone() }
    );
    assert_eq!(after.boxes[1].members, std::slice::from_ref(&b));
    assert_eq!(
        after
            .items
            .iter()
            .find(|row| row.item.id == a)
            .unwrap()
            .home,
        Home::Desktop
    );
    assert_eq!(item(&a).cell, wanted);
    assert_eq!(probe.state.model.borrow().open_dispatches, 0);
    for (file, text) in files.iter().zip(&original) {
        assert_eq!(fs::read_to_string(file)?, *text);
    }
    assert_eq!(fs::read_dir(&folder)?.count(), 0);

    let previous = fs::read(&store)?;
    run(
        center(item(&a).image),
        box_left(),
        DROPEFFECT_LINK,
        Some(files[0].clone()),
    )?;
    assert_eq!(fs::read(&store)?, previous);
    assert_eq!(snapshot(), after);
    assert_eq!(
        fs::read_to_string(&files[0])?,
        "new same-name fixture, not the dragged object"
    );
    assert_eq!(
        fs::read_to_string(files[0].with_extension("original"))?,
        original[0]
    );
    let record = out.join("result.json");
    fs::write(
        &record,
        serde_json::to_vec_pretty(&json!({
            "private_registered_target":true,"ole_leave_and_return_driven":true,
            "native_source_started_through_explicit_directory_gate":true,"physical_mouse_delivery":false,"actual_marker_pixels":true,
            "box_insertion":boxed,"desktop_placement":desktop,"occupied_grid":occupied,"moved_reference":reference,
            "loose_c_preserved":true,"exact_replacement_after_source_release_rejected":true,
            "disk_unchanged_by_drop":true,"open_dispatches":0,
        }))?,
    )?;
    println!("{}", record.display());
    Ok(())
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

pub(super) fn gesture(probe: &Probe, from: Point, to: Point, mods: MODIFIERKEYS_FLAGS) {
    mouse(probe.hwnd, WM_LBUTTONDOWN, from, MK_LBUTTON);
    move_and_release(probe, to, mods);
}

fn move_and_release(probe: &Probe, to: Point, mods: MODIFIERKEYS_FLAGS) {
    with_left_held(|| {
        mouse(probe.hwnd, WM_MOUSEMOVE, to, mods | MK_LBUTTON);
        mouse(probe.hwnd, WM_LBUTTONUP, to, mods);
    });
}

fn with_left_held(run: impl FnOnce()) { with_button_held(keys::VK_LBUTTON, run) }

pub(super) fn right_gesture(probe: &Probe, from: Point, to: Point) {
    use windows::Win32::System::SystemServices::MK_RBUTTON;
    with_button_held(keys::VK_RBUTTON, || {
        mouse(probe.hwnd, WM_RBUTTONDOWN, from, MK_RBUTTON);
        mouse(probe.hwnd, WM_MOUSEMOVE, to, MK_RBUTTON);
        mouse(probe.hwnd, WM_RBUTTONUP, to, MODIFIERKEYS_FLAGS(0));
    });
}
fn with_button_held(button: u16, run: impl FnOnce()) {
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
    old[button as usize] |= 0x80;
    unsafe {
        assert_ne!(keys::SetKeyboardState(old.as_ptr()), 0);
    }
    run();
}

#[test]
#[ignore = "uses only private-window NTFS junction and Shell drop fixtures"]
fn organizer_outbound_junction_binds_the_entry_at_press_and_release() {
    std::thread::spawn(|| check_junction().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "two real owned layer HWNDs on a private desktop; resolved cursor HWND supplied by the fixture"]
fn organizer_outbound_cannot_release_on_another_owned_layer() {
    std::thread::spawn(|| check_sibling().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_sibling() -> Result<()> {
    use crate::window::transfer::allow_outbound_release;
    use shell::drag_drop::{
        Destination, DisplayedSource, EntryWitness, PressWitness, Registration, resolve,
        start_drag, with_drag_driver_for_test,
    };
    let _private = IsolatedDesktop::enter()?;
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
        .join(format!("outbound-sibling-{}-{stamp}", std::process::id()));
    let dest = output.join("external-directory");
    fs::create_dir_all(&dest)?;
    let source = output.join("source.txt");
    fs::write(&source, b"external destination witness")?;
    let item = DisplayedSource::new(
        resolve(&source)?,
        source.clone(),
        Some(PressWitness::Entry(EntryWitness::read(&source)?)),
    )?;
    attached::with_owned_layer_fixtures(|[main, sibling]| {
        let outside = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                100,
                100,
                80,
                80,
                None,
                None,
                None,
                None,
            )?
        };
        struct OwnWindow(HWND);
        impl Drop for OwnWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _outside = OwnWindow(outside);
        let outgoing = Registration::new(main, |_| None, |_, _| Ok(false), |_| {})?;
        let resolved = resolve(&dest)?;
        let native = shell::drag_drop::NativeTarget::bind(outside, &resolved)?;
        let incoming = Registration::new(
            outside,
            move |_| Some(Destination::Native(native.clone())),
            |_, _| Ok(false),
            |_| {},
        )?;
        assert!(allow_outbound_release(main, main));
        assert!(!allow_outbound_release(main, sibling));
        assert!(allow_outbound_release(main, outside));
        let receiver = Rc::new(Cell::new(outside));
        for return_to_sibling in [true, false] {
            receiver.set(outside);
            let target = incoming.registered_target_for_test();
            let during = receiver.clone();
            let release = receiver.clone();
            let effect = with_drag_driver_for_test(
                move |data, drop_source, allowed| {
                    let at = POINTL { x: 115, y: 115 };
                    let mut hover = allowed;
                    unsafe {
                        target.DragEnter(data, MK_LBUTTON | MK_CONTROL, at, &mut hover)?;
                    }
                    if hover != DROPEFFECT_COPY {
                        return Err("real external directory did not negotiate Copy".into());
                    }
                    if return_to_sibling {
                        unsafe {
                            target.DragLeave()?;
                        }
                        during.set(sibling);
                    }
                    let status = unsafe { drop_source.QueryContinueDrag(false, MK_CONTROL) };
                    let expected = if return_to_sibling {
                        DRAGDROP_S_CANCEL
                    } else {
                        DRAGDROP_S_DROP
                    };
                    if status != expected {
                        return Err(format!("unexpected IDropSource release: {status:?}").into());
                    }
                    let mut immediate = DROPEFFECT_NONE;
                    if status == DRAGDROP_S_DROP {
                        immediate = allowed;
                        unsafe {
                            target.Drop(data, MK_CONTROL, at, &mut immediate)?;
                        }
                    }
                    Ok((status, immediate))
                },
                || {
                    start_drag(&outgoing.lease(), std::slice::from_ref(&item), move || {
                        allow_outbound_release(main, release.get())
                    })
                },
            )?;
            if return_to_sibling {
                assert_eq!(effect, DROPEFFECT_NONE);
                assert_eq!(fs::read_dir(&dest)?.count(), 0);
            } else {
                assert_eq!(effect, DROPEFFECT_COPY);
                assert_eq!(fs::read(dest.join("source.txt"))?, fs::read(&source)?);
            }
        }
        Ok(())
    })?;
    assert_eq!(fs::read(&source)?, b"external destination witness");
    let result = output.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(
            &json!({"private_desktop":true,"two_actual_owned_layer_hwnds":true,
        "cursor_hwnd_supplied_by_fixture":true,"source_released_to_sibling_before_drop_cancelled":true,"actual_unrelated_window_directory_copy":true,"origin_is_not_filtered":true}),
        )?,
    )?;
    println!("{}", result.display());
    Ok(())
}

fn junction_at(link: &Path, target: &Path) -> Result<()> {
    use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::{
        Foundation::{GENERIC_WRITE, HANDLE},
        Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
        System::{
            IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT,
            SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
        },
    };
    fs::create_dir(link)?; // The mount point is a new empty directory we own.
    let file = fs::OpenOptions::new()
        .access_mode(GENERIC_WRITE.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(link)?;
    let print: Vec<_> = target.as_os_str().encode_wide().collect();
    let substitute: Vec<_> = r"\??\"
        .encode_utf16()
        .chain(print.iter().copied())
        .collect();
    let substitute_len = u16::try_from(substitute.len() * 2)?;
    let print_len = u16::try_from(print.len() * 2)?;
    let mut body = Vec::new();
    for unit in [0, substitute_len, substitute_len + 2, print_len]
        .into_iter()
        .chain(substitute)
        .chain([0])
        .chain(print)
        .chain([0])
    {
        body.extend(unit.to_le_bytes());
    }
    let mut buffer = Vec::new();
    buffer.extend(IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend(u16::try_from(body.len())?.to_le_bytes());
    buffer.extend([0, 0]);
    buffer.extend(body);
    let mut bytes = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_REPARSE_POINT,
            Some(buffer.as_ptr().cast()),
            buffer.len() as u32,
            None,
            0,
            Some(&mut bytes),
            None,
        )?;
    }
    Ok(())
}

fn check_junction() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, DockSettings};
    use shell::drag_drop::{DisplayedSource, EntryWitness, resolve, with_drag_driver_for_test};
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
        .join(format!("outbound-junction-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&output)?;
    let root = std::env::temp_dir().join(format!(
        "DesktopDrawing.OutboundJunction.{}.{stamp}",
        std::process::id()
    ));
    fs::create_dir(&root)?;
    let a = root.join("original-target");
    let b = root.join("replacement-target");
    let positive = root.join("accepted-destination");
    let rejected = root.join("rejected-destination");
    for path in [&a, &b, &positive, &rejected] {
        fs::create_dir_all(path)?;
    }
    fs::write(a.join("original.txt"), b"original target witness")?;
    fs::write(b.join("replacement.txt"), b"replacement target witness")?;
    let link = root.join("A-junction");
    let aside = root.join("saved-original-junction");
    junction_at(&link, &a)?;
    assert!(
        crate::host::observe_file(&link).is_none(),
        "Organizer must still reject reparse witnesses"
    );
    let original = EntryWitness::read(&link)?;
    assert!(
        original != EntryWitness::read(&a)?,
        "outbound witness must identify the junction itself"
    );
    assert!(DisplayedSource::new(resolve(&link)?, link.clone(), None).is_err());
    let plain = root.join("B-ordinary.txt");
    fs::write(&plain, b"unchanged selected peer")?;
    let store = output.join("layout.json");
    let probe = Probe::new_in(
        &[&link, &plain, &positive, &rejected],
        true,
        Some(store.clone()),
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let (pin, native_link, native_plain, positive_at, rejected_at) = {
        let mut model = probe.state.model.borrow_mut();
        let id_for = |path: &Path| {
            model
                .entries
                .iter()
                .find(|e| e.path == path)
                .map(|e| (e.id, e.identity.clone()))
                .unwrap()
        };
        let (link_render, item) = id_for(&link);
        let plain_id = id_for(&plain).0;
        let positive_id = id_for(&positive).0;
        let rejected_id = id_for(&rejected).0;
        model.commit_organizer(Command::AddBox {
            title: "Owner".into(),
            bounds: Bounds {
                x: 315,
                y: 75,
                width: 290,
                height: 225,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: item.clone(),
            home: Home::Box(BoxId(1)),
        })?;
        model.commit_organizer(Command::AddDock {
            title: "Pins".into(),
            bounds: Bounds::default(),
            settings: DockSettings::default(),
        })?;
        model.commit_organizer(Command::PinItems {
            id: BoxId(2),
            items: vec![item],
            sources: vec![],
            before: None,
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
        let visual = |id| center(model.visuals.iter().find(|v| v.item.id == id).unwrap().icon);
        (
            center(read_rect(
                &model.inspect_docks()["docks"][0]["tiles"][0]["hit"],
            )),
            visual(link_render),
            visual(plain_id),
            visual(positive_id),
            visual(rejected_id),
        )
    };
    let layout_bytes = fs::read(&store)?;
    let original_files = fs::read(&plain)?;
    let target = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let to_screen = |point| {
        let point = screen(probe.hwnd, point);
        POINTL {
            x: point.x,
            y: point.y,
        }
    };
    let pos = to_screen(positive_at);
    let destination = target.clone();
    let mods = MK_CONTROL | MK_SHIFT;
    with_drag_driver_for_test(
        move |data, source, allowed| {
            let mut hover = allowed;
            unsafe {
                destination.DragEnter(data, mods | MK_LBUTTON, pos, &mut hover)?;
            }
            let release = unsafe { source.QueryContinueDrag(false, mods) };
            if hover != DROPEFFECT_LINK || release != DRAGDROP_S_DROP {
                return Err("unchanged reparse entry did not negotiate a native link".into());
            }
            let mut result = allowed;
            unsafe {
                destination.Drop(data, mods, pos, &mut result)?;
            }
            Ok((release, result))
        },
        || gesture(&probe, pin, positive_at, mods),
    );
    assert_eq!(probe.state.model.borrow().last["effect"], "link");
    let created = fs::read_dir(&positive)?
        .next()
        .ok_or("No native shortcut")??
        .path();
    let mut raw = [0u16; 1024];
    unsafe {
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let persist: IPersistFile = shortcut.cast()?;
        persist.Load(
            PCWSTR(shell::wide(&created).as_ptr()),
            windows::Win32::System::Com::STGM_READ,
        )?;
        shortcut.GetPath(&mut raw, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let resolved = PathBuf::from(OsString::from_wide(
        &raw[..raw.iter().position(|&word| word == 0).unwrap()],
    ));
    assert_eq!(resolved, link);

    // Replace exactly the pressed junction name before entering OLE.
    mouse(probe.hwnd, WM_LBUTTONDOWN, pin, MK_LBUTTON);
    fs::rename(&link, &aside)?;
    junction_at(&link, &b)?;
    let reached = Rc::new(Cell::new(false));
    let called = reached.clone();
    with_drag_driver_for_test(
        move |_, _, _| {
            called.set(true);
            Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
        },
        || move_and_release(&probe, rejected_at, MK_CONTROL),
    );
    assert!(!reached.get());
    let before = probe.state.model.borrow().last.clone();
    assert!(before["error"].as_str().is_some_and(|e| e.contains("替换")));
    assert!(EntryWitness::read(&link)? != original);
    fs::remove_dir(&link)?; // this removes just the owned junction entry
    fs::rename(&aside, &link)?;
    assert!(EntryWitness::read(&link)? == original);

    // A mixed real selection is atomic: one replaced junction at OLE final
    // release refuses both the junction and the unchanged ordinary peer.
    for (p, flags) in [
        (native_plain, MODIFIERKEYS_FLAGS(0)),
        (native_link, MK_CONTROL),
    ] {
        mouse(probe.hwnd, WM_LBUTTONDOWN, p, flags | MK_LBUTTON);
        mouse(probe.hwnd, WM_LBUTTONUP, p, flags);
    }
    assert_eq!(probe.state.model.borrow().input.selected().len(), 2);
    let loc = link.clone();
    let moved = aside.clone();
    let alternate = b.clone();
    let pos = to_screen(rejected_at);
    let checked = Rc::new(Cell::new(false));
    let seen = checked.clone();
    with_drag_driver_for_test(
        move |data, source, allowed| {
            let mut hover = allowed;
            unsafe {
                target.DragEnter(data, MK_LBUTTON | MK_CONTROL, pos, &mut hover)?;
            }
            if hover != DROPEFFECT_COPY {
                return Err("mixed group did not reach the native directory target".into());
            }
            fs::rename(&loc, &moved)?;
            junction_at(&loc, &alternate)?;
            let release = unsafe { source.QueryContinueDrag(false, MK_CONTROL) };
            unsafe {
                target.DragLeave()?;
            }
            seen.set(release == DRAGDROP_S_CANCEL);
            Ok((release, DROPEFFECT_NONE))
        },
        || gesture(&probe, native_link, rejected_at, MK_CONTROL),
    );
    assert!(
        checked.get(),
        "the mixed gesture must be cancelled by IDropSource"
    );
    let after = probe.state.model.borrow().last.clone();
    assert!(
        after["error"]
            .as_str()
            .is_some_and(|e| e.contains("未提交投放"))
    );
    assert_eq!(fs::read(&plain)?, original_files);
    assert_eq!(
        fs::read(a.join("original.txt"))?,
        b"original target witness"
    );
    assert_eq!(
        fs::read(b.join("replacement.txt"))?,
        b"replacement target witness"
    );
    for folder in [&a, &b, &positive] {
        assert_eq!(fs::read_dir(folder)?.count(), 1);
    }
    assert_eq!(fs::read_dir(&rejected)?.count(), 0);
    assert_eq!(fs::read(&store)?, layout_bytes);
    assert_eq!(probe.state.model.borrow().open_dispatches, 0);
    fs::remove_dir(&link)?;
    fs::remove_dir(&aside)?;
    let result = output.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(
            &json!({"activation":"private WndProc","native_shortcut":created,"shortcut_names_original_junction":resolved,
        "same_name_replacement_before_ole":before,"mixed_group_replacement_before_final_release":after,"targets_and_home_preserved":true,"rejected_destination_empty":true}),
        )?,
    )?;
    println!("{}", result.display());
    Ok(())
}

pub(super) fn center(r: Rect) -> Point {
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
        assert_eq!(model.shell_item_hit(folder_at).unwrap().path, folder);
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
    // Final keys win even with no intervening DragOver. Move the fixture
    // back before testing its independent organizer-only destinations.
    assert_eq!(return_from_ole(folder_at, DROPEFFECT_COPY), "move");
    let moved = folder.join(source.file_name().unwrap());
    assert!(!source.exists());
    assert_eq!(fs::read(&moved)?, original_bytes);
    fs::rename(moved, &source)?;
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
            &json!({"private_registration":true,"late_release_default_move":true,"blank_and_box_return_no_commit":true,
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
            .shell_item_hit(destination)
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

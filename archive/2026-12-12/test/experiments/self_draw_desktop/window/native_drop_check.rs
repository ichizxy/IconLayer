use super::outbound_identity_check::{center, gesture};
use super::*;
use shell::drag_drop;
use windows::Win32::{
    Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, POINTL},
    System::SystemServices::{MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
};

#[test]
#[ignore = "private desktop: exercises installed Windows drop handlers with disposable files"]
fn plain_gesture_uses_the_displayed_shell_target() {
    std::thread::spawn(|| check().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

// A private timer observes a real Shell drop menu and dismisses only that
// menu on this inactive desktop. No global mouse or keyboard events.
thread_local! { static DROP_MENU: Cell<bool> = const { Cell::new(false) }; }
unsafe extern "system" fn cancel_drop_menu(_: HWND, _:u32, _:usize, _:u32) {
    unsafe {
        let mut info = GUITHREADINFO { cbSize:size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_ok() && !info.hwndMenuOwner.is_invalid() {
            DROP_MENU.set(true);
            let _ = EndMenu();
        }
    }
}

fn right_drag_check(probe: &Probe, from: Point, to: Point) -> Result<()> {
    use windows::Win32::{Foundation::S_OK, System::SystemServices::MK_RBUTTON};
    let receiver = probe.state.transfer.borrow().as_ref().unwrap().registered_target_for_test();
    let at = screen(probe.hwnd, to);
    let at = POINTL{x:at.x,y:at.y};
    let seen = Rc::new(Cell::new(false));
    let seen2 = seen.clone();
    // Only the modal OLE loop is driven; the WndProc, press witness, native
    // data object, right-button source and registered Shell target are real.
    drag_drop::with_drag_driver_for_test(move |data,source,offer| unsafe {
        assert_eq!(source.QueryContinueDrag(false,MK_RBUTTON),S_OK);
        assert_eq!(source.QueryContinueDrag(true,MK_RBUTTON),DRAGDROP_S_CANCEL);
        let mut effect=offer;
        receiver.DragEnter(data,MK_RBUTTON,at,&mut effect)?;
        assert_ne!(effect,DROPEFFECT_NONE);
        effect=offer;
        let timer=SetTimer(None,0,20,Some(cancel_drop_menu));
        assert_ne!(timer,0);
        let result=receiver.Drop(data,MODIFIERKEYS_FLAGS(0),at,&mut effect);
        let _ = KillTimer(None,timer);
        result?;
        assert_eq!(effect,DROPEFFECT_NONE);
        seen2.set(true);
        Ok((DRAGDROP_S_CANCEL,DROPEFFECT_NONE))
    }, || super::outbound_identity_check::right_gesture(probe,from,to));
    assert!(seen.get() && DROP_MENU.replace(false),"right drag must reach and cancel the Shell drop menu");
    Ok(())
}

fn check() -> Result<()> {
    let _desktop = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("native-drop-{nonce}"));
    let folder = out.join("folder");
    fs::create_dir_all(&folder)?;
    let input = out.join("sample input.txt");
    let plain = out.join("ordinary.no_drop_fixture");
    fs::write(&input, b"drop fixture")?;
    fs::write(&plain, b"ordinary data")?;
    let folder_link = out.join("folder shortcut.lnk");
    shortcut(&folder_link, &folder, None)?;
    let (program, marker) = build_receiver(&out)?;
    let program_link = out.join("program shortcut.lnk");
    shortcut(&program_link, &program, None)?;
    let store = out.join("layout.json");
    let probe = Probe::new_in_at(
        &[
            &input,
            &folder,
            &folder_link,
            &program,
            &program_link,
            &plain,
        ],
        true,
        Some(store.clone()),
        |i| Point {
            x: 68 + (i / 3) as i32 * 180,
            y: 50 + (i % 3) as i32 * 125,
        },
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let icon = |path: &Path| {
        let m = probe.state.model.borrow();
        let id = m.entries.iter().find(|e| e.path == path).unwrap().id;
        center(m.visuals.iter().find(|v| v.item.id == id).unwrap().icon)
    };
    let unchanged_layout = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    right_drag_check(&probe, icon(&input), icon(&folder))?;
    assert!(input.is_file() && fs::read_dir(&folder)?.next().is_none());
    for destination in [&folder, &folder_link, &program, &program_link] {
        let file_target = destination == &folder || destination == &folder_link;
        let result = drive(&probe, icon(&input), icon(destination), &out, file_target)?;
        if file_target {
            let moved = folder.join(input.file_name().unwrap());
            wait_for(|| moved.is_file() && !input.exists());
            assert_eq!(fs::read(&moved)?, b"drop fixture");
            assert!(!input.exists(), "source not moved via {destination:?}");
            fs::rename(moved, &input)?;
            assert_eq!(result["effect"], "move");
        } else {
            wait_for(|| marker.exists());
            assert_eq!(
                PathBuf::from(fs::read_to_string(&marker)?),
                input,
                "test program must receive the exact dropped path via {destination:?}"
            );
            fs::remove_file(&marker)?;
            assert_eq!(fs::read(&input)?, b"drop fixture");
        }
        assert_eq!(
            probe
                .state
                .model
                .borrow()
                .organizer
                .as_ref()
                .unwrap()
                .model
                .snapshot(),
            unchanged_layout
        );
    }
    // Unknown data and the dragged folder itself remain organizer placement;
    // neither may start OLE just because SFGAO_DROPTARGET is set.
    for (from, to) in [
        (
            icon(&folder),
            Point {
                x: icon(&folder).x + 10,
                ..icon(&folder)
            },
        ),
        (icon(&input), icon(&plain)),
    ] {
        let ran = Rc::new(Cell::new(false));
        let called = ran.clone();
        drag_drop::with_drag_driver_for_test(
            move |_, _, _| {
                called.set(true);
                Ok((DRAGDROP_S_CANCEL, DROPEFFECT_NONE))
            },
            || gesture(&probe, from, to, MODIFIERKEYS_FLAGS(0)),
        );
        assert!(!ran.get(), "ordinary placement unexpectedly entered OLE");
    }
    assert_eq!(fs::read(&plain)?, b"ordinary data");
    assert!(fs::read_dir(&folder)?.next().is_none());
    println!(
        "Verified native folder, folder link, program, program link, ordinary data and self; {}",
        out.display()
    );
    drop(probe); // The fixture registers one window class per process.
    namespace_targets(&out, &input, &plain)?;
    // Use a second local temporary volume only when one is available.
    let other = crate::desktop::known_folder_path(&FOLDERID_LocalAppData)?.join("Temp");
    if other.is_dir() && other.components().next() != out.components().next() {
        let target = other.join(format!("desktop-drawing-drop-{nonce}"));
        fs::create_dir(&target)?;
        let probe = Probe::new_in(&[&input, &target], true, Some(out.join("cross.json")))?;
        probe.state.bind_transfer(probe.hwnd)?;
        let positions: Vec<_> = probe
            .state
            .model
            .borrow()
            .visuals
            .iter()
            .map(|v| center(v.icon))
            .collect();
        let result = drive(&probe, positions[0], positions[1], &out, false)?;
        let copy = target.join(input.file_name().unwrap());
        wait_for(|| copy.is_file());
        assert_eq!(fs::read(&copy)?, fs::read(&input)?);
        assert_eq!(result["effect"], "copy");
        fs::remove_file(&copy)?;
        fs::remove_dir(&target)?;
        println!(
            "Verified cross-volume default COPY: {} -> {}",
            out.display(),
            other.display()
        );
    }
    Ok(())
}

fn wait_for(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(6);
    while !done() && Instant::now() < until {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drive(probe: &Probe, from: Point, to: Point, out: &Path, expect_move: bool) -> Result<Value> {
    let receiver = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let at = screen(probe.hwnd, to);
    let dest = POINTL { x: at.x, y: at.y };
    let seen = Rc::new(Cell::new(false));
    let called = seen.clone();
    let state = probe.state.clone();
    let hwnd = probe.hwnd;
    let frame = out.join("native-folder-hover.bmp");
    drag_drop::with_drag_driver_for_test(
        move |data, source, offer| {
            let mut effect = offer;
            unsafe {
                receiver.DragEnter(data, MK_LBUTTON, dest, &mut effect)?;
            }
            assert_ne!(
                effect, DROPEFFECT_NONE,
                "handler refused the disposable file"
            );
            if expect_move {
                assert_eq!(effect, DROPEFFECT_MOVE);
                let mut m = state.model.borrow_mut();
                assert!(m.ole_placement.is_none());
                assert!(m.ole_feedback.is_some_and(|hover| hover.physical));
                m.paint(hwnd, &*state.host)?;
                let r = Rect {
                    left: 0,
                    top: 0,
                    right: 800,
                    bottom: 520,
                };
                write_bitmap(&frame, r, &m.render.presented_icon(r))?;
            }
            let keys = MODIFIERKEYS_FLAGS(0);
            let status = unsafe { source.QueryContinueDrag(false, keys) };
            assert_eq!(status, DRAGDROP_S_DROP);
            effect = offer;
            unsafe {
                receiver.Drop(data, keys, dest, &mut effect)?;
            }
            called.set(true);
            Ok((status, effect))
        },
        || gesture(probe, from, to, MODIFIERKEYS_FLAGS(0)),
    );
    assert!(
        seen.get(),
        "no plain drag: {:?}",
        probe.state.model.borrow().last
    );
    Ok(probe.state.model.borrow().last.clone())
}

fn build_receiver(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let code = root.join("receiver.rs");
    let exe = root.join("test receiver.exe");
    fs::write(
        &code,
        r#"#![windows_subsystem="windows"]
fn main() {
    let exe = std::env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    let file = std::env::args_os().nth(1).map(std::path::PathBuf::from).unwrap();
    if file == root.join("sample input.txt") {
        std::fs::write(root.join("received.txt"), file.to_string_lossy().as_bytes()).unwrap();
    }
}"#,
    )?;
    let output =
        std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg(&code)
            .arg("-o")
            .arg(&exe)
            .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok((exe, root.join("received.txt")))
}

// Compare actual hover responses for namespace targets without invoking them.
fn namespace_targets(out: &Path, input: &Path, plain: &Path) -> Result<()> {
    let computer = Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
    let panel = Path::new("::{26EE0668-A00A-44D7-9371-BEB064C98683}");
    let file_link = out.join("document shortcut.lnk");
    shortcut(&file_link, plain, None)?;
    let bin_link = out.join("Recycle Bin shortcut.lnk");
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let pidl = Pidl(SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None)?);
        link.SetIDList(pidl.0)?;
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(shell::wide(&bin_link).as_ptr()), true)?;
    }
    let probe = Probe::new_in_at(
        &[input, computer, panel, &file_link, &bin_link],
        true,
        Some(out.join("namespace-layout.json")),
        |i| Point {
            x: 65 + 120 * i as i32,
            y: 70,
        },
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let data = drag_drop::explorer_file_data_for_test(probe.hwnd, input)?;
    let full = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    let reg = probe.state.transfer.borrow();
    let registration = reg.as_ref().unwrap();
    let registered = registration.registered_target_for_test();
    for path in [computer, panel, file_link.as_path(), bin_link.as_path()] {
        let model = probe.state.model.borrow();
        let id = model
            .entries
            .iter()
            .find(|row| row.path == path)
            .unwrap()
            .id;
        let point = center(model.visuals.iter().find(|v| v.item.id == id).unwrap().icon);
        let at = screen(probe.hwnd, point);
        let at = POINTL { x: at.x, y: at.y };
        drop(model);
        let item = probe.host.transfer_item(path)?;
        let raw: windows::core::Result<IDropTarget> =
            unsafe { item.BindToHandler(None, &BHID_SFUIObject) };
        let mut expected = DROPEFFECT_NONE;
        if let Ok(raw) = raw {
            expected = full;
            unsafe {
                if raw.DragEnter(&data, MK_LBUTTON, at, &mut expected).is_ok() {
                    let _ = raw.DragLeave();
                } else {
                    expected = DROPEFFECT_NONE;
                }
            }
        }
        if path == file_link {
            assert!(
                probe.state.native_target(probe.hwnd, path).is_none(),
                "a shortcut to an ordinary document must remain a placement target"
            );
        }
        if path == bin_link {
            let mut effect = full;
            unsafe {
                registered.DragEnter(&data, MK_LBUTTON, at, &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_MOVE);
            effect = full;
            unsafe {
                registered.DragOver(MK_LBUTTON | MK_SHIFT, at, &mut effect)?;
                registered.DragLeave()?;
            }
            assert_eq!(
                effect, DROPEFFECT_NONE,
                "shortcut to bin must not allow permanent deletion"
            );
        } else {
            drag_drop::with_local_payload_for_test(
                &registration.lease(),
                &[probe.host.transfer_item(input)?],
                |data, allowed| {
                    let mut effect = allowed;
                    unsafe {
                        registered.DragEnter(data, MK_LBUTTON, at, &mut effect)?;
                        registered.DragLeave()?;
                    }
                    assert_eq!(
                        effect, expected,
                        "expected the Shell's hover decision for {path:?}"
                    );
                    Ok(())
                },
            )?;
        }
        println!(
            "Native hover {}: {}",
            path.file_name().unwrap().to_string_lossy(),
            expected.0
        );
    }
    assert_eq!(fs::read(input)?, b"drop fixture");
    Ok(())
}

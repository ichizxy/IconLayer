//! Native item-menu deletion through the production WndProc and LiveHost.
//! The fixture deliberately has no real Explorer desktop enumeration.
use super::*;
use std::{
    io::{ErrorKind, Write},
    os::windows::fs::MetadataExt,
};

#[test]
#[ignore = "uses the system Delete menu on exactly one new local fixture in a non-input Win32 desktop"]
fn organizer_native_delete_owned_fixture() {
    std::thread::spawn(|| check_delete().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn ordinary(path: &Path, directory: bool) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    // No reparse point or offline object in the fixture, its parents, or the target.
    const UNSAFE: u32 = 0x0400 | 0x1000;
    if metadata.file_attributes() & UNSAFE != 0
        || if directory {
            !metadata.is_dir()
        } else {
            !metadata.is_file()
        }
    {
        return Err(format!(
            "fixture path is not an ordinary local object: {}",
            path.display()
        )
        .into());
    }
    Ok(metadata)
}

#[test]
#[ignore = "requires an authorized live session and the previously verified owned Explorer Source window"]
fn organizer_live_reveal_exact_source_fixture() -> Result<()> {
    use windows::{
        Win32::{
            System::{
                Com::{
                    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
                    CoInitializeEx, CoTaskMemFree, CoUninitialize, IServiceProvider,
                },
                Variant::VARIANT,
            },
            UI::Shell::{
                IFolderView2, IPersistFolder2, IShellBrowser, IShellItem, IShellWindows,
                SHCreateItemFromParsingName, SHGetNameFromIDList, SID_STopLevelBrowser,
                SIGDN_FILESYSPATH, ShellWindows,
            },
        },
        core::{HSTRING, Interface},
    };

    let token = std::env::var("DD_LIVE_REVEAL_TOKEN")?;
    if token.len() != 32 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Not a LIVE fixture token".into());
    }
    let dir = std::env::temp_dir()
        .join(format!("m1-shell-canary-{token}"))
        .join("Source");
    if !dir.is_absolute() {
        return Err("Expected absolute fixture root".into());
    }
    for parent in dir.ancestors() {
        ordinary(parent, true)?;
    }
    let source = dir.join(format!("DDLive-{}-OLE.lnk", &token[..8]));
    ordinary(&source, false)?;
    let window: usize = std::env::var("DD_LIVE_SOURCE_HWND")?.parse()?;
    let h = HWND(window as *mut _);
    let mut name = [0; 64];
    let len = unsafe { GetClassNameW(h, &mut name).max(0) } as usize;
    if !unsafe { IsWindowVisible(h).as_bool() }
        || String::from_utf16_lossy(&name[..len]) != "CabinetWClass"
    {
        return Err("Previously owned source Explorer window is not present".into());
    }

    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let result = (|| -> Result<()> {
        let windows: IShellWindows =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)? };
        let count = unsafe { windows.Count()? };
        let mut matched = 0;
        for index in 0..count {
            let Ok((shell, view)) = (|| -> windows::core::Result<_> {
                let provider: IServiceProvider =
                    unsafe { windows.Item(&VARIANT::from(index))? }.cast()?;
                let browser: IShellBrowser =
                    unsafe { provider.QueryService(&SID_STopLevelBrowser)? };
                let shell = unsafe { browser.QueryActiveShellView()? };
                let view: IFolderView2 = shell.cast()?;
                Ok((shell, view))
            })() else {
                continue;
            };
            if unsafe { GetAncestor(shell.GetWindow()?, GA_ROOT) } != h {
                continue;
            }
            // Only ask for a path after verifying this is the owned window.
            let folder: IPersistFolder2 = unsafe { view.GetFolder()? };
            let pidl = unsafe { folder.GetCurFolder()? };
            let location = unsafe { SHGetNameFromIDList(pidl, SIGDN_FILESYSPATH) };
            unsafe { CoTaskMemFree(Some(pidl.cast())) };
            let location = location?;
            let path = unsafe { location.to_string() };
            unsafe { CoTaskMemFree(Some(location.0.cast())) };
            if Path::new(&path?) == dir {
                matched += 1;
            }
        }
        if matched != 1 {
            return Err(
                "The owned Explorer HWND is not uniquely bound to the fixture Source view".into(),
            );
        }
        let item: IShellItem =
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(source.as_os_str()), None)? };
        crate::shell::show_in_folder(&item)?;
        println!("production show_in_folder returned S_OK on the fixture source PIDL");
        Ok(())
    })();
    unsafe { CoUninitialize() };
    result
}

fn source(path: &Path) -> Result<Value> {
    let metadata = ordinary(path, false)?;
    Ok(
        json!({"path":path,"text":fs::read_to_string(path)? ,"length":metadata.len(),
        "created_100ns":metadata.creation_time(),"modified_100ns":metadata.last_write_time(),"attributes":metadata.file_attributes()}),
    )
}

fn entry_cell(probe: &Probe, path: &Path) -> Value {
    let model = probe.state.model.borrow();
    let row = model
        .entries
        .iter()
        .find(|entry| entry.path == path)
        .unwrap();
    let tile = model
        .visuals
        .iter()
        .find(|tile| tile.item.id == row.id)
        .unwrap();
    json!({"id":row.id,"identity":row.identity,"cell":[tile.item.cell.x,tile.item.cell.y]})
}

fn item_command(
    isolated: &IsolatedDesktop,
    probe: &mut Probe,
    target: &Path,
    label: &str,
) -> Result<Value> {
    probe.use_click_target(target)?;
    let point = probe.point;
    // The normal right click selects A. No simulated key enters any native
    // confirmation; an unexpected prompt stops the test for manual review.
    let menu = select_menu_rows(isolated, probe.hwnd, vec![Some(label.into())]);
    unsafe {
        PostMessageW(Some(probe.hwnd), WM_RBUTTONDOWN, WPARAM(2), point)?;
        PostMessageW(Some(probe.hwnd), WM_RBUTTONUP, WPARAM(0), point)?;
    }
    pump();
    menu.join().map_err(|_| "private menu driver panicked")??;
    let model = probe.state.model.borrow();
    assert_eq!(model.last["kind"], "item-menu");
    assert_eq!(model.last["items"], json!([probe.id]));
    assert_eq!(model.paths(&[probe.id])?, [target.to_owned()]);
    Ok(model.last.clone())
}

fn check_delete() -> Result<()> {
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

    let root = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join("test/output/self-draw-desktop");
    if !root.is_absolute()
        || root
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return Err("expected an absolute test evidence directory".into());
    }
    for parent in root.ancestors() {
        ordinary(parent, true)?;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = root.join(format!(
        "organizer-native-delete-{}-{stamp}",
        std::process::id()
    ));
    let files = out.join("owned-sources");
    fs::create_dir(&out)?;
    fs::create_dir(&files)?;
    ordinary(&out, true)?;
    ordinary(&files, true)?;
    let a = files.join(format!("A-delete-{stamp}.txt"));
    let b = files.join("B-visible-control.txt");
    let c = files.join("C-unlisted-control.txt");
    for path in [&a, &b, &c] {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        writeln!(
            file,
            "disposable {stamp} {}",
            path.file_name().unwrap().to_string_lossy()
        )?;
    }
    let before = [source(&a)?, source(&b)?, source(&c)?];
    fs::write(out.join("before.json"), serde_json::to_vec_pretty(&before)?)?;

    let mut probe = Probe::new_in(
        &[a.as_path(), b.as_path()],
        true,
        Some(out.join("layout.json")),
    )?;
    let container = BoxId(1);
    let a_id = id(&probe, &a);
    commit(
        &probe,
        Command::AddBox {
            title: "删除对照".into(),
            bounds: Bounds {
                x: 310,
                y: 55,
                width: 252,
                height: 232,
            },
        },
    )?;
    commit(
        &probe,
        Command::Place {
            item: a_id.clone(),
            home: Home::Box(container),
        },
    )?;
    let b_before = entry_cell(&probe, &b);
    let logical = item_command(&isolated, &mut probe, &a, "移出盒子")?;
    assert_eq!(logical["verb"], "release");
    assert_eq!(logical["state"], "invoked");
    assert_eq!(source(&a)?, before[0]);
    assert_eq!(entry_cell(&probe, &b), b_before);
    let model_before_delete = probe.state.model.borrow().inspect();
    let projected_a = model_before_delete["organizer"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == a_id.as_str())
        .unwrap();
    assert_eq!(projected_a["home"]["kind"], "desktop");
    let saved = fs::read(out.join("layout.json"))?;

    // Confirm the actual operand in this LiveHost's Shell binding, not a
    // filename guessed from a label, and keep it next to the real dispatch.
    let object = probe.host.transfer_item(&a)?;
    let pidl = Pidl(unsafe { SHGetIDListFromObject(&object)? });
    let shell_path: PathBuf = unsafe {
        let name = SHGetNameFromIDList(pidl.0, SIGDN_FILESYSPATH)?;
        let path = std::ffi::OsString::from_wide(name.as_wide());
        windows::Win32::System::Com::CoTaskMemFree(Some(name.0.cast()));
        path.into()
    };
    assert_eq!(shell_path, a);
    assert_eq!(source(&a)?, before[0]);
    fs::write(
        out.join("logical-release.json"),
        serde_json::to_vec_pretty(&json!({
            "action":logical,"resolved_source":shell_path,"source_after_release":source(&a)?,"b_unmoved":b_before,
            "snapshot_before_system_delete":model_before_delete["organizer"],
        }))?,
    )?;

    // This host's installed system menu has the standard Chinese accelerator
    // spelling. The driver only accepts this exact row on the owned popup;
    // different UI languages or extra prompts are not guessed or confirmed.
    let removal = item_command(&isolated, &mut probe, &a, "删除(&D)")?;
    assert_eq!(removal["verb"], "delete");
    assert_eq!(removal["state"], "submitted");
    let deadline = Instant::now() + Duration::from_secs(5);
    while a.exists() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    let a_removed =
        fs::symlink_metadata(&a).is_err_and(|error| error.kind() == ErrorKind::NotFound);
    let after_b = source(&b)?;
    let after_c = source(&c)?;
    let b_after = entry_cell(&probe, &b);
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "private_non_input_desktop":true,"source_shell_pidl":shell_path,"selected_path":a,"selected_render_id":probe.id,
            "native_menu_action":removal,"a_original_path_missing":a_removed,
            "b_disk":after_b,"b_visible_cell":b_after,"unlisted_c_disk":after_c,
            "b_unchanged":after_b==before[1]&&b_after==b_before,"unlisted_c_unchanged":after_c==before[2],
            "layout_unchanged_by_native_submission":fs::read(out.join("layout.json"))?==saved,
            "confirmation_automated":false,"recycle_bin_inspected":false,
            "explorer_refresh":"not tested; the private LiveHost catalogue is a fixed known inventory",
        }))?,
    )?;
    println!("{}", result.display());
    assert!(
        a_removed,
        "native delete returned but the original path still exists"
    );
    assert_eq!(after_b, before[1]);
    assert_eq!(after_c, before[2]);
    assert_eq!(b_after, b_before);
    assert_eq!(fs::read(out.join("layout.json"))?, saved);
    Ok(())
}

#[test]
#[ignore = "selects two new local fixtures from different parents in the same private LiveHost box"]
fn organizer_native_mixed_selection_targets_both_sources() {
    std::thread::spawn(|| check_mixed_selection(true).map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "examines the cross-directory Shell binding on fresh private fixture paths without invoking a verb"]
fn organizer_native_mixed_selection_binding_only() {
    std::thread::spawn(|| check_mixed_selection(false).map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_mixed_selection(allow_delete: bool) -> Result<()> {
    use windows::Win32::System::Com::CoTaskMemFree;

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

    let root = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join("test/output/self-draw-desktop");
    assert!(root.is_absolute());
    assert!(
        !root
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    );
    for parent in root.ancestors() {
        ordinary(parent, true)?;
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = root.join(format!(
        "organizer-native-mixed-{}-{stamp}",
        std::process::id()
    ));
    let left = out.join("native-fixture");
    let right = out.join("linked-fixture");
    for directory in [&out, &left, &right] {
        fs::create_dir(directory)?;
        ordinary(directory, true)?;
    }
    let a = left.join(format!("A-selected-{stamp}.txt"));
    let b = left.join("B-not-selected.txt");
    let c = right.join(format!("C-selected-{stamp}.txt"));
    for path in [&a, &b, &c] {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        writeln!(
            file,
            "only this fixture: {stamp} {}",
            path.file_name().unwrap().to_string_lossy()
        )?;
    }
    let before = [source(&a)?, source(&b)?, source(&c)?];
    fs::write(out.join("before.json"), serde_json::to_vec_pretty(&before)?)?;

    let mut probe = Probe::new_in(&[&a, &b], true, Some(out.join("layout.json")))?;
    assert!(!probe.state.model.borrow().profile.limits.single_click);
    probe.state.bind_transfer(probe.hwnd)?;
    let container = BoxId(1);
    commit(
        &probe,
        Command::AddBox {
            title: "混合来源".into(),
            bounds: Bounds {
                x: 310,
                y: 55,
                width: 252,
                height: 232,
            },
        },
    )?;
    commit(
        &probe,
        Command::Place {
            item: id(&probe, &a),
            home: Home::Box(container),
        },
    )?;
    let linked = organizer_ipc::exchange_for_test(
        probe.hwnd,
        &json!({
            "version":1,"op":"link_paths","paths":[c],"home":{"kind":"box","box_id":1}
        }),
    )?;
    assert_eq!(linked["ok"], true, "{linked}");
    assert!(
        linked["snapshot"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| {
                v["source"].as_str().map(Path::new) == Some(c.as_path())
                    && v["external_reference"] == true
                    && v["home"]["box_id"] == 1
            }),
        "C is not the linked occupant of A's box: {linked}"
    );
    let b_before = entry_cell(&probe, &b);
    for (path, control) in [(&a, false), (&c, true)] {
        probe.use_click_target(path)?;
        let mods = if control { 8 } else { 0 };
        unsafe {
            PostMessageW(
                Some(probe.hwnd),
                WM_LBUTTONDOWN,
                WPARAM(1 | mods),
                probe.point,
            )?;
            PostMessageW(Some(probe.hwnd), WM_LBUTTONUP, WPARAM(mods), probe.point)?;
        }
        pump();
    }
    let (ids, paths) = {
        let model = probe.state.model.borrow();
        assert_eq!(model.open_dispatches, 0);
        let ids: Vec<_> = model.input.selected().iter().copied().collect();
        let paths = model.paths(&ids)?;
        (ids, paths)
    };
    let expected = BTreeSet::from([a.clone(), c.clone()]);
    assert_eq!(paths.iter().cloned().collect::<BTreeSet<_>>(), expected);

    // Read the mixed selection back as an absolute Windows Shell item array.
    // GetUIObjectOf requires the direct children of one folder, not these
    // multi-level absolute PIDLs from two directories.
    let pidls = paths
        .iter()
        .map(|path| -> Result<_> {
            let item = probe.host.transfer_item(path)?;
            Ok(Pidl(unsafe { SHGetIDListFromObject(&item)? }))
        })
        .collect::<Result<Vec<_>>>()?;
    let pointers: Vec<_> = pidls.iter().map(|pidl| pidl.0.cast_const()).collect();
    let abs_is_single_item: Vec<_> = pointers
        .iter()
        .map(|p| unsafe { ILFindLastID(*p).cast_const() == *p })
        .collect();
    let items = unsafe { SHCreateShellItemArrayFromIDLists(&pointers)? };
    let count = unsafe { items.GetCount()? };
    assert_eq!(
        count, 2,
        "unexpected Shell selection size; no native verb invoked"
    );
    let mut bound = BTreeSet::new();
    for index in 0..count {
        let path: PathBuf = unsafe {
            let path = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let result = OsString::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            result.into()
        };
        if !expected.contains(&path) {
            return Err("Shell bound an unexpected object; no native verb invoked".into());
        }
        bound.insert(path);
    }
    assert_eq!(bound, expected);
    for (path, original) in [(&a, &before[0]), (&b, &before[1]), (&c, &before[2])] {
        assert_eq!(&source(path)?, original);
    }
    fs::write(
        out.join("preflight.json"),
        serde_json::to_vec_pretty(&json!({
            "selected_render_ids":ids,"selected_sources":paths,"absolute_shell_item_array_sources":bound,
            "local_and_external_in_box":linked["snapshot"],"absolute_pidls_are_single_item":abs_is_single_item,
            "native_verb_not_called_during_preflight":true,
        }))?,
    )?;
    if !allow_delete {
        println!("{}", out.join("preflight.json").display());
        return Ok(());
    }

    // Right-click the already selected A, not the unselected B. The mixed
    // menu's exact Delete row dispatches the complete selection to Windows.
    probe.use_click_target(&a)?;
    let menu = select_menu_rows(&isolated, probe.hwnd, vec![Some("删除".into())]);
    unsafe {
        PostMessageW(Some(probe.hwnd), WM_RBUTTONDOWN, WPARAM(2), probe.point)?;
        PostMessageW(Some(probe.hwnd), WM_RBUTTONUP, WPARAM(0), probe.point)?;
    }
    pump();
    menu.join().map_err(|_| "private menu driver panicked")??;
    let removal = probe.state.model.borrow().last.clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    while removal["state"] == "completed" && (a.exists() || c.exists()) && Instant::now() < deadline
    {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    let missing =
        |path: &Path| fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound);
    let b_after = source(&b)?;
    let position = entry_cell(&probe, &b);
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "private_non_input_desktop":true,"native_menu_action":removal,"selected_paths":paths,
            "shell_item_array_paths":bound,"a_original_path_missing":missing(&a),"c_original_path_missing":missing(&c),
            "unselected_b_on_disk":b_after,"unselected_b_projection":position,
            "unselected_b_unchanged":b_after==before[1]&&position==b_before,
            "confirmation_automated":false,"clipboard_used":false,"recycle_bin_inspected":false,
            "explorer_refresh":"not tested; the private LiveHost catalogue starts with a fixed known inventory",
        }))?,
    )?;
    println!("{}", result.display());
    assert_eq!(removal["kind"], "item-menu");
    assert_eq!(removal["items"], json!(ids));
    assert_eq!(removal["verb"], "delete");
    assert_eq!(removal["state"], "completed");
    assert!(
        missing(&a) && missing(&c),
        "native Delete did not remove both exact sources"
    );
    assert_eq!(b_after, before[1]);
    assert_eq!(position, b_before);
    Ok(())
}

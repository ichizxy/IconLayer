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

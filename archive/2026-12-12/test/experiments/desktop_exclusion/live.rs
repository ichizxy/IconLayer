//! Explicit real-desktop experiment. No injection, filtering, icon drawing,
//! global desktop setting changes. Existing items are enrolled only after the
//! user moves them into the fence; only generated fixture links are cleaned up.
mod members;
mod native;
mod window;
use super::{Result, host};
use native::Native;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    bytes: Vec<u8>,
}
#[derive(Serialize, Deserialize)]
struct Journal {
    desktop: PathBuf,
    entries: Vec<Entry>,
}
struct Cleanup {
    journal: PathBuf,
}
impl Drop for Cleanup {
    fn drop(&mut self) {
        if let Err(e) = cleanup(&self.journal) {
            eprintln!("Fixture cleanup: {e}");
        }
    }
}

fn cleanup(path: &Path) -> Result<serde_json::Value> {
    let journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    let desktop = native::desktop_path()?;
    if journal.desktop != desktop {
        return Err("Cleanup desktop does not match Known Folder".into());
    }
    let mut removed = Vec::new();
    let mut retained = Vec::new();
    for entry in journal.entries {
        if entry.path.parent() != Some(desktop.as_path())
            || entry.path.extension().is_none_or(|v| v != "lnk")
            || entry
                .path
                .file_name()
                .is_none_or(|v| !v.to_string_lossy().starts_with("原生围栏试验-"))
        {
            return Err("Cleanup refused a non-fixture path".into());
        }
        match std::fs::read(&entry.path) {
            Ok(bytes) if bytes == entry.bytes => {
                // Exact original bytes, exact generated filename, direct known
                // desktop parent: never recurse or delete a shortcut target.
                std::fs::remove_file(&entry.path)?;
                native::notify(&entry.path, true);
                removed.push(entry.path);
            }
            Ok(_) => retained.push(entry.path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(serde_json::json!({"removed":removed,"retained_modified_files":retained}))
}

pub fn watch(journal: &Path, pid: u32) -> Result<()> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !process.is_null() {
            WaitForSingleObject(process, INFINITE);
            CloseHandle(process);
        }
    }
    let report = cleanup(journal)?;
    std::fs::write(
        journal.with_file_name("watchdog-cleanup.json"),
        serde_json::to_vec_pretty(&report)?,
    )?;
    Ok(())
}

fn native_path(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}
fn rect_json(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
fn intersects(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}
fn original_positions_preserved(
    original: &BTreeMap<String, [i32; 2]>,
    now: &BTreeMap<String, [i32; 2]>,
) -> bool {
    original.iter().all(|(name, p)| now.get(name) == Some(p))
}

fn free_area(native: &Native, positions: &BTreeMap<String, [i32; 2]>, work: RECT) -> Result<RECT> {
    let sx = native.spacing.x.max(80);
    let sy = native.spacing.y.max(90);
    let width = (2 * sx + 100).max(420);
    let height = (sy * 2 + 100).max(300);
    let reserve_width = width + sx * 3 + 80;
    let reserve_height = height + sy + 80;
    for y in ((work.top + 30)..(work.bottom - reserve_height)).step_by(40) {
        for x in ((work.left + 30)..(work.right - reserve_width)).step_by(40) {
            let rect = RECT {
                left: x,
                top: y,
                right: x + reserve_width,
                bottom: y + reserve_height,
            };
            let a = native.to_list(POINT {
                x: rect.left,
                y: rect.top,
            })?;
            let b = native.to_list(POINT {
                x: rect.right,
                y: rect.bottom,
            })?;
            let list_rect = RECT {
                left: a.x,
                top: a.y,
                right: b.x,
                bottom: b.y,
            };
            if positions.values().all(|p| {
                !intersects(
                    list_rect,
                    RECT {
                        left: p[0] - sx / 2,
                        top: p[1] - 30,
                        right: p[0] + sx,
                        bottom: p[1] + sy + 30,
                    },
                )
            }) {
                return Ok(RECT {
                    left: x,
                    top: y,
                    right: x + width,
                    bottom: y + height,
                });
            }
        }
    }
    Err(
        "No empty desktop area for a box plus an outside control item; no existing icon moved"
            .into(),
    )
}

fn placements(native: &Native, paths: &[String], rect: RECT) -> Result<Vec<(String, POINT)>> {
    paths
        .iter()
        .take(2)
        .enumerate()
        .map(|(i, path)| {
            Ok((
                path.clone(),
                native.snap_up(native.to_list(POINT {
                    x: rect.left + 30 + i as i32 * ((rect.right - rect.left - 60) / 2),
                    y: rect.top + 60,
                })?),
            ))
        })
        .collect()
}
fn apply(native: &Native, frame: &window::Frame, paths: &[String], rect: RECT) -> Result<()> {
    native.position(&placements(native, paths, rect)?)?;
    frame.apply(rect)?;
    Ok(())
}

pub fn run(check: bool) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError as SysLastError},
        System::Threading::CreateMutexW,
    };
    let mutex_name = native::wide("Local\\DesktopOrganizer.LiveNativeFenceTest");
    let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
    if mutex.is_null() {
        return Err("Cannot create live-test lock".into());
    }
    struct Lock(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Lock {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _lock = Lock(mutex);
    if unsafe { SysLastError() } == ERROR_ALREADY_EXISTS {
        return Err("A real-desktop fence test is already running".into());
    }
    let native = Native::connect().map_err(|e| format!("Connect to desktop: {e}"))?;
    use windows_sys::Win32::UI::HiDpi::*;
    let previous =
        unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(native.root.0)) };
    struct Dpi(DPI_AWARENESS_CONTEXT);
    impl Drop for Dpi {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }
    let _dpi = Dpi(previous);
    let original = native.positions()?;
    let before = host::desktop_snapshot()?;
    let work = native.primary_work()?;
    let home = free_area(&native, &original, work)?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis();
    let output = PathBuf::from(env!("DESKTOP_EXPERIMENT_ROOT")).join(format!(
        "test/output/live-native-fence-{stamp}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&output)?;
    std::fs::write(
        output.join("before.json"),
        serde_json::to_vec_pretty(&before)?,
    )?;
    let desktop = native::desktop_path()?;
    let mut journal = Journal {
        desktop: desktop.clone(),
        entries: Vec::new(),
    };
    for (i, label) in ["盒内A", "盒内B", "盒外对照"].iter().enumerate() {
        let target = output.join(format!("{label}.txt"));
        std::fs::write(
            &target,
            format!("原生围栏试验 {label}。这是本轮生成的测试文件。\n"),
        )?;
        let source = output.join(format!("source-{i}.lnk"));
        native::make_link(&target, &source)?;
        let path = desktop.join(format!("原生围栏试验-{label}-{stamp}.lnk"));
        journal.entries.push(Entry {
            path,
            bytes: std::fs::read(source)?,
        });
    }
    let journal_path = output.join("cleanup-journal.json");
    std::fs::write(&journal_path, serde_json::to_vec_pretty(&journal)?)?;
    let cleanup_guard = Cleanup {
        journal: journal_path.clone(),
    };
    use std::os::windows::process::CommandExt;
    let mut watcher = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--live-cleanup-watch",
            journal_path.to_str().ok_or("Invalid journal path")?,
            &std::process::id().to_string(),
        ])
        .creation_flags(0x08000000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(output.join("watchdog-error.log"))?)
        .spawn()?;
    // Write with create_new, never replace a pre-existing user file.
    for entry in &journal.entries {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&entry.path)?;
        file.write_all(&entry.bytes)?;
        drop(file);
        native::notify(&entry.path, false);
    }
    let paths: Vec<_> = journal
        .entries
        .iter()
        .map(|e| native_path(&e.path))
        .collect();
    native.allow_members(paths.iter());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        host::pump(100);
        let positions = native.positions()?;
        if paths.iter().all(|p| positions.contains_key(p)) {
            break;
        }
        if Instant::now() > deadline {
            return Err("Explorer did not enumerate fixture shortcuts".into());
        }
    }
    let before_layout = native.positions()?;
    if !original_positions_preserved(&original, &before_layout) {
        return Err(
            "Adding fixture items changed other desktop coordinates; experiment stopped".into(),
        );
    }
    let outside_point = native.to_list(POINT {
        x: home.right + native.spacing.x.max(100),
        y: home.top + 60,
    })?;
    native.position(&[(paths[2].clone(), outside_point)])?;
    let frame = window::Frame::new(native.root, home, work)
        .map_err(|e| format!("Create desktop frame: {e}"))?;
    apply(&native, &frame, &paths, home)?;
    host::pump(150);
    let baseline = native.positions()?;
    let mut checks = Vec::new();
    // These exercise the same apply path as the title drag and size grip, using
    // actual Explorer icons. No synthetic global mouse or keyboard input.
    for (action, rect) in [
        (
            "move",
            RECT {
                left: home.left + native.spacing.x,
                top: home.top + native.spacing.y,
                right: home.right + native.spacing.x,
                bottom: home.bottom + native.spacing.y,
            },
        ),
        (
            "resize",
            RECT {
                right: home.right + 50,
                bottom: home.bottom + 30,
                ..home
            },
        ),
        ("restore", home),
    ] {
        apply(&native, &frame, &paths, rect)?;
        host::pump(100);
        let actual = native.positions()?;
        let requested = placements(&native, &paths, rect)?;
        let exact = requested
            .iter()
            .all(|(p, xy)| actual.get(p) == Some(&[xy.x, xy.y]));
        checks.push(serde_json::json!({"action":action,"frame":rect_json(rect),"member_positions_exact":exact,
            "outside_control_unchanged":actual.get(&paths[2])==baseline.get(&paths[2]),
            "original_desktop_positions_unchanged":original_positions_preserved(&original,&actual),
            "member_positions":paths.iter().map(|p|(p,actual.get(p))).collect::<Vec<_>>()}));
    }
    let flags_unchanged = unsafe { native.view.GetCurrentFolderFlags()? } == native.flags;
    let content_is_hole = frame.content_is_hole();
    let membership_check = if check {
        Some(members::check(&native, &frame, &paths, home)?)
    } else {
        None
    };
    let mut members = members::Members::new(&paths, native.positions()?, home);
    let passed = checks.iter().all(|v| {
        v["member_positions_exact"] == true
            && v["outside_control_unchanged"] == true
            && v["original_desktop_positions_unchanged"] == true
    }) && flags_unchanged
        && content_is_hole
        && membership_check
            .as_ref()
            .is_none_or(|v| v["passed"] == true);
    let ready = serde_json::json!({"pid":std::process::id(),"explorer_pid":native.explorer_pid,"desktop_parent":native.root.0 as usize,
        "desktop_list":native.list.0 as usize,"frame_window":frame.hwnd.0 as usize,"frame":rect_json(home),"fixture_paths":paths,
        "initial_positions":baseline,"checks":checks,"single_box_position_control_passed":passed,
        "flags_unchanged":flags_unchanged,"native_icon_drawing":true,"duplicate_icons_created":false,
        "membership_check":membership_check,"drag_mode":"continuous frame; cached native icon updates during drag, respecting grid",
        "desktop_child":unsafe{GetParent(frame.hwnd)?}==native.root,"content_region_passes_to_explorer":content_is_hole,
        "full_panel_background":"not implemented; only translucent title and border, actual wallpaper remains",
        "selection_scope":"shared Explorer desktop; not isolated by box", "guard_pid":watcher.id(),"auto_close_seconds":600});
    std::fs::write(
        output.join("ready.json"),
        serde_json::to_vec_pretty(&ready)?,
    )?;
    println!("{}", output.join("ready.json").display());
    if !passed {
        return Err("Real-desktop independent position checks failed; inspect ready.json".into());
    }
    let mut interaction_error = None;
    let mut moves = 0;
    let mut blocked_moves = 0;
    let mut close_button_dispatched = false;
    let mut was_dragging = false;
    let mut last_observe = Instant::now();
    let mut preview_updates = 0;
    let mut max_commit_ms = 0;
    let mut live_updates = 0;
    let mut max_live_us = 0;
    let mut last_live = Instant::now() - Duration::from_secs(1);
    let until = Instant::now() + Duration::from_secs(if check { 1 } else { 600 });
    while !frame.state.closed.get()
        && Instant::now() < until
        && unsafe { IsWindow(Some(frame.hwnd)).as_bool() && IsWindow(Some(native.list)).as_bool() }
    {
        host::pump(0);
        let reset = frame.state.reset.replace(false);
        if reset {
            frame.state.desired.set(home);
        }
        let dragging = frame.dragging();
        let finished = frame.state.drag_finished.replace(false);
        if dragging {
            if !was_dragging {
                members.refresh(&native, &frame)?;
                last_live = Instant::now() - Duration::from_secs(1);
            }
            // Keep the frame continuous; submit cached icon coordinates at
            // most 30 Hz, and only when their grid position actually changes.
            let desired = frame.state.desired.get();
            if desired != frame.state.applied.get() {
                frame.apply(desired)?;
                preview_updates += 1;
            }
            let snapped = native.snap_frame(desired, home, work);
            if snapped != members.committed && last_live.elapsed() >= Duration::from_millis(33) {
                let started = Instant::now();
                match members.follow(&native, snapped) {
                    Ok(true) => live_updates += 1,
                    Ok(false) => blocked_moves += 1,
                    Err(e) => {
                        interaction_error = Some(e.to_string());
                        break;
                    }
                }
                max_live_us = max_live_us.max(started.elapsed().as_micros());
                last_live = Instant::now();
            }
        } else if was_dragging || finished || reset {
            let desired = native.snap_frame(frame.state.desired.get(), home, work);
            let started = Instant::now();
            match members.commit(&native, &frame, desired) {
                Ok(true) => moves += 1,
                Ok(false) => blocked_moves += 1,
                Err(e) => {
                    interaction_error = Some(e.to_string());
                    break;
                }
            }
            max_commit_ms = max_commit_ms.max(started.elapsed().as_millis());
            last_observe = Instant::now();
        } else if last_observe.elapsed() >= Duration::from_millis(500)
            && unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(1) } >= 0
        {
            members.refresh(&native, &frame)?;
            std::fs::write(
                output.join("members.json"),
                serde_json::to_vec_pretty(&members.items)?,
            )?;
            last_observe = Instant::now();
        }
        was_dragging = dragging;
        if output.join("stop.request").exists() {
            break;
        }
        if check && !close_button_dispatched {
            // Exercise the actual close-button handler, only on our own HWND.
            let width = home.right - home.left;
            unsafe {
                SendMessageW(
                    frame.hwnd,
                    WM_LBUTTONDOWN,
                    Some(WPARAM(0)),
                    Some(LPARAM(((16 << 16) | (width - 16)) as isize)),
                );
            }
            close_button_dispatched = true;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let close_button_handled = close_button_dispatched && frame.state.closed.get();
    let interactions = frame.state.interactions.get();
    drop(frame);
    let cleanup_result = cleanup(&journal_path)?;
    drop(cleanup_guard);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        host::pump(100);
        if paths
            .iter()
            .all(|p| !native.positions().is_ok_and(|items| items.contains_key(p)))
        {
            break;
        }
    }
    let after = host::desktop_snapshot()?;
    std::fs::write(
        output.join("closed.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
        "normal_close":true,"interaction_error":interaction_error,"drag_starts":interactions,"layout_updates":moves,
        "blocked_occupied_layouts":blocked_moves,"close_button_handler_passed":close_button_handled,
        "preview_updates":preview_updates,"max_commit_ms":max_commit_ms,"membership_changes":members.changes,"final_members":members.items,
        "live_updates":live_updates,"max_live_update_us":max_live_us,
        "cleanup":cleanup_result,"original_desktop_snapshot_restored":after==before,"after":after,
        "scope":"actual native item movement and frame; no filled panel or independent selection"}))?,
    )?;
    // Guard intentionally waits for process exit; on a normal close its cleanup
    // is idempotent. Do not kill it or wait here, which would deadlock.
    let _ = watcher.try_wait();
    if interaction_error.is_some() {
        return Err("Live interaction stopped; see closed.json".into());
    }
    if check && (!close_button_handled || after != before) {
        return Err("Close or desktop restoration check failed; see closed.json".into());
    }
    Ok(())
}

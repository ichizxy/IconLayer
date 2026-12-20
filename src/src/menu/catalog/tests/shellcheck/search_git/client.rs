//! Client control experiment only. The opt-in runner checks both registry
//! templates and pins the reviewed executable copy; never execute a verb.
use crate::AppResult;
use std::{
    env, fs,
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{Controls::LVM_GETITEMCOUNT, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, PWSTR},
};

const CONFIG: &str = "[Everything]
app_data=0
run_as_admin=0
index_as_admin=0
service=0
run_in_background=0
show_tray_icon=0
check_for_updates_on_startup=0
run_history_enabled=0
search_history_enabled=0
auto_include_fixed_volumes=0
auto_include_removable_volumes=0
auto_include_fixed_refs_volumes=0
auto_include_removable_refs_volumes=0
ntfs_volume_guids=
refs_volume_guids=
";

fn owned(hwnd: HWND, pid: u32) -> bool {
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) != 0 && owner == pid }
}

struct Windows {
    pid: u32,
    visible: Vec<HWND>,
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // Both enumerations are synchronous on the worker's non-input desktop.
    let windows = unsafe { &mut *(data.0 as *mut Windows) };
    if owned(hwnd, windows.pid) && unsafe { IsWindowVisible(hwnd) }.as_bool() {
        windows.visible.push(hwnd);
    }
    BOOL(1)
}

fn visible(pid: u32, parent: Option<HWND>) -> Vec<HWND> {
    let mut windows = Windows {
        pid,
        visible: Vec::new(),
    };
    let data = LPARAM(&raw mut windows as isize);
    unsafe {
        if parent.is_some() {
            let _ = EnumChildWindows(parent, Some(collect), data);
        } else if EnumWindows(Some(collect), data).is_err() {
            return Vec::new();
        }
    }
    windows.visible
}

fn send(pid: u32, hwnd: HWND, message: u32, w: usize, l: isize) -> Option<usize> {
    let mut result = 0;
    (owned(hwnd, pid)
        && unsafe {
            SendMessageTimeoutW(
                hwnd,
                message,
                WPARAM(w),
                LPARAM(l),
                SMTO_ABORTIFHUNG,
                200,
                Some(&mut result),
            )
        }
        .0 != 0)
        .then_some(result)
}

#[derive(PartialEq)]
struct Snapshot {
    edit: HWND,
    list: HWND,
    query: String,
    rows: usize,
}

fn snapshot(pid: u32, hwnd: HWND) -> Result<Snapshot, &'static str> {
    let mut edit = None;
    let mut list = None;
    for child in visible(pid, Some(hwnd)) {
        let mut class = [0; 128];
        let len = unsafe { GetClassNameW(child, &mut class) };
        let class = String::from_utf16_lossy(&class[..len as usize]);
        if (class.eq_ignore_ascii_case("Edit") && edit.replace(child).is_some())
            || (class.eq_ignore_ascii_case("SysListView32") && list.replace(child).is_some())
        {
            return Err("controls");
        }
    }
    let (Some(edit), Some(list)) = (edit, list) else {
        return Err("controls");
    };
    let mut text = [0u16; 512];
    let Some(size) = send(
        pid,
        edit,
        WM_GETTEXT,
        text.len(),
        text.as_mut_ptr() as isize,
    ) else {
        return Err("unreadable");
    };
    if size >= text.len() - 1 {
        return Err("truncated");
    }
    let query = String::from_utf16_lossy(&text[..size]);
    let rows = send(pid, list, LVM_GETITEMCOUNT, 0, 0).ok_or("list_unreadable")?;
    Ok(Snapshot {
        edit,
        list,
        query,
        rows,
    })
}

fn observe(
    child: &PROCESS_INFORMATION,
    path: &str,
    total: usize,
    files: usize,
    main: &mut Option<HWND>,
) -> AppResult<()> {
    let pid = child.dwProcessId;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut stable = 0;
    let mut previous = None;
    let mut filtered: Option<Snapshot> = None;
    let mut stage = "window";
    while Instant::now() < deadline {
        if unsafe { WaitForSingleObject(child.hProcess, 0) } != WAIT_TIMEOUT {
            return Err("client_exit".into());
        }
        let windows = visible(pid, None);
        let sample = if let [hwnd] = windows.as_slice() {
            if *main != Some(*hwnd) {
                previous = None;
            }
            *main = Some(*hwnd);
            snapshot(pid, *hwnd)
        } else {
            Err("window")
        };
        stage = match &sample {
            Err(reason) => *reason,
            Ok(view) => {
                let query = view.query.trim_end();
                if let Some(expected) = &filtered {
                    if view == expected { "matched" } else { "files" }
                } else if query != format!("\"{path}\\\"") && query != format!("\"{path}\"\\") {
                    "query"
                } else if view.rows != total {
                    "total"
                } else {
                    "matched"
                }
            }
        };
        let current = sample.ok();
        stable = if stage != "matched" {
            0
        } else if current == previous {
            stable + 1
        } else {
            1
        };
        previous = current;
        if stable == 5 {
            if filtered.is_some() {
                println!("search_stage=files_verified");
                return Ok(());
            }
            // EFU adds ancestor directories. First verify the untouched -path
            // results, then count files in the very same controls and scope.
            println!("search_stage=total_verified");
            let mut expected = previous.take().ok_or("snapshot")?;
            expected.query.insert_str(0, "file: ");
            expected.rows = files;
            let text = HSTRING::from(expected.query.as_str());
            if send(pid, expected.edit, WM_SETTEXT, 0, text.as_ptr() as isize) != Some(1) {
                println!("search_stage=set_failed");
                return Err("set_failed".into());
            }
            filtered = Some(expected);
            stable = 0;
        }
        sleep(Duration::from_millis(80));
    }
    println!("search_stage={stage}");
    Err("scope".into())
}

fn close(child: &PROCESS_INFORMATION, main: Option<HWND>) -> AppResult<()> {
    println!("search_stage=close");
    let hwnd = main
        .filter(|&h| owned(h, child.dwProcessId))
        .ok_or("window")?;
    unsafe {
        PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).map_err(|_| "close")?;
        let mut code = 1;
        if WaitForSingleObject(child.hProcess, 2500) != WAIT_OBJECT_0
            || GetExitCodeProcess(child.hProcess, &mut code).is_err()
            || code != 0
        {
            return Err("shutdown".into());
        }
    }
    Ok(())
}

fn run(root: &Path, path: &Path, total: usize, files: usize) -> AppResult<()> {
    let path = path.to_str().ok_or("encoding")?;
    let name = format!(
        "IL{:?}",
        unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| "instance")?
    );
    let ini = root.join(format!("{name}.ini"));
    // Index only the synthetic EFU. Opening it as a document (-filelist)
    // competes with the shell's -path request during startup.
    let config = format!(
        "{CONFIG}filelists={}\nfilelist_monitor_changes=0\n",
        root.join("scope.efu").display()
    );
    fs::write(&ini, config.replace('\n', "\r\n")).map_err(|_| "config")?;
    let args = format!(
        "Everything.exe -instance {name} -config \"{}\" -db \"{}\" -path \"{path}\"",
        ini.display(),
        root.join(format!("{name}.db")).display(),
    );
    let exe = HSTRING::from(root.join("Everything.exe").as_os_str());
    let mut args: Vec<_> = args.encode_utf16().chain([0]).collect();
    println!("search_stage=launch");
    let mut startup = STARTUPINFOW::default();
    let mut child = PROCESS_INFORMATION::default();
    unsafe {
        GetStartupInfoW(&mut startup);
        if startup.lpDesktop.is_null() {
            return Err("desktop".into());
        }
        let init = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: startup.lpDesktop,
            ..Default::default()
        };
        CreateProcessW(
            &exe,
            Some(PWSTR(args.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            &HSTRING::from(root.as_os_str()),
            &init,
            &mut child,
        )
        .map_err(|_| "launch")?;
        let _ = CloseHandle(child.hThread);
    }
    let mut main = None;
    let scope = observe(&child, path, total, files, &mut main);
    let result = close(&child, main).and(scope);
    if result.is_ok() {
        println!("search_stage=verified");
    }
    // Keep stage diagnostics available to the runner even if a modal
    // startup dialog or a hung client refused normal shutdown.
    if result.is_err() && unsafe { WaitForSingleObject(child.hProcess, 0) } == WAIT_TIMEOUT {
        unsafe {
            TerminateProcess(child.hProcess, 1).map_err(|_| "terminate")?;
            let _ = WaitForSingleObject(child.hProcess, 1500);
        }
    }
    unsafe { CloseHandle(child.hProcess) }.map_err(|_| "handle")?;
    result
}

#[test]
#[ignore = "opt-in named client only; use Test-MenuSearch.ps1 -Run"]
fn private_search_client() -> AppResult<()> {
    let id = env::var("ICONLAYER_TEST_SEARCH").map_err(|_| "runner")?;
    // Keep native separators in both EFU filenames and the INI. The client
    // normalizes the command-line directory before matching the index.
    let root = crate::fixture::project_target()?
        .join(format!("menu-search-{id}"))
        .join("cwd");
    if id.len() != 32
        || !id.bytes().all(|c| c.is_ascii_hexdigit())
        || env::current_dir().map_err(|_| "cwd")? != root
        || root.as_os_str().len() > 180
        || root.to_string_lossy().contains(['"', '\r', '\n', ',', ';'])
        || fs::read(root.join("Everything.exe")).map_err(|_| "copy")?
            != fs::read(r"C:\Program Files\Everything\Everything.exe").map_err(|_| "source")?
    {
        return Err("runner".into());
    }
    crate::check::menus::process::private_test(|| {
        println!("search_stage=fixture");
        let all = root.join("范围 对照");
        let folder = all.join("中文 样本");
        let background = all.join("中文 样本扩展");
        let nested = folder.join("内部");
        for dir in [&all, &folder, &background, &nested] {
            fs::create_dir(dir).map_err(|_| "directory")?;
        }
        let mut efu = String::from("Filename,Size,Date Modified,Date Created,Attributes\r\n");
        for dir in [&folder, &nested, &background] {
            let file = dir.join("sample.txt");
            fs::write(&file, b"x").map_err(|_| "file")?;
            efu.push_str(&format!("\"{}\",1,,,32\r\n", file.display()));
        }
        fs::write(root.join("scope.efu"), efu).map_err(|_| "efu")?;
        run(&root, &all, 6, 3)?;
        run(&root, &folder, 3, 2)?;
        run(&root, &background, 1, 1)
    })
}

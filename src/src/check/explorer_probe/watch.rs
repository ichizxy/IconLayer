use super::*;
use std::cell::Cell;
use windows::{Win32::System::Threading::*, core::PWSTR};

thread_local! {
    static DESKTOP_PID: Cell<u32> = const { Cell::new(0) };
}

fn layer_name(path: &str) -> bool {
    path.rsplit('\\').next().is_some_and(|n| {
        n.eq_ignore_ascii_case("icon-layer.exe") || n.eq_ignore_ascii_case("IconLayer.exe")
    })
}

#[test]
fn watch_layer_names() {
    assert!(layer_name(r"C:\test\IconLayer.exe"));
    assert!(layer_name("ICON-LAYER.EXE"));
    assert!(!layer_name(r"C:\IconLayer.exe\other.exe"));
    assert!(!layer_name("otherIconLayer.exe"));
}

fn host(pid: u32) -> &'static str {
    if pid == 0 {
        return "unknown";
    }
    if pid == DESKTOP_PID.get() {
        return "desktop_view";
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return "unknown";
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        if ok.is_err() {
            return "unknown";
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        if layer_name(&path) {
            "icon_layer_name"
        } else {
            "other"
        }
    }
}

// OUTOFCONTEXT runs on the registering thread. HWND may already be gone;
// do not send MN_GETHMENU or read remote menu data.
unsafe extern "system" fn observe(
    _: HWINEVENTHOOK,
    kind: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    tid: u32,
    time: u32,
) {
    let mut pid = 0;
    let mut buf = [0u16; 64];
    let live = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    let class = if live == 0 || live != tid || n == 0 {
        pid = 0;
        "unknown"
    } else if buf[..n as usize]
        .iter()
        .copied()
        .eq("#32768".encode_utf16())
    {
        "#32768"
    } else {
        "other"
    };
    let event = if kind == EVENT_SYSTEM_MENUPOPUPSTART {
        "start"
    } else {
        "end"
    };
    println!(
        r#"{{"popup_candidate":"{event}","time_ms":{time},"pid":{pid},"event_tid":{tid},"class":"{class}","host":"{}"}}"#,
        host(pid)
    );
}

// Class-only search, no window text or synchronous messages. Track edges
// separately from WinEvent; a sampled window is not a second menu action.
fn sample(previous: &mut Vec<(HWND, u32, u32)>, ms: u128) {
    let mut current = Vec::new();
    let mut prev = None;
    for _ in 0..32 {
        let Ok(hwnd) = (unsafe { FindWindowExW(None, prev, w!("#32768"), None) }) else {
            break;
        };
        prev = Some(hwnd);
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            continue;
        }
        let mut pid = 0;
        let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if tid != 0 && !current.contains(&(hwnd, pid, tid)) {
            current.push((hwnd, pid, tid));
        }
    }
    for (event, list, other) in [
        ("visible", &current, &*previous),
        ("absent", &*previous, &current),
    ] {
        for key @ &(_, pid, tid) in list {
            if !other.contains(key) {
                println!(
                    r##"{{"native_sample":"{event}","class":"#32768","elapsed_ms":{ms},"pid":{pid},"tid":{tid},"host":"{}"}}"##,
                    host(pid)
                );
            }
        }
    }
    *previous = current;
}

pub(super) fn run(view: &IShellView) -> AppResult<()> {
    unsafe {
        let hwnd = view.GetWindow().map_err(|_| "watch: hwnd")?;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        verify!(pid != 0);
        DESKTOP_PID.set(pid);
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let hook = SetWinEventHook(
            EVENT_SYSTEM_MENUPOPUPSTART,
            EVENT_SYSTEM_MENUPOPUPEND,
            None,
            Some(observe),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        verify!(!hook.is_invalid());
        println!(r#"{{"watch_seconds":20,"desktop_pid":{pid}}}"#);
        let start = Instant::now();
        let mut visible = Vec::new();
        'watch: while start.elapsed() < Duration::from_secs(20) {
            for _ in 0..64 {
                if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    break;
                }
                if msg.message == WM_QUIT {
                    break 'watch;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            sample(&mut visible, start.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(25));
        }
        verify!(UnhookWinEvent(hook).as_bool());
        println!(r#"{{"watch_done":true}}"#);
    }
    Ok(())
}

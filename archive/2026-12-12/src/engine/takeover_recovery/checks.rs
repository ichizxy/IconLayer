//! The coordinator's offscreen fixtures outlive the owned probe parent.
use super::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(thread: u32) -> HANDLE;
    fn SetThreadDesktop(desktop: HANDLE) -> i32;
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CLOSE {
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}
struct TestWindow(HWND);
impl TestWindow {
    fn new(class: &str, message_only: bool, visible: bool) -> Result<Self> {
        let w = wide(class);
        unsafe {
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance,
                lpszClassName: w.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(system_error());
            }
            let raw = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w.as_ptr(),
                null(),
                if visible {
                    WS_POPUP | WS_VISIBLE
                } else {
                    WS_POPUP
                },
                -30000,
                -30000,
                180,
                150,
                if message_only {
                    HWND_MESSAGE
                } else {
                    null_mut()
                },
                null_mut(),
                instance,
                null(),
            );
            if raw.is_null() {
                Err(system_error())
            } else {
                Ok(Self(raw))
            }
        }
    }
    fn reparent(&self, parent: &Self) -> Result<()> {
        unsafe {
            let style = GetWindowLongPtrW(self.0, GWL_STYLE) as u32;
            SetWindowLongPtrW(self.0, GWL_STYLE, ((style & !WS_POPUP) | WS_CHILD) as isize);
            SetParent(self.0, parent.0);
            if GetAncestor(self.0, GA_PARENT) != parent.0 {
                return Err("隔离夹具未能改挂父窗".into());
            }
        }
        Ok(())
    }
}
impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

fn pump_until(mut ready: impl FnMut() -> bool, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        if ready() {
            return Ok(());
        }
        if start.elapsed() >= timeout {
            return Err("隔离守护诊断等待超时".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(crate) fn run_probe_parent() -> Result<()> {
    pipe()?;
    let mut payload = [0; 9];
    std::io::stdin().lock().read_exact(&mut payload)?;
    let window = u64::from_le_bytes(payload[..8].try_into()?) as HWND;
    let host = TestWindow::new(CONTROL_CLASS, true, false)?;
    let mut recovery = Recovery::start(window, host.0, true)?;
    recovery.hide()?;
    std::io::stdout().lock().write_all(&[1])?;
    std::io::stdout()
        .lock()
        .write_all(&recovery.guard.id().to_le_bytes())?;
    std::io::stdout().lock().flush()?;
    if payload[8] == 1 {
        std::thread::sleep(Duration::from_secs(18));
    }
    unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&m);
        }
    }
    recovery.restore()
}

struct Probe(Child);
impl Drop for Probe {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

pub(crate) fn run_checks() -> Result<()> {
    let names = Names {
        fixture: true,
        pid: 0,
    };
    let mut cases = Vec::new();
    for (scenario, initial) in [
        ("normal_stop", true),
        ("already_hidden", false),
        ("parent_crash", true),
        ("unresponsive_parent", true),
        ("replacement_window", true),
        ("reparent_original_visible", true),
        ("reparent_ancestor_of_original_hidden", false),
        ("orphaned_native_tag", true),
        ("orphaned_reparented_native_tag", true),
    ] {
        let orphaned = scenario.starts_with("orphaned_");
        let ancestry = if scenario.contains("reparent") {
            let first_root = TestWindow::new(FIXTURE_CLASS, false, true)?;
            let next_root = TestWindow::new(FIXTURE_CLASS, false, true)?;
            let original_parent = TestWindow::new(FIXTURE_CLASS, false, true)?;
            original_parent.reparent(&first_root)?;
            Some((first_root, next_root, original_parent))
        } else {
            None
        };
        let window = TestWindow::new(FIXTURE_CLASS, false, initial)?;
        if let Some((_, _, parent)) = &ancestry {
            window.reparent(parent)?;
        }
        let native_before = Native::get(window.0, true)?;
        let child = Command::new(std::env::current_exe()?)
            .arg("--internal-takeover-recovery-probe")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut probe = Probe(child);
        let mut tx = probe.0.stdin.take().ok_or("隔离诊断输入缺失")?;
        tx.write_all(&(window.0 as u64).to_le_bytes())?;
        tx.write_all(&[u8::from(scenario == "unresponsive_parent")])?;
        drop(tx);
        let mut rx = probe.0.stdout.take().ok_or("隔离诊断输出缺失")?;
        let (seen, ready) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut data = [0; 5];
            let _ = seen.send(if rx.read_exact(&mut data).is_ok() && data[0] == 1 {
                u32::from_le_bytes(data[1..].try_into().expect("four-byte fixture guard PID"))
            } else {
                0
            });
        });
        let mut started = 0;
        pump_until(
            || {
                started = ready.try_recv().unwrap_or(0);
                started != 0
            },
            Duration::from_secs(5),
        )?;
        if is_visible(window.0) || names.lock().is_ok() {
            return Err("隔离隐藏或重复实例保护未生效".into());
        }
        if !unsafe { GetPropW(window.0, tag_property(false)) }.is_null() {
            return Err("隔离窗口错误地使用了正式恢复标记".into());
        }
        let done = names.event("Done", false)?;
        let mut replacement = None;
        let mut _orphan_bridge = None;
        let initial_handle = window.0;
        if orphaned {
            let helper = process(started, PROCESS_TERMINATE)?;
            own_image(&helper)?;
            if unsafe { TerminateProcess(helper.0, 1) } == 0 || !helper.wait(TIMEOUT) {
                return Err("未结束诊断自建守护进程".into());
            }
            probe.0.kill()?;
            let _ = probe.0.wait()?;
            let unrelated = TestWindow::new(FIXTURE_CLASS, false, false)?;
            if let Some((_, _, original_parent)) = &ancestry {
                // The original root remains, but an intermediate HWND now
                // separates the same tagged ListView from its original parent.
                let bridge = TestWindow::new(FIXTURE_CLASS, false, true)?;
                bridge.reparent(original_parent)?;
                window.reparent(&bridge)?;
                let after = Native::get(window.0, true)?;
                if unsafe { GetPropW(window.0, tag_property(true)) } as usize
                    != marker(probe.0.id(), initial)
                    || after.root != native_before.root
                    || after.parent == native_before.parent
                {
                    return Err("孤儿夹具未正确保留改挂窗口的接管标记".into());
                }
                _orphan_bridge = Some(bridge);
            }
            let desktop = unsafe { GetThreadDesktop(GetCurrentThreadId()) } as usize;
            let (completed, reply) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let result = (|| -> Result<_> {
                    if unsafe { SetThreadDesktop(desktop as HANDLE) } == 0 {
                        return Err(system_error());
                    }
                    request_restore_for(true)
                })()
                .map_err(|error| error.to_string());
                let _ = completed.send(result);
            });
            let mut result = None;
            pump_until(
                || {
                    result = reply.try_recv().ok();
                    result.is_some()
                },
                Duration::from_secs(4),
            )?;
            if !result.expect("restoration result received")?
                || is_visible(unrelated.0)
                || request_restore_for(true)?
            {
                return Err("孤儿恢复未识别原窗口，修改了替代窗口，或误报仍有会话".into());
            }
        } else if scenario == "replacement_window" {
            drop(window);
            replacement = Some(TestWindow::new(FIXTURE_CLASS, false, false)?);
        } else if scenario == "parent_crash" {
            probe.0.kill()?;
        } else if let Some((_, next_root, original_parent)) = &ancestry {
            if scenario == "reparent_original_visible" {
                window.reparent(next_root)?;
            } else {
                original_parent.reparent(next_root)?;
            }
            let after = Native::get(window.0, true)?;
            if !native_before.same_object()
                || after.root == native_before.root
                || (after.parent != native_before.parent)
                    != (scenario == "reparent_original_visible")
            {
                return Err("隔离夹具未保留原窗口身份或未正确改变宿主".into());
            }
        } else {
            names.event("Stop", false)?.signal()?;
        }
        if !orphaned {
            pump_until(
                || done.signaled() && probe.0.try_wait().is_ok_and(|v| v.is_some()),
                Duration::from_secs(7),
            )?;
        }
        if !orphaned && ancestry.is_some() && !probe.0.wait()?.success() {
            return Err("宿主变化后接管进程未确认恢复".into());
        }
        if let Some(new) = replacement {
            if is_visible(new.0) {
                return Err("替代窗口被错误修改".into());
            }
        } else if is_visible(initial_handle) != initial
            || !unsafe { GetPropW(initial_handle, tag_property(true)) }.is_null()
        {
            return Err("隔离窗口未恢复原可见状态".into());
        }
        drop(done);
        // A signaled Done may precede the helper's last CloseHandle.
        pump_until(
            || names.event("Stop", false).is_err(),
            Duration::from_secs(2),
        )?;
        cases.push(
            serde_json::json!({"scenario":scenario,"initial_visible":initial,"confirmed":true}),
        );
    }
    let a = TestWindow::new(FIXTURE_CLASS, false, false)?;
    let b = TestWindow::new(FIXTURE_CLASS, false, false)?;
    for (window, pid) in [(a.0, 1), (b.0, 2)] {
        if unsafe { SetPropW(window, tag_property(true), marker(pid, true) as HANDLE) } == 0 {
            return Err(system_error());
        }
    }
    if request_restore_for(true).is_ok() || is_visible(a.0) || is_visible(b.0) {
        return Err("恢复命令未安全拒绝不唯一的残留标记".into());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"scope":"offscreen fixture windows only", "cases":cases, "duplicate_rejected":true, "ambiguous_orphan_rejected":true,"separate_marker_namespace":true})
        )?
    );
    Ok(())
}

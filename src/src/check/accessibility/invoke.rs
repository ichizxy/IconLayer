//! Only this run's shortcut can pass the single-use UIA permit. The normal
//! Shell path independently checks and pins its identity again at dispatch.
use super::*;
use crate::fixture;
use std::os::windows::{ffi::OsStringExt, io::FromRawHandle};
use windows::core::{HSTRING, PWSTR};

// Only a live check arms its exclusive preview-shell directory. The receiver
// publishes its PID-specific event *before* creating the receipt; a file or
// stale command line alone cannot arm a preview or authorize a process lookup.
pub(crate) struct WitnessAck(OwnedHandle);

impl WitnessAck {
    fn name(dir: &Path, pid: u32) -> AppResult<HSTRING> {
        let run = dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("invalid witness directory")?;
        Ok(HSTRING::from(format!(r"Local\IconLayer.UIA.{run}.{pid}")))
    }

    fn create(dir: &Path, pid: u32) -> AppResult<Self> {
        let name = Self::name(dir, pid)?;
        unsafe {
            SetLastError(ERROR_SUCCESS);
            let event = CreateEventW(None, true, false, &name).map_err(error)?;
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            let owned = OwnedHandle::from_raw_handle(event.0);
            verify!(!exists);
            Ok(Self(owned))
        }
    }

    fn open(dir: &Path, pid: u32) -> AppResult<Option<Self>> {
        let name = Self::name(dir, pid)?;
        unsafe {
            match OpenEventW(EVENT_MODIFY_STATE, false, &name) {
                Ok(event) => Ok(Some(Self(OwnedHandle::from_raw_handle(event.0)))),
                Err(e) if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() => Ok(None),
                Err(e) => Err(error(e)),
            }
        }
    }

    pub(crate) fn receiver(dir: &Path) -> AppResult<Option<Self>> {
        if Self::open(dir, 0)?.is_none() {
            return Ok(None);
        }
        Self::create(dir, std::process::id()).map(Some)
    }

    pub(crate) fn wait(self) -> AppResult<()> {
        verify!(
            unsafe { WaitForSingleObject(HANDLE(self.0.as_raw_handle()), 5000) } == WAIT_OBJECT_0
        );
        Ok(())
    }
}

fn joined(pid: u32, exe: &Path) -> AppResult<()> {
    verify!(pid != 0);
    let dir = exe.parent().ok_or("missing witness directory")?;
    let ack = WitnessAck::open(dir, pid)?.ok_or("missing live witness")?;
    unsafe {
        let process = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
        .map_err(error)?;
        let _handle = OwnedHandle::from_raw_handle(process.0);
        let mut image = vec![0u16; 32768];
        let mut n = image.len() as u32;
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            PWSTR(image.as_mut_ptr()),
            &mut n,
        )
        .map_err(error)?;
        verify!(std::ffi::OsString::from_wide(&image[..n as usize]) == exe.as_os_str());
        verify!(WaitForSingleObject(process, 0) == WAIT_TIMEOUT);
        SetEvent(HANDLE(ack.0.as_raw_handle())).map_err(error)?;
        verify!(WaitForSingleObject(process, 2000) == WAIT_OBJECT_0);
        let mut code = 0;
        GetExitCodeProcess(process, &mut code).map_err(error)?;
        println!(
            r#"{{"access":"witness_exit","pid":{pid},"image_match":true,"live_at_ack":true,"exit":{code}}}"#
        );
        verify!(code == 0);
    }
    Ok(())
}

fn reports(dir: &Path) -> AppResult<Vec<u32>> {
    let mut pids = Vec::new();
    for file in fs::read_dir(dir).map_err(io)? {
        let file = file.map_err(io)?;
        let name = file.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_prefix("回执-"))
            .and_then(|s| s.strip_suffix(".txt"))
        {
            pids.push(id.parse().map_err(|_| "invalid receipt PID")?);
        }
    }
    Ok(pids)
}

pub(super) fn check(p: &Probe, items: &Path) -> AppResult<()> {
    let dir = fixture::fresh_dir("preview-shell")?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let (exe, _) = fixture::receipt(&dir)?;
    let link = items.join("见证.lnk");
    verify!(!link.exists());
    fixture::shortcut(&link, &exe, &dir)?;
    fixture::witness::arm(&exe, &link, &dir)?;
    let _pins = fixture::witness::gate(link.as_os_str())?;
    verify!(
        fs::read(&exe).map_err(io)?
            == fs::read(std::env::current_exe().map_err(io)?).map_err(io)?
    );
    key(p, VK_F5, false)?;
    let (index, generation) = {
        let s = p.window.state.borrow();
        let index = s
            .items()
            .iter()
            .position(|item| item.source == link.as_os_str())
            .ok_or("missing witness icon")?;
        (index, s.sync_status().0)
    };
    verify!(reports(&dir)?.is_empty());
    verify!(WitnessAck::receiver(&dir)?.is_none());
    let armed = WitnessAck::create(&dir, 0)?;
    verify!(matches!(joined(std::process::id(), &exe), Err(e) if e == "missing live witness"));
    PLAN.with_borrow_mut(|slot| {
        if let Some(plan) = slot {
            plan.invoke = Some((index, generation));
        }
    });
    // The same permit spans both states. A buggy provider must not get
    // credit for a rejection caused by a separate test-only action filter.
    publish_tree(p, "available")?;
    let hwnd = p.window.hwnd;
    let selected = p.selected();
    verify!(!selected.contains(&index) && unsafe { IsWindowEnabled(hwnd) }.as_bool());
    unsafe {
        let _ = EnableWindow(hwnd, false);
    }
    let disabled = !unsafe { IsWindowEnabled(hwnd) }.as_bool();
    let observed = inspect("disabled", &address(hwnd));
    let unchanged = p.selected() == selected;
    let requests =
        PLAN.with_borrow(|slot| slot.as_ref().map_or(usize::MAX, |p| p.witness_requests));
    thread::sleep(Duration::from_millis(200));
    let premature = reports(&dir)?;
    for &pid in &premature {
        joined(pid, &exe)?;
    }
    unsafe {
        let _ = EnableWindow(hwnd, true);
    }
    println!(
        r#"{{"access":"disabled_owner","native_disabled":{disabled},"selection_unchanged":{unchanged},"requests":{requests},"receipts":{}}}"#,
        premature.len()
    );
    observed?;
    verify!(disabled && unchanged && requests == 0 && premature.is_empty());
    verify!(unsafe { IsWindowEnabled(hwnd) }.as_bool());
    let observed = inspect("invoke", &address(hwnd));
    // A UIA call may return before the dispatched action has completed.
    // Finish observing the generated recipient even if a client assertion failed.
    let end = Instant::now() + Duration::from_secs(3);
    let pids = loop {
        let pids = reports(&dir)?;
        if !pids.is_empty() {
            break pids;
        }
        if Instant::now() >= end {
            return Err("missing Invoke receipt".into());
        }
        let mut msg = MSG::default();
        unsafe {
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                verify!(msg.message != WM_QUIT);
                DispatchMessageW(&msg);
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        }
    };
    for &pid in &pids {
        joined(pid, &exe)?;
    }
    thread::sleep(Duration::from_millis(200));
    verify!(pids.len() == 1 && reports(&dir)? == pids);
    verify!(WitnessAck::open(&dir, pids[0])?.is_none());
    drop(armed);
    verify!(WitnessAck::receiver(&dir)?.is_none());
    println!(
        r#"{{"access":"witness_guard","unarmed_before":true,"unarmed_after":true,"unregistered_pid_refused":true,"ack_closed":true}}"#
    );
    observed?;
    p.no_error()?;
    verify!(p.selected() == [index] && p.frame(index).focused && unsafe { GetFocus() } == hwnd);
    p.capture("invoke.png")?;
    verify!(PLAN.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|p| p.invoke.is_none() && p.unexpected == 0)
    }));
    let pid = pids[0];
    let report = format!("回执-{pid}.txt");
    let received = fs::read_to_string(dir.join(&report)).map_err(io)?;
    verify!(
        received
            == format!(
                "cwd={dir:?}\nargv[0]={:?}\nargv[1]={:?}\n",
                "--启动", "带 空格"
            )
    );
    let evidence = dir
        .file_name()
        .ok_or("missing witness folder")?
        .to_string_lossy();
    println!(
        r#"{{"access":"invoke","status":"pass","expected":"one pinned link, one receipt, exact cwd and two arguments","actual":{{"dispatches":1,"receipts":1,"cwd_match":true,"args_match":true,"pid":{pid},"exited":true}},"evidence":"target/{evidence}/{report}"}}"#
    );
    Ok(())
}

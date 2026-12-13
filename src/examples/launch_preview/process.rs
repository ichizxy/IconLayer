//! A separate non-input desktop and job. Limit inheritance to two
//! log handles, constrain window discovery to the launched PID, and join
//! the private worker before releasing the desktop.
use super::*;
use std::{
    ffi::{OsString, c_void},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{
            Com::*, StationsAndDesktops::*, SystemInformation::GetSystemDirectoryW, Threading::*,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HSTRING, PWSTR},
};

// JobObjects is not among the application's windows-rs features.
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attr: *const c_void, name: *const u16) -> HANDLE;
    fn IsProcessInJob(process: HANDLE, job: HANDLE, answer: *mut BOOL) -> BOOL;
    fn QueryInformationJobObject(
        job: HANDLE,
        kind: i32,
        buf: *mut c_void,
        len: u32,
        used: *mut u32,
    ) -> BOOL;
    fn TerminateJobObject(job: HANDLE, code: u32) -> BOOL;
}

// JOBOBJECT_BASIC_ACCOUNTING_INFORMATION
#[repr(C)]
#[derive(Default)]
struct Accounting {
    times: [i64; 4],
    page_faults: u32,
    total: u32,
    active: u32,
    terminated: u32,
}

#[repr(C)]
#[derive(Default)]
struct Members {
    assigned: u32,
    returned: u32,
    pids: [usize; 2],
}

fn image(process: HANDLE) -> Test<OsString> {
    let mut path = [0u16; 1024];
    let mut n = path.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut n,
        )?;
    }
    Ok(OsString::from_wide(&path[..n as usize]))
}

fn non_input(desk: HDESK) -> Test<()> {
    let mut active = 1u32;
    unsafe {
        GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_IO,
            Some((&raw mut active).cast()),
            size_of_val(&active) as u32,
            None,
        )?;
    }
    require!(active == 0, "refusing input desktop");
    Ok(())
}

pub(super) fn private(work: impl FnOnce(&str) -> Test<()> + Send) -> Test<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        let name = format!("IL-Launch-{:?}", CoCreateGuid()?);
        let rights = DESKTOP_READOBJECTS.0
            | DESKTOP_WRITEOBJECTS.0
            | DESKTOP_ENUMERATE.0
            | DESKTOP_CREATEWINDOW.0
            | DESKTOP_CREATEMENU.0;
        let desktop = CreateDesktopW(
            &HSTRING::from(&name),
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            rights,
            None,
        )?;
        let raw = desktop.0 as usize;
        let result = thread::scope(|s| {
            s.spawn(move || {
                let desk = HDESK(raw as _);
                non_input(desk)?;
                SetThreadDesktop(desk)?;
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let result = work(&name);
                CoUninitialize();
                result
            })
            .join()
        });
        CloseDesktop(desktop)?;
        result.map_err(|_| "private worker panicked")?
    }
}

fn environment(root: &Path) -> Vec<u16> {
    let mut vars: Vec<_> = env::vars_os()
        .filter(|(k, _)| {
            !["ICON_LAYER_TEST_ROOT", "TEMP", "TMP"]
                .iter()
                .any(|key| k.eq_ignore_ascii_case(key))
        })
        .collect();
    for (key, path) in [
        ("ICON_LAYER_TEST_ROOT", root.to_owned()),
        ("TEMP", root.join("cwd")),
        ("TMP", root.join("cwd")),
    ] {
        vars.push((OsString::from(key), path.into_os_string()));
    }
    vars.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    let mut out = Vec::new();
    for (mut k, v) in vars {
        k.push("=");
        k.push(v);
        out.extend(k.encode_wide());
        out.push(0)
    }
    out.push(0);
    out
}

fn log_file(path: &Path) -> Test<OwnedHandle> {
    let file = File::create_new(path)?;
    unsafe {
        let me = GetCurrentProcess();
        let mut copy = HANDLE::default();
        DuplicateHandle(
            me,
            HANDLE(file.as_raw_handle()),
            me,
            &mut copy,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )?;
        Ok(OwnedHandle::from_raw_handle(copy.0))
    }
}

pub(super) struct Child {
    pub pid: u32,
    tid: u32,
    process: OwnedHandle,
    job: OwnedHandle,
    console: Option<(u32, OwnedHandle)>,
    deadline: Option<thread::JoinHandle<()>>,
    finished: bool,
}

impl Child {
    fn handle(&self) -> HANDLE {
        HANDLE(self.process.as_raw_handle())
    }

    pub fn start(batch: &Batch, desk: &str, case: &str, entry: sta::Entry) -> Test<Self> {
        let out = log_file(&batch.folder.join(format!("{case}.stdout")))?;
        let err = log_file(&batch.folder.join(format!("{case}.stderr")))?;
        let streams = [HANDLE(out.as_raw_handle()), HANDLE(err.as_raw_handle())];
        let mut cmd: Vec<_> = format!(
            "\"{}\"{}{}\0",
            batch.exe.display(),
            if entry.flag().is_empty() { "" } else { " " },
            entry.flag()
        )
        .encode_utf16()
        .collect();
        let mut desktop: Vec<_> = desk.encode_utf16().chain([0]).collect();
        let vars = environment(&batch.root);
        unsafe {
            let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if handle.is_invalid() {
                return Err(std::io::Error::last_os_error().into());
            }
            let job = OwnedHandle::from_raw_handle(handle.0);
            let mut size = 0;
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut size);
            let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 2, None, &mut size)?;
            let si = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    lpDesktop: PWSTR(desktop.as_mut_ptr()),
                    hStdOutput: streams[0],
                    hStdError: streams[1],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let mut pi = PROCESS_INFORMATION::default();
            let launched = UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                Some((&raw const handle).cast()),
                size_of_val(&handle),
                None,
                None,
            )
            .and_then(|_| {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                    Some(streams.as_ptr().cast()),
                    size_of_val(&streams),
                    None,
                    None,
                )
            })
            .and_then(|_| {
                CreateProcessW(
                    &HSTRING::from(batch.exe.as_path()),
                    Some(PWSTR(cmd.as_mut_ptr())),
                    None,
                    None,
                    true,
                    EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                    Some(vars.as_ptr().cast()),
                    &HSTRING::from(batch.root.join("cwd").as_path()),
                    &si.StartupInfo,
                    &mut pi,
                )
            });
            DeleteProcThreadAttributeList(list);
            launched?;
            let mut child = Self {
                pid: pi.dwProcessId,
                tid: pi.dwThreadId,
                process: OwnedHandle::from_raw_handle(pi.hProcess.0),
                job,
                console: None,
                deadline: None,
                finished: false,
            };
            CloseHandle(pi.hThread)?;
            // PrintWindow and external UIA calls can block on the client. Only
            // this newly created job may be reclaimed, never a PID lookup.
            let process = child.process.try_clone()?;
            let job = child.job.try_clone()?;
            child.deadline = Some(thread::spawn(move || {
                if WaitForSingleObject(HANDLE(process.as_raw_handle()), 60_000) == WAIT_TIMEOUT {
                    let _ = TerminateJobObject(HANDLE(job.as_raw_handle()), 124);
                }
            }));
            require!(
                image(child.handle())? == batch.exe.as_os_str(),
                "process image mismatch"
            );
            Ok(child)
        }
    }

    // A console image started with CREATE_NO_WINDOW can have a headless
    // system console host. Never allow a second app or an unverified helper.
    pub fn identify(&mut self, hwnd: HWND, log: &mut File) -> Test<()> {
        let mut list = Members::default();
        let job = HANDLE(self.job.as_raw_handle());
        unsafe {
            QueryInformationJobObject(
                job,
                3,
                (&raw mut list).cast(),
                size_of_val(&list) as u32,
                std::ptr::null_mut(),
            )
            .ok()?;
            require!(
                list.assigned == list.returned && (1..=2).contains(&list.returned),
                "unknown job members"
            );
            let ids = &list.pids[..list.returned as usize];
            require!(
                ids.contains(&(self.pid as usize)),
                "preview not in private job"
            );
            for &id in ids {
                let pid = u32::try_from(id)?;
                if pid == self.pid {
                    continue;
                }
                let handle = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )?;
                let lease = OwnedHandle::from_raw_handle(handle.0);
                let mut member = BOOL(0);
                IsProcessInJob(handle, job, &mut member).ok()?;
                require!(member.as_bool(), "stale job member");
                let mut system = [0u16; 1024];
                let n = GetSystemDirectoryW(Some(&mut system)) as usize;
                require!(
                    n > 0 && n < system.len(),
                    "missing Windows system directory"
                );
                let expected = PathBuf::from(OsString::from_wide(&system[..n])).join("conhost.exe");
                let matched = image(handle)?.eq_ignore_ascii_case(expected.as_os_str());
                writeln!(
                    log,
                    r#"{{"pid":{},"helper_pid":{pid},"in_job":true,"system_conhost":{matched}}}"#,
                    self.pid
                )?;
                require!(matched, "unrecognized job member");
                self.console = Some((pid, lease));
            }
        }
        self.verify(hwnd)
    }

    fn windows(&self) -> Test<Vec<HWND>> {
        struct Query {
            pid: u32,
            helper: Option<u32>,
            visited: bool,
            visible: Vec<HWND>,
            unexpected: bool,
        }
        unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> BOOL {
            let query = unsafe { &mut *(data.0 as *mut Query) };
            query.visited = true;
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(window, Some(&mut pid));
                if query.helper == Some(pid) && IsWindowVisible(window).as_bool() {
                    query.unexpected = true;
                }
                if pid == query.pid {
                    let mut buf = [0u16; 64];
                    let n = GetClassNameW(window, &mut buf);
                    let class = String::from_utf16_lossy(&buf[..n as usize]);
                    if class == "RustIconLayer.Surface" {
                        query.unexpected = true
                    }
                    if IsWindowVisible(window).as_bool() {
                        if class == "RustIconLayer.Preview" {
                            query.visible.push(window)
                        } else {
                            query.unexpected = true
                        }
                    }
                }
            }
            BOOL(1)
        }
        let mut query = Query {
            pid: self.pid,
            helper: self.console.as_ref().map(|(id, _)| *id),
            visited: false,
            visible: vec![],
            unexpected: false,
        };
        unsafe {
            let desk = GetThreadDesktop(GetCurrentThreadId())?;
            non_input(desk)?;
            // A brand-new private desktop can have no windows yet. This
            // returns FALSE with no callback and no Win32 error. Only the
            // startup poll tolerates an empty result; verify() still fails.
            SetLastError(ERROR_SUCCESS);
            if let Err(e) =
                EnumDesktopWindows(Some(desk), Some(visit), LPARAM((&raw mut query) as isize))
                && (query.visited || e.code() != S_OK)
            {
                return Err(format!("private window enumeration: {e}").into());
            }
        }
        require!(
            !query.unexpected && query.visible.len() <= 1,
            "unexpected layer or visible window"
        );
        Ok(query.visible)
    }

    pub fn preview(&self) -> Test<HWND> {
        let deadline = Instant::now() + Duration::from_secs(12);
        while Instant::now() < deadline {
            require!(
                unsafe { WaitForSingleObject(self.handle(), 0) } == WAIT_TIMEOUT,
                "preview exited during startup"
            );
            if let [hwnd] = self.windows()?.as_slice() {
                return Ok(*hwnd);
            }
            thread::sleep(Duration::from_millis(40));
        }
        Err("preview did not become visible".into())
    }

    pub fn verify(&self, hwnd: HWND) -> Test<()> {
        require!(
            unsafe { WaitForSingleObject(self.handle(), 0) } == WAIT_TIMEOUT
                && self.windows()? == [hwnd],
            "not the owned private preview"
        );
        Ok(())
    }

    pub fn send(&self, hwnd: HWND, msg: u32, w: usize) -> Test<()> {
        self.verify(hwnd)?;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                WPARAM(w),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                3000,
                None,
            )
        };
        require!(ok.0 != 0, "preview message timed out");
        Ok(())
    }

    pub fn close(mut self, hwnd: HWND, log: &mut File) -> Test<()> {
        self.send(hwnd, WM_CLOSE, 0)?;
        unsafe {
            require!(
                WaitForSingleObject(self.handle(), 10000) == WAIT_OBJECT_0,
                "preview failed to exit"
            );
            let mut code = 0;
            GetExitCodeProcess(self.handle(), &mut code)?;
            if let Some((pid, handle)) = &self.console {
                let gone =
                    WaitForSingleObject(HANDLE(handle.as_raw_handle()), 3000) == WAIT_OBJECT_0;
                writeln!(
                    log,
                    r#"{{"helper_pid":{pid},"visible_on_private_desktop":false,"exited":{gone}}}"#
                )?;
                require!(gone, "console helper did not exit");
            }
            let Accounting { total, active, .. } = self.counts()?;
            self.finished = active == 0;
            let gone = !IsWindow(Some(hwnd)).as_bool();
            writeln!(
                log,
                r#"{{"pid":{},"exit":{code},"process_count":{total},"active":{active},"window_closed":{gone}}}"#,
                self.pid
            )?;
            require!(
                code == 0 && gone && total == 1 + u32::from(self.console.is_some()) && active == 0,
                "unexpected exit or process tree"
            );
        }
        Ok(())
    }

    fn counts(&self) -> Test<Accounting> {
        let mut counts = Accounting::default();
        unsafe {
            QueryInformationJobObject(
                HANDLE(self.job.as_raw_handle()),
                1,
                (&raw mut counts).cast(),
                size_of_val(&counts) as u32,
                std::ptr::null_mut(),
            )
            .ok()?;
        }
        Ok(counts)
    }

    // These four existing checks have their own interaction drivers. Observe
    // their (often hidden) main STA on our desktop; send no messages at all.
    pub fn wait_check(mut self, ole: bool, log: &mut File) -> Test<u32> {
        struct Probe {
            pid: u32,
            tid: u32,
            class: &'static str,
            hwnd: HWND,
        }
        unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
            let p = unsafe { &mut *(data.0 as *mut Probe) };
            let mut pid = 0;
            if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == p.tid && pid == p.pid {
                let mut buf = [0u16; 64];
                let n = unsafe { GetClassNameW(hwnd, &mut buf) };
                if String::from_utf16_lossy(&buf[..n as usize]) == p.class {
                    p.hwnd = hwnd
                }
            }
            BOOL(1)
        }
        let mut probe = Probe {
            pid: self.pid,
            tid: self.tid,
            class: if ole {
                "Button"
            } else {
                "RustIconLayer.Preview"
            },
            hwnd: HWND::default(),
        };
        unsafe {
            let desk = GetThreadDesktop(GetCurrentThreadId())?;
            non_input(desk)?;
            let deadline = Instant::now() + Duration::from_secs(10);
            while probe.hwnd.is_invalid() && WaitForSingleObject(self.handle(), 15) == WAIT_TIMEOUT
            {
                SetLastError(ERROR_SUCCESS);
                if let Err(e) =
                    EnumDesktopWindows(Some(desk), Some(visit), LPARAM((&raw mut probe) as isize))
                    && e.code() != S_OK
                {
                    return Err(e.into());
                }
                require!(Instant::now() < deadline, "could not verify private STA");
            }
            writeln!(
                log,
                r#"{{"pid":{},"tid":{},"private_window":{},"expected_class":"{}","input_desktop":false}}"#,
                self.pid, self.tid, probe.hwnd.0 as usize, probe.class
            )?;
            require!(
                WaitForSingleObject(self.handle(), 60_000) == WAIT_OBJECT_0,
                "STA timeout"
            );
            let mut code = 0;
            GetExitCodeProcess(self.handle(), &mut code)?;
            let end = Instant::now() + Duration::from_secs(3);
            let mut counts = self.counts()?;
            while counts.active != 0 && Instant::now() < end {
                thread::sleep(Duration::from_millis(20));
                counts = self.counts()?;
            }
            self.finished = counts.active == 0;
            writeln!(
                log,
                r#"{{"pid":{},"exit":{code},"process_count":{},"active":{}}}"#,
                self.pid, counts.total, counts.active
            )?;
            require!(
                self.finished && !probe.hwnd.is_invalid() && !IsWindow(Some(probe.hwnd)).as_bool(),
                "missing private HWND or active worker"
            );
            Ok(code)
        }
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            if !self.finished {
                let _ = TerminateJobObject(HANDLE(self.job.as_raw_handle()), 124);
                let _ = WaitForSingleObject(self.handle(), 5000);
            }
            if let Some(deadline) = self.deadline.take() {
                let _ = deadline.join();
            }
        }
    }
}

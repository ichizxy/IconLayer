//! A thread-only desktop cannot own the lifetime of helper windows that
//! outlive their creating STA. Start the *entire* fixture on a unique
//! non-input desktop, then close it only after the exact child has exited.
use super::PRIVATE;
use crate::{
    AppResult,
    check::{capacity, perf, sync},
    session::isolate,
    shell::{Apartment, error, shutdown},
    window,
};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::CoCreateGuid, StationsAndDesktops::*, Threading::*},
    },
    core::{HSTRING, PWSTR},
};

pub(crate) const WORKER: &str = "--check-sync-worker";
pub(crate) const FILES: &str = "--check-operations-worker";
pub(crate) const WRITE: &str = "--check-layout-write";
pub(crate) const RELOAD: &str = "--check-layout-reload";
pub(crate) const RECOVER: &str = "--check-layout-recover";
pub(crate) const DENSE: &str = "--check-layout-dense";
pub(crate) const PREVIEWS: &str = "--check-layout-owners";
pub(crate) const PEER: &str = "--check-layout-peer";
pub(crate) const INPUT: &str = "--check-input-worker";
pub(crate) const LABELS: &str = "--check-dense-labels-worker";
pub(crate) const LABEL_CLIENT: &str = "--check-dense-labels-client";
pub(crate) const SINGLE: &str = "--check-input-single-worker";
pub(crate) const ACCESS: &str = "--check-accessibility-host";
pub(crate) const CLIENT: &str = "--check-accessibility-client";
pub(crate) const VISUAL: &str = "--check-visual-worker";
pub(crate) const COMPARE: &str = "--check-compare-worker";
pub(crate) const RECOVERY: &str = "--check-recovery-worker";
pub(crate) const TRIAL: &str = "--check-trial-worker";
pub(crate) const DND: &str = "--check-dnd-trial-worker";
pub(crate) const TRANSFER: &str = "--check-desktop-transfer-worker";
pub(crate) const NO_OVERLAY: &str = "--check-visual-no-overlay-worker";

#[derive(Clone, Copy)]
pub(crate) struct Worker {
    pub flag: &'static str,
    action: WorkerAction,
}

#[derive(Clone, Copy)]
enum WorkerAction {
    Run(fn(&str, &str) -> AppResult<()>),
    Perf(&'static perf::Job),
}

fn worker(flag: &'static str, run: fn(&str, &str) -> AppResult<()>) -> Worker {
    Worker {
        flag,
        action: WorkerAction::Run(run),
    }
}

// A registered worker is both a standalone CLI entry and its child handler.
// All handlers run only after startup_desktop, COM and isolation checks.
pub(crate) fn workers() -> impl Iterator<Item = Worker> {
    let visual = |_: &str, flag: &str| crate::check::visual::run(flag == NO_OVERLAY);
    let input = |_: &str, flag: &str| crate::check::input::run(flag == SINGLE);
    let reader = |name: &str, flag: &str| {
        crate::check::accessibility::client(&folder(name)?, flag == LABEL_CLIENT)
    };
    let layout = |name: &str, flag: &str| crate::check::layout::run(&folder(name)?, flag);
    [
        worker(FILES, |_, _| {
            crate::operations::check().and_then(|()| crate::check::operations::run())
        }),
        worker(WORKER, |_, _| sync::run()),
        worker(COMPARE, |_, _| crate::check::compare(false)),
        worker(RECOVERY, |_, _| crate::live::check_recovery()),
        worker(TRIAL, |_, _| crate::live::trial::check()),
        worker(DND, |_, _| crate::ole::trial::check()),
        worker(TRANSFER, |_, _| crate::ole::desktop_folder_round_trip()),
        worker(VISUAL, visual),
        worker(NO_OVERLAY, visual),
        worker(INPUT, input),
        worker(SINGLE, input),
        worker(LABELS, |name, _| {
            crate::check::input::dense::run(&folder(name)?, || launch(name, LABEL_CLIENT))
        }),
        worker(ACCESS, |name, _| {
            crate::check::accessibility::host(&folder(name)?, || launch(name, CLIENT))
        }),
        worker(CLIENT, reader),
        worker(LABEL_CLIENT, reader),
        worker(WRITE, layout),
        worker(RELOAD, layout),
        worker(RECOVER, layout),
        worker(DENSE, layout),
        worker(PREVIEWS, |name, _| {
            crate::check::layout::previews::owners(&folder(name)?, || {
                let peer = launch(name, PEER)?;
                match wait(peer, "previews", 12_000)? {
                    (0, false) => Ok(()),
                    (code, _) => Err(format!("并行预览子进程退出码 {code}")),
                }
            })
        }),
        worker(PEER, |name, _| {
            crate::check::layout::previews::peer(&folder(name)?)
        }),
    ]
    .into_iter()
    .chain(
        capacity::WORKERS
            .map(|flag| worker(flag, |name, flag| capacity::run(&folder(name)?, flag))),
    )
    .chain(perf::JOBS.iter().map(|job| Worker {
        flag: job.worker,
        action: WorkerAction::Perf(job),
    }))
}

const PREFIX: &str = "IconLayer-Sync-";

fn desktop_id(name: &str) -> AppResult<&str> {
    let id = name.strip_prefix(PREFIX).ok_or("私有桌面标识无效")?;
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
    {
        return Err("私有桌面标识无效".into());
    }
    Ok(id)
}

fn folder(name: &str) -> AppResult<std::path::PathBuf> {
    let id = desktop_id(name)?;
    Ok(crate::fixture::target()?.join(format!("layout-{id}")))
}

fn perf_root(name: &str) -> AppResult<std::path::PathBuf> {
    // Same validated GUID as this private desktop. No paths from argv.
    let id = desktop_id(name)?;
    Ok(crate::fixture::target()?.join(format!("sync-{id}")))
}

fn startup_desktop() -> AppResult<Option<String>> {
    // Even a manual invocation of the internal switch must never open
    // a preview or initialize Shell on the input desktop.
    let name = unsafe {
        let mut startup = STARTUPINFOW::default();
        GetStartupInfoW(&mut startup);
        let expected = startup.lpDesktop;
        if expected.is_null()
            || !expected
                .as_wide()
                .starts_with(&PREFIX.encode_utf16().collect::<Vec<_>>())
        {
            return Ok(None);
        }
        let d = HANDLE(GetThreadDesktop(GetCurrentThreadId()).map_err(error)?.0);
        let mut active = 1u32;
        let mut actual = [0u16; 128];
        GetUserObjectInformationW(
            d,
            UOI_IO,
            Some((&raw mut active).cast()),
            size_of_val(&active) as u32,
            None,
        )
        .map_err(error)?;
        GetUserObjectInformationW(
            d,
            UOI_NAME,
            Some(actual.as_mut_ptr().cast()),
            size_of_val(&actual) as u32,
            None,
        )
        .map_err(error)?;
        if active != 0 || actual.split(|&c| c == 0).next() != Some(expected.as_wide()) {
            return Err("拒绝输入桌面或不匹配的桌面".into());
        }
        String::from_utf16(expected.as_wide()).map_err(|_| "桌面名称无效")?
    };
    Ok(Some(name))
}

pub(crate) fn child(entry: Worker) -> AppResult<()> {
    let worker = entry.flag;
    let name = startup_desktop()?.ok_or("缺少私有桌面")?;
    trace_teardown(worker);
    if matches!(worker, DND | TRANSFER) {
        desktop_id(&name)?; // require the launcher's exact GUID form
    }
    // These two clients are joined by the accessibility host, not wait().
    // Announce from the client so its host can start supervising immediately.
    match worker {
        LABEL_CLIENT => private_process("labels_reader", std::process::id()),
        CLIENT => private_process("accessibility", std::process::id()),
        _ => {}
    }
    let apartment = Apartment::enter()?;
    isolate();
    PRIVATE.set(true);
    let class = if matches!(entry.action, WorkerAction::Perf(_))
        || matches!(worker, RECOVERY | TRIAL | DND)
    {
        "Surface"
    } else {
        "Preview"
    };
    println!(
        r#"{{"scope":"owned_non_input_desktop","window":"RustIconLayer.{class}","global_input":false}}"#
    );
    let result = window::outcome(match entry.action {
        WorkerAction::Run(run) => run(&name, worker),
        WorkerAction::Perf(job) => perf::child(job, &perf_root(&name)?),
    });
    shutdown::stage("test_returned");
    drop(apartment);
    shutdown::stage("apartment_left");
    result
}

// Inherit only the two log streams; no desktop, file or process handles.
fn stream(io: &impl AsRawHandle) -> AppResult<OwnedHandle> {
    unsafe {
        let me = GetCurrentProcess();
        let mut copy = HANDLE::default();
        DuplicateHandle(
            me,
            HANDLE(io.as_raw_handle()),
            me,
            &mut copy,
            0,
            true,
            DUPLICATE_SAME_ACCESS,
        )
        .map_err(error)?;
        Ok(OwnedHandle::from_raw_handle(copy.0))
    }
}

fn private_process(area: &str, pid: u32) {
    println!(r#"{{"{area}":"private_process","pid":{pid}}}"#);
}

fn launch(name: &str, worker: &str) -> AppResult<OwnedHandle> {
    let exe = HSTRING::from(
        std::env::current_exe()
            .map_err(|_| "无法定位验证程序")?
            .as_os_str(),
    );
    let mut command: Vec<u16> = format!("icon-layer.exe {worker}\0")
        .encode_utf16()
        .collect();
    let mut desktop: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let out = stream(&std::io::stdout())?;
    let err = stream(&std::io::stderr())?;
    let streams = [HANDLE(out.as_raw_handle()), HANDLE(err.as_raw_handle())];
    unsafe {
        let mut bytes = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut bytes);
        let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut bytes).map_err(error)?;
        let init = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdOutput: streams[0],
                hStdError: streams[1],
                lpDesktop: PWSTR(desktop.as_mut_ptr()),
                ..Default::default()
            },
            lpAttributeList: list,
        };
        let mut process = PROCESS_INFORMATION::default();
        let spawn = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(streams.as_ptr().cast()),
            size_of_val(&streams),
            None,
            None,
        )
        .and_then(|()| {
            CreateProcessW(
                &exe,
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT,
                None,
                None,
                &init.StartupInfo,
                &mut process,
            )
        });
        DeleteProcThreadAttributeList(list);
        spawn.map_err(error)?;
        let _ = CloseHandle(process.hThread);
        Ok(OwnedHandle::from_raw_handle(process.hProcess.0))
    }
}

// Read peak RSS while the worker still has an address space. No sampling
// thread; a stuck worker is measured by its launcher before termination.
#[cfg(test)]
fn unit_usage(process: HANDLE, stage: &str) -> String {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut mem = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    unsafe {
        let pid = GetProcessId(process);
        let cpu = GetProcessTimes(
            process,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut kernel,
            &mut user,
        )
        .map(|()| ((ticks(kernel) + ticks(user)) / 10).to_string())
        .unwrap_or_else(|_| "null".into());
        let peak = GetProcessMemoryInfo(process, &raw mut mem, mem.cb)
            .map(|()| mem.PeakWorkingSetSize.to_string())
            .unwrap_or_else(|_| "null".into());
        format!(
            r#"{{"unit":"worker_usage","stage":"{stage}","pid":{pid},"cpu_us":{cpu},"peak_working_set_bytes":{peak}}}"#
        )
    }
}

fn wait(child: OwnedHandle, area: &str, timeout_ms: u32) -> AppResult<(u32, bool)> {
    let process = HANDLE(child.as_raw_handle());
    let started = std::time::Instant::now();
    unsafe {
        let status = WaitForSingleObject(process, timeout_ms);
        let pid = GetProcessId(process);
        let timeout = status == WAIT_TIMEOUT;
        #[cfg(test)]
        let mut usage = None;
        // A log pipe can block or break. Keep all launcher output, including
        // shutdown::stage's flush, after a signalled wait on this exact child.
        let reaped = if status != WAIT_OBJECT_0 {
            let wait_ms = started.elapsed().as_millis();
            let stage = if timeout {
                "timeout_124"
            } else {
                "wait_failed"
            };
            #[cfg(test)]
            {
                usage = Some(unit_usage(process, stage));
            }
            let reap = std::time::Instant::now();
            // The child can exit between the timeout and TerminateProcess.
            // Always check the same handle for a signal, even on that race.
            let termination = TerminateProcess(process, 124);
            if WaitForSingleObject(process, 3000) != WAIT_OBJECT_0 {
                let reason = termination.err().map(error).unwrap_or_default();
                return Err(format!(
                    r#"私有检查进程未回收：{pid} {reason}
{{"{area}":"reap_failed","pid":{pid},"stage":"{stage}"}}"#
                ));
            }
            Some((stage, wait_ms, reap.elapsed().as_micros()))
        } else {
            None
        };
        #[cfg(test)]
        let joined_us = started.elapsed().as_micros();
        private_process(area, pid);
        if let Some((stage, wait_ms, reap_us)) = reaped {
            println!(
                r#"{{"{area}":"{stage}","pid":{pid},"limit_ms":{timeout_ms},"wait_ms":{wait_ms}}}"#
            );
            shutdown::stage(stage);
            #[cfg(test)]
            if let Some(usage) = usage {
                println!("{usage}");
            }
            println!(r#"{{"{area}":"worker_reaped","pid":{pid},"reap_us":{reap_us}}}"#);
            if !timeout {
                return Err("等待私有检查进程失败".into());
            }
        }
        let mut code = 0;
        GetExitCodeProcess(process, &mut code).map_err(error)?;
        #[cfg(test)]
        println!(r#"{{"unit":"worker_join","pid":{pid},"elapsed_us":{joined_us}}}"#);
        println!(r#"{{"{area}":"worker_exit","exit":{code},"timeout":{timeout}}}"#);
        shutdown::stage("worker_joined");
        Ok((code, timeout))
    }
}

pub(crate) struct Suite {
    pub flag: &'static str,
    pub standalone: bool,
    pub workers: &'static [&'static str],
    area: &'static str,
    timeout_ms: u32,
    layout: bool,
}

const fn suite(flag: &'static str, area: &'static str, workers: &'static [&'static str]) -> Suite {
    Suite {
        flag,
        standalone: true,
        workers,
        area,
        timeout_ms: 30_000,
        layout: false,
    }
}

const fn layout_suite(
    flag: &'static str,
    area: &'static str,
    workers: &'static [&'static str],
) -> Suite {
    Suite {
        layout: true,
        ..suite(flag, area, workers)
    }
}

pub(crate) const RECOVERY_SUITE: Suite = Suite {
    timeout_ms: 60_000,
    ..suite("--check-recovery", "recovery", &[RECOVERY])
};

pub(crate) const SUITES: &[Suite] = &[
    suite("--check-sync", "sync", &[WORKER]),
    suite("--check-dnd-trial", "dnd-trial", &[DND]),
    suite("--check-desktop-transfer", "desktop-transfer", &[TRANSFER]),
    Suite {
        standalone: false,
        ..suite("--compare", "compare", &[COMPARE])
    },
    Suite {
        timeout_ms: 90_000,
        ..suite("--check-trial", "trial", &[TRIAL])
    },
    RECOVERY_SUITE,
    Suite {
        timeout_ms: 120_000,
        ..suite("--check-visual", "visual", &[VISUAL])
    },
    Suite {
        timeout_ms: 120_000,
        ..suite("--check-visual-no-overlay", "visual-empty", &[NO_OVERLAY])
    },
    suite("--check-operations", "operations", &[FILES]),
    suite("--check-input", "input", &[INPUT]),
    suite("--check-input-single-screen", "input-single", &[SINGLE]),
    layout_suite("--check-layout", "layout", &[WRITE, RELOAD, RECOVER, DENSE]),
    layout_suite("--check-layout-previews", "previews", &[PREVIEWS]),
    layout_suite("--check-accessibility", "accessibility", &[ACCESS]),
    layout_suite("--check-capacity", "capacity", &capacity::WORKERS),
    layout_suite("--check-dense-labels", "labels", &[LABELS]),
];

fn trace_teardown(flag: &str) {
    if let Some(suite) = SUITES.iter().find(|s| {
        matches!(s.area, "sync" | "operations" | "layout")
            && (flag == s.flag || s.workers.contains(&flag))
    }) {
        shutdown::trace(suite.area);
    }
}

fn desktop_name() -> AppResult<String> {
    Ok(format!(
        "{PREFIX}{:?}",
        unsafe { CoCreateGuid() }.map_err(error)?
    ))
}

impl Suite {
    pub(crate) fn run(&self) -> AppResult<()> {
        trace_teardown(self.flag);
        let name = desktop_name()?;
        let mut locks = Vec::new();
        if self.layout {
            let root = folder(&name)?;
            locks.push(
                crate::snapshot::Bound::directory(&crate::fixture::target()?)?.lock_directory()?,
            );
            std::fs::create_dir(&root).map_err(|_| "无法创建独立布局夹具")?;
            locks.push(crate::snapshot::Bound::directory(&root)?.lock_directory()?);
        }
        run_workers(&name, self.area, self.workers, self.timeout_ms).map_err(WorkerFailure::message)
    }
}

enum WorkerFailure {
    Launch(String),
    Timeout,
    Exit(u32),
    Internal(String),
}

impl WorkerFailure {
    fn message(self) -> String {
        match self {
            Self::Launch(reason) | Self::Internal(reason) => reason,
            Self::Timeout => "私有检查子进程退出码 124".into(),
            Self::Exit(code) => format!("私有检查子进程退出码 {code}"),
        }
    }
}

pub(crate) fn run_perf(job: &perf::Job) -> Result<(), perf::Failure> {
    let name = desktop_name().map_err(|_| perf::Failure::Launch)?;
    let root = perf_root(&name).map_err(|_| perf::Failure::Launch)?;
    let _locks = perf::prepare(job, &root).map_err(|_| perf::Failure::Launch)?;
    let timeout = 240_000 + job.idle_secs() * 1000;
    run_workers(&name, job.check, &[job.worker], timeout).map_err(|error| match error {
        WorkerFailure::Launch(_) => perf::Failure::Launch,
        WorkerFailure::Timeout => perf::Failure::Timeout,
        WorkerFailure::Exit(1) => perf::Failure::from_report(&root),
        WorkerFailure::Exit(_) | WorkerFailure::Internal(_) => perf::Failure::Internal,
    })
}

fn run_workers(
    name: &str,
    area: &str,
    workers: &[&str],
    timeout: u32,
) -> Result<(), WorkerFailure> {
    let access = DESKTOP_CREATEWINDOW.0
        | DESKTOP_CREATEMENU.0
        | DESKTOP_READOBJECTS.0
        | DESKTOP_WRITEOBJECTS.0
        | DESKTOP_ENUMERATE.0;
    let desktop = unsafe {
        CreateDesktopW(
            &HSTRING::from(name),
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            access,
            None,
        )
    }
    .map_err(error)
    .map_err(WorkerFailure::Launch)?;
    // Release our desktop handle on every path. A close alone is not
    // proof of worker exit: retain and propagate any wait/reap failure.
    let mut result = Ok(());
    for &worker in workers {
        result = match launch(name, worker)
            .map_err(WorkerFailure::Launch)
            .and_then(|process| wait(process, area, timeout).map_err(WorkerFailure::Internal))
        {
            Ok(exit) => match exit {
                (_, true) => Err(WorkerFailure::Timeout),
                (0, false) => Ok(()),
                (code, false)
                    if matches!(worker, INPUT | SINGLE | VISUAL | NO_OVERLAY | DND)
                        && code == u32::from(crate::check::input::BLOCKED_EXIT) =>
                {
                    Err(WorkerFailure::Internal(
                        crate::check::input::NEEDS_SCREENS.into(),
                    ))
                }
                (code, false)
                    if matches!(worker, VISUAL | NO_OVERLAY)
                        && code == u32::from(crate::check::visual::BLOCKED_EXIT) =>
                {
                    Err(WorkerFailure::Internal(
                        crate::check::visual::NEEDS_OVERLAY.into(),
                    ))
                }
                (code, false) => Err(WorkerFailure::Exit(code)),
            },
            Err(e) => Err(e),
        };
        if result.is_err() {
            break;
        }
    }
    unsafe { CloseDesktop(desktop) }
        .map_err(error)
        .map_err(WorkerFailure::Internal)?;
    // An internal wait error may mean the process was never signalled.
    if matches!(result, Err(WorkerFailure::Internal(_))) {
        return result;
    }
    if area == "desktop-transfer" {
        println!(r#"{{"desktop-transfer":"desktop_closed"}}"#);
    }
    shutdown::stage("desktop_closed");
    result
}

/// Run just the calling libtest case on a fresh desktop, including any
/// text-service threads that can outlive the STA. A zero exit code alone
/// also means "no matching tests"; require a per-case completion event.
#[cfg(test)]
pub(crate) fn private_test(test: impl FnOnce() -> AppResult<()>) -> AppResult<()> {
    let thread = std::thread::current();
    let (case, _slot) = super::test_desktop_slot(&thread)?;
    let event_name = |name: &str| HSTRING::from(format!(r"Local\{name}.{case}"));
    if let Some(name) = startup_desktop()? {
        desktop_id(&name)?;
        let done = unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, false, &event_name(&name)).map_err(error)?;
            OwnedHandle::from_raw_handle(event.0)
        };
        let started = std::time::Instant::now();
        let result = super::private_sta(test, |stage| {
            println!(
                r#"{{"unit":"teardown","stage":"{stage}","elapsed_us":{}}}"#,
                started.elapsed().as_micros()
            );
        });
        if result.is_ok() {
            super::composition::retire();
        }
        let usage = unit_usage(unsafe { GetCurrentProcess() }, "before_exit");
        println!("{usage}");
        result?;
        return unsafe { SetEvent(HANDLE(done.as_raw_handle())) }.map_err(error);
    }

    let name = format!("{PREFIX}{:?}", unsafe { CoCreateGuid() }.map_err(error)?);
    let done = unsafe {
        let event_name = event_name(&name);
        SetLastError(ERROR_SUCCESS);
        let event = CreateEventW(None, true, false, &event_name).map_err(error)?;
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let owned = OwnedHandle::from_raw_handle(event.0);
        if exists {
            return Err("私有测试事件已存在".into());
        }
        owned
    };
    let args = format!("--exact --include-ignored --nocapture --test-threads=1 {case}");
    run_workers(&name, "unit", &[&args], 30_000).map_err(WorkerFailure::message)?;
    if unsafe { WaitForSingleObject(HANDLE(done.as_raw_handle()), 0) } != WAIT_OBJECT_0 {
        return Err(format!("未收到私有测试的完成信号：{case}"));
    }
    println!(r#"{{"unit":"desktop_closed","test":"{case}"}}"#);
    Ok(())
}

//! A thread-only desktop cannot own the lifetime of helper windows that
//! outlive their creating STA. Start the *entire* fixture on a unique
//! non-input desktop, then close it only after the exact child has exited.
use super::PRIVATE;
use crate::{
    AppResult,
    check::{capacity, isolate, perf, sync, sync_stage},
    shell::{Apartment, error},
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
        worker(COMPARE, |_, _| crate::compare(false)),
        worker(RECOVERY, |_, _| crate::live::check_recovery()),
        worker(TRIAL, |_, _| crate::live::trial::check()),
        worker(DND, |_, _| crate::ole::trial::check()),
        worker(TRANSFER, |_, _| crate::ole::desktop_folder_round_trip()),
        worker(VISUAL, visual),
        worker(NO_OVERLAY, visual),
        worker(INPUT, input),
        worker(SINGLE, input),
        worker(LABELS, |name, _| {
            crate::check::input::dense::run(&folder(name)?, || {
                launch(name, "labels_reader", LABEL_CLIENT)
            })
        }),
        worker(ACCESS, |name, _| {
            crate::check::accessibility::host(&folder(name)?, || {
                launch(name, "accessibility", CLIENT)
            })
        }),
        worker(CLIENT, reader),
        worker(LABEL_CLIENT, reader),
        worker(WRITE, layout),
        worker(RELOAD, layout),
        worker(RECOVER, layout),
        worker(DENSE, layout),
        worker(PREVIEWS, |name, _| {
            crate::check::layout::previews::owners(&folder(name)?, || {
                let peer = launch(name, "previews", PEER)?;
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

fn folder(name: &str) -> AppResult<std::path::PathBuf> {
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
    Ok(crate::fixture::target()?.join(format!("layout-{id}")))
}
const PREFIX: &str = "IconLayer-Sync-";

fn perf_root(name: &str) -> AppResult<std::path::PathBuf> {
    // Same validated GUID as this private desktop. No paths from argv.
    folder(name)?;
    Ok(crate::fixture::target()?.join(format!("sync-{}", &name[PREFIX.len()..])))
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
    if matches!(worker, DND | TRANSFER) {
        folder(&name)?; // require the launcher's exact GUID form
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
    sync_stage("test_returned");
    drop(apartment);
    sync_stage("apartment_left");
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

fn launch(name: &str, area: &str, worker: &str) -> AppResult<OwnedHandle> {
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
        println!(
            r#"{{"{area}":"private_process","pid":{}}}"#,
            process.dwProcessId
        );
        Ok(OwnedHandle::from_raw_handle(process.hProcess.0))
    }
}

fn wait(child: OwnedHandle, area: &str, timeout_ms: u32) -> AppResult<(u32, bool)> {
    let process = HANDLE(child.as_raw_handle());
    unsafe {
        let status = WaitForSingleObject(process, timeout_ms);
        let timeout = status == WAIT_TIMEOUT;
        if timeout {
            sync_stage("timeout_124");
            TerminateProcess(process, 124).map_err(error)?;
            if WaitForSingleObject(process, 3000) != WAIT_OBJECT_0 {
                return Err("私有检查进程未回收".into());
            }
        } else if status != WAIT_OBJECT_0 {
            return Err("等待私有检查进程失败".into());
        }
        let mut code = 0;
        GetExitCodeProcess(process, &mut code).map_err(error)?;
        println!(r#"{{"{area}":"worker_exit","exit":{code},"timeout":{timeout}}}"#);
        sync_stage("worker_joined");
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

pub(crate) fn teardown_area(arg: &std::ffi::OsStr) -> Option<&'static str> {
    SUITES
        .iter()
        .find(|s| {
            matches!(s.area, "sync" | "operations" | "layout")
                && (arg == s.flag || s.workers.iter().any(|&w| arg == w))
        })
        .map(|s| s.area)
}

fn desktop_name() -> AppResult<String> {
    Ok(format!(
        "{PREFIX}{:?}",
        unsafe { CoCreateGuid() }.map_err(error)?
    ))
}

impl Suite {
    pub(crate) fn run(&self) -> AppResult<()> {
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
    // Don't report a successful CloseDesktop if the OS did not signal
    // process termination. Always close after an ordinary launch failure.
    let mut result = Ok(());
    for &worker in workers {
        result = match launch(name, area, worker) {
            Ok(process) => match wait(process, area, timeout).map_err(WorkerFailure::Internal)? {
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
            Err(e) => Err(WorkerFailure::Launch(e)),
        };
        if result.is_err() {
            break;
        }
    }
    unsafe { CloseDesktop(desktop) }
        .map_err(error)
        .map_err(WorkerFailure::Internal)?;
    if area == "desktop-transfer" {
        println!(r#"{{"desktop-transfer":"desktop_closed"}}"#);
    }
    sync_stage("desktop_closed");
    result
}

/// Run just the calling libtest case on a fresh desktop, including any
/// text-service threads that can outlive the STA. A zero exit code alone
/// also means "no matching tests"; require a per-case completion event.
#[cfg(test)]
pub(crate) fn private_test(test: impl FnOnce() -> AppResult<()>) -> AppResult<()> {
    let thread = std::thread::current();
    let case = thread
        .name()
        .filter(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
        })
        .ok_or("私有测试名称无效")?;
    let event_name = |name: &str| HSTRING::from(format!(r"Local\{name}.{case}"));
    if let Some(name) = startup_desktop()? {
        folder(&name)?;
        let done = unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, false, &event_name(&name)).map_err(error)?;
            OwnedHandle::from_raw_handle(event.0)
        };
        super::private_sta(test, |_| {})?;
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

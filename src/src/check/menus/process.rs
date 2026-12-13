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

pub(crate) fn worker(arg: &std::ffi::OsStr) -> Option<&'static str> {
    [
        WORKER,
        FILES,
        WRITE,
        RELOAD,
        RECOVER,
        DENSE,
        PREVIEWS,
        PEER,
        INPUT,
        SINGLE,
        ACCESS,
        CLIENT,
        VISUAL,
        NO_OVERLAY,
        COMPARE,
        RECOVERY,
        TRIAL,
        DND,
        TRANSFER,
        LABELS,
        LABEL_CLIENT,
    ]
    .into_iter()
    .chain(capacity::WORKERS)
    .chain(perf::JOBS.iter().map(|job| job.worker))
    .find(|s| arg == *s)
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

pub(crate) fn child(worker: &str) -> AppResult<()> {
    let name = startup_desktop()?.ok_or("缺少私有桌面")?;
    if matches!(worker, DND | TRANSFER) {
        folder(&name)?; // require the launcher's exact GUID form
    }
    let apartment = Apartment::enter()?;
    isolate();
    PRIVATE.set(true);
    let job = perf::JOBS.iter().find(|j| j.worker == worker);
    let class = if job.is_some() || matches!(worker, RECOVERY | TRIAL | DND) {
        "Surface"
    } else {
        "Preview"
    };
    println!(
        r#"{{"scope":"owned_non_input_desktop","window":"RustIconLayer.{class}","global_input":false}}"#
    );
    let result = window::outcome(match worker {
        FILES => crate::operations::check().and_then(|()| crate::check::operations::run()),
        WORKER => sync::run(),
        w if capacity::WORKERS.contains(&w) => capacity::run(&folder(&name)?, w),
        COMPARE => crate::compare(false),
        RECOVERY => crate::live::check_recovery(),
        TRIAL => crate::live::trial::check(),
        DND => crate::ole::trial::check(),
        TRANSFER => crate::ole::desktop_folder_round_trip(),
        VISUAL | NO_OVERLAY => crate::check::visual::run(worker == NO_OVERLAY),
        INPUT | SINGLE => crate::check::input::run(worker == SINGLE),
        LABELS => crate::check::input::dense::run(&folder(&name)?, || {
            launch(&name, "labels_reader", LABEL_CLIENT)
        }),
        ACCESS => crate::check::accessibility::host(&folder(&name)?, || {
            launch(&name, "accessibility", CLIENT)
        }),
        CLIENT | LABEL_CLIENT => {
            crate::check::accessibility::client(&folder(&name)?, worker == LABEL_CLIENT)
        }
        WRITE | RELOAD | RECOVER | DENSE => crate::check::layout::run(&folder(&name)?, worker),
        PREVIEWS => crate::check::layout::previews::owners(&folder(&name)?, || {
            let peer = launch(&name, "previews", PEER)?;
            match wait(peer, "previews", 12_000)? {
                (0, false) => Ok(()),
                (code, _) => Err(format!("并行预览子进程退出码 {code}")),
            }
        }),
        PEER => crate::check::layout::previews::peer(&folder(&name)?),
        _ if let Some(job) = job => perf::child(job, &perf_root(&name)?),
        _ => Err("未知独立检查".into()),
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

pub(crate) fn run(area: &str) -> AppResult<()> {
    let name = format!("{PREFIX}{:?}", unsafe { CoCreateGuid() }.map_err(error)?);
    let mut locks = Vec::new();
    let mut timeout = 30_000;
    let workers: &[&str] = match area {
        "sync" => &[WORKER],
        "dnd-trial" => &[DND],
        "desktop-transfer" => &[TRANSFER],
        "compare" => &[COMPARE],
        "trial" => {
            timeout = 90_000;
            &[TRIAL]
        }
        "recovery" => {
            timeout = 60_000;
            &[RECOVERY]
        }
        "visual" | "visual-empty" => {
            timeout = 120_000;
            if area == "visual" {
                &[VISUAL]
            } else {
                &[NO_OVERLAY]
            }
        }
        _ if let Some(job) = perf::JOBS.iter().find(|j| j.check == area) => {
            timeout = 240_000 + job.idle_secs() * 1000;
            locks.extend(perf::prepare(job, &perf_root(&name)?)?);
            std::slice::from_ref(&job.worker)
        }
        "operations" => &[FILES],
        "input" => &[INPUT],
        "input-single" => &[SINGLE],
        "layout" | "previews" | "accessibility" | "capacity" | "labels" => {
            let root = folder(&name)?;
            locks.push(
                crate::snapshot::Bound::directory(&crate::fixture::target()?)?.lock_directory()?,
            );
            std::fs::create_dir(&root).map_err(|_| "无法创建独立布局夹具")?;
            locks.push(crate::snapshot::Bound::directory(&root)?.lock_directory()?);
            if area == "capacity" {
                &capacity::WORKERS
            } else if area == "labels" {
                &[LABELS]
            } else if area == "layout" {
                &[WRITE, RELOAD, RECOVER, DENSE]
            } else if area == "accessibility" {
                &[ACCESS]
            } else {
                &[PREVIEWS]
            }
        }
        _ => return Err("未知检查".into()),
    };
    run_workers(&name, area, workers, timeout)
}

fn run_workers(name: &str, area: &str, workers: &[&str], timeout: u32) -> AppResult<()> {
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
    .map_err(error)?;
    // Don't report a successful CloseDesktop if the OS did not signal
    // process termination. Always close after an ordinary launch failure.
    let mut result = Ok(());
    for &worker in workers {
        result = match launch(name, area, worker) {
            Ok(process) => match wait(process, area, timeout)? {
                (0, false) => Ok(()),
                (code, false)
                    if matches!(worker, INPUT | SINGLE | VISUAL | NO_OVERLAY | DND)
                        && code == u32::from(crate::check::input::BLOCKED_EXIT) =>
                {
                    Err(crate::check::input::NEEDS_SCREENS.into())
                }
                (code, false)
                    if matches!(worker, VISUAL | NO_OVERLAY)
                        && code == u32::from(crate::check::visual::BLOCKED_EXIT) =>
                {
                    Err(crate::check::visual::NEEDS_OVERLAY.into())
                }
                (code, _) => Err(format!("私有检查子进程退出码 {code}")),
            },
            Err(e) => Err(e),
        };
        if result.is_err() {
            break;
        }
    }
    unsafe { CloseDesktop(desktop) }.map_err(error)?;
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
    let args = format!("--exact --nocapture --test-threads=1 {case}");
    run_workers(&name, "unit", &[&args], 30_000)?;
    if unsafe { WaitForSingleObject(HANDLE(done.as_raw_handle()), 0) } != WAIT_OBJECT_0 {
        return Err(format!("未收到私有测试的完成信号：{case}"));
    }
    println!(r#"{{"unit":"desktop_closed","test":"{case}"}}"#);
    Ok(())
}

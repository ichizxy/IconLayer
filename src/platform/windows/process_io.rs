//! GUI executables must preserve redirected diagnostics and the icon guard's
//! binary pipes. Never allocate or hide another process's console window.
use super::wide;
use std::{fmt::Display, io::Write, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{FILE_TYPE_DISK, FILE_TYPE_PIPE, FILE_TYPE_UNKNOWN, GetFileType},
    System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
        STD_OUTPUT_HANDLE, SetStdHandle,
    },
    UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
};

fn valid(handle: HANDLE) -> bool {
    // SAFETY: GetFileType validates a borrowed process standard handle; no close.
    !handle.is_null()
        && handle != INVALID_HANDLE_VALUE
        && unsafe { GetFileType(handle) } != FILE_TYPE_UNKNOWN
}

pub(super) fn prepare() {
    // SAFETY: called once at startup before workers/stdio use. Borrowed handles
    // remain process-owned; AttachConsole may replace their standard-table slots.
    unsafe {
        let handles = [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .map(|slot| (slot, GetStdHandle(slot)));
        if valid(handles[1].1) && valid(handles[2].1) {
            return;
        }
        let redirected = handles.map(|(slot, handle)| {
            let keep =
                valid(handle) && matches!(GetFileType(handle), FILE_TYPE_DISK | FILE_TYPE_PIPE);
            (slot, handle, keep)
        });
        if AttachConsole(ATTACH_PARENT_PROCESS) != 0 {
            for (slot, handle, keep) in redirected {
                if keep {
                    SetStdHandle(slot, handle);
                }
            }
        }
        // Explorer has no console: failure is normal for a double-click launch.
    }
}

pub fn report_error(error: &dyn Display) {
    // Print only to an actual inherited/attached destination. Rust's null Windows
    // stderr can report successful writes, so writing alone isn't a useful test.
    if valid(unsafe { GetStdHandle(STD_ERROR_HANDLE) })
        && writeln!(std::io::stderr().lock(), "桌面整理工具：{error}").is_ok()
    {
        return;
    }
    let unattended = std::env::args_os().skip(1).any(|arg| {
        let value = arg.to_string_lossy();
        value.starts_with("--internal-")
            || value.ends_with("-check")
            || matches!(
                value.as_ref(),
                "--smoke-test"
                    | "--diagnose"
                    | "--running-status"
                    | "--scan-directory"
                    | "--quit"
                    | "--help"
                    | "-h"
            )
    });
    if !unattended {
        // SAFETY: terminated text buffers live through the synchronous dialog.
        // Only an interactive launch without stderr gets a visible error prompt.
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(&error.to_string()).as_ptr(),
                wide("桌面整理工具").as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

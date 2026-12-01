#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{PCWSTR, w};
    use windows_sys::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };

    let interactive = std::env::args_os().len() == 1;
    if !interactive && unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_null() {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    if let Err(error) = desktop_surface::run_application() {
        eprintln!("桌面绘制：{error}");
        if interactive {
            let message: Vec<_> = error.to_string().encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    None,
                    PCWSTR(message.as_ptr()),
                    w!("桌面绘制"),
                    MB_OK | MB_ICONERROR,
                )
            };
        }
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("桌面绘制仅适用于 Windows。模型演示：cargo run -p organizer -- smoke");
}

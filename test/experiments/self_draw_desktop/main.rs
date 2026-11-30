//! Standalone Windows example. No production host or Explorer child view.
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod fixture;
#[cfg(any(test, windows))]
mod input;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod window;

#[cfg(windows)]
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(windows)]
fn main() {
    if let Err(error) = run() {
        eprintln!("自绘桌面预览：{error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run() -> Result<()> {
    use std::{ffi::OsString, path::PathBuf};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    let mut args = std::env::args_os().skip(1);
    let (mut fixture_path, mut inspect, mut matte) = (None, None, false);
    while let Some(arg) = args.next() {
        let path = |value: Option<OsString>| -> Result<PathBuf> {
            Ok(PathBuf::from(value.ok_or("选项缺少路径")?))
        };
        match arg.to_str() {
            Some("--fixture") if fixture_path.is_none() => fixture_path = Some(path(args.next())?),
            Some("--inspect") if inspect.is_none() => inspect = Some(path(args.next())?),
            Some("--matte") if !matte => matte = true,
            Some("--help" | "-h") => {
                println!(
                    "cargo run --example self_draw_desktop -- [--fixture 路径] [--inspect 路径] [--matte]"
                );
                return Ok(());
            }
            _ => return Err(format!("未知或重复的选项：{}", arg.to_string_lossy()).into()),
        }
    }
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let fixture = fixture::Fixture::prepare(fixture_path)?;
    let inspect = inspect
        .map(|path| fixture::report_path(&path))
        .transpose()?;
    let host = fixture::PreviewHost::new(fixture, matte)?;
    window::run(host, inspect)
}

#[cfg(not(windows))]
fn main() {
    eprintln!("自绘桌面预览需要 Windows。");
}

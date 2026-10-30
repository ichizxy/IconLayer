#[cfg(windows)]
pub mod windows;

pub fn report_error(error: &dyn std::fmt::Display) {
    #[cfg(windows)]
    windows::report_error(error);
    #[cfg(not(windows))]
    eprintln!("桌面整理工具：{error}");
}

pub fn launch() -> crate::application::AppResult<()> {
    #[cfg(windows)]
    {
        windows::launch()
    }
    #[cfg(not(windows))]
    {
        Err("The desktop host requires Windows 10 or later".into())
    }
}

// The example keeps its historical test harness (including the hot-path probe).
#[cfg(test)]
include!("engine.rs");

#[cfg(windows)]
fn main() {
    #[cfg(not(test))]
    use desktop_surface::run_prototype;

    if let Err(error) = run_prototype() {
        eprintln!("自绘桌面：{error}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("自绘桌面预览需要 Windows。");
}

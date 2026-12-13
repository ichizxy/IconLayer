//! Windows desktop surface and isolated preview.
#[cfg(windows)]
mod badge_settings;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod fixture;
#[cfg(windows)]
mod host;
#[cfg(any(test, windows))]
mod input;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod render;
#[cfg(windows)]
mod shell;
#[cfg(windows)]
mod takeover_recovery;
#[cfg(windows)]
mod window;

#[cfg(windows)]
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(windows)]
pub fn run_application() -> Result<()> {
    use std::{ffi::OsString, path::PathBuf};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if let [arg] = arguments.as_slice() {
        match arg.to_str() {
            Some("--help" | "-h") => return help(),
            Some("--desktop-help") => {
                window::desktop_ipc::help();
                return Ok(());
            }
            Some("--new-fixture") => {
                println!("{}", fixture::Fixture::standalone()?.root.display());
                return Ok(());
            }
            Some("--internal-takeover-guard") => return takeover_recovery::run_helper(),
            Some("--internal-takeover-recovery-probe") => {
                return takeover_recovery::run_probe_parent();
            }
            Some("--takeover-recovery-check") => return takeover_recovery::run_checks(),
            Some("--restore-desktop") => return takeover_recovery::request_restore(),
            _ => {}
        }
    }
    if arguments.first().is_some_and(|arg| arg == "--desktop") {
        return window::desktop_ipc::run(&arguments[1..]);
    }

    let mut args = arguments.into_iter();
    let mut live = None;
    let mut badges = badge_settings::Overrides::default();
    let (mut fixture_path, mut inspect, mut layout_state) = (None, None, None);
    let mut preview = false;
    let mut native_fixture_menu = false;
    while let Some(arg) = args.next() {
        let path = |value: Option<OsString>| -> Result<PathBuf> {
            Ok(PathBuf::from(value.ok_or("选项缺少路径")?))
        };
        let badge = |value: Option<OsString>| -> Result<badge_settings::BadgeMode> {
            Ok(value
                .and_then(|s| s.into_string().ok())
                .ok_or("角标选项缺少模式")?
                .parse()?)
        };
        match arg.to_str() {
            Some("--preview") if !preview => preview = true,
            Some("--fixture") if fixture_path.is_none() => fixture_path = Some(path(args.next())?),
            Some("--layout-state") if layout_state.is_none() => {
                layout_state = Some(path(args.next())?)
            }
            Some("--inspect") if inspect.is_none() => inspect = Some(path(args.next())?),
            Some("--native-fixture-menu") if cfg!(debug_assertions) && !native_fixture_menu => {
                native_fixture_menu = true;
            }
            Some("--takeover-desktop") if live.is_none() => live = Some("takeover"),
            Some("--takeover-preflight") if live.is_none() => live = Some("preflight"),
            Some("--status-desktop") if live.is_none() => live = Some("status"),
            Some("--shortcut-arrow") if badges.arrow.is_none() => {
                badges.arrow = Some(badge(args.next())?);
            }
            Some("--admin-shield") if badges.shield.is_none() => {
                badges.shield = Some(badge(args.next())?);
            }
            _ => {
                return Err(
                    format!("未知或重复的选项：{}；见 --help", arg.to_string_lossy()).into(),
                );
            }
        }
    }

    if layout_state.is_some() && (!preview || fixture_path.is_none()) {
        return Err("--layout-state 需要 --preview --fixture".into());
    }
    if native_fixture_menu && (!preview || fixture_path.is_some()) {
        return Err("--native-fixture-menu 仅用于独立预览的新建样例".into());
    }
    if preview && live.is_some() {
        return Err("样例预览不能与真实桌面选项混用".into());
    }
    if !preview && (fixture_path.is_some() || inspect.is_some()) {
        return Err("--fixture 和 --inspect 需要 --preview".into());
    }
    if live == Some("status") && (badges.arrow.is_some() || badges.shield.is_some()) {
        return Err("查询会话状态不改变角标外观".into());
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
    if live == Some("status") {
        return window::status();
    }
    if !preview {
        return window::run_live(live == Some("preflight"), badges);
    }

    let fixture = fixture::Fixture::prepare(fixture_path)?;
    let layout_state = layout_state
        .as_deref()
        .map(fixture::report_path)
        .transpose()?;
    let inspect = inspect.as_deref().map(fixture::report_path).transpose()?;
    if let Some(layout) = &layout_state {
        fixture::validate_layout_destination(layout, inspect.as_deref(), &fixture.root)?;
    }
    let host = fixture::PreviewHost::standalone(fixture)?
        .with_native_fixture_menu(native_fixture_menu)
        .with_badges(badges.for_fixture());
    window::run_preview(host, inspect, layout_state)
}

#[cfg(windows)]
fn help() -> Result<()> {
    println!("desktop-drawing  默认接管 Windows 桌面");
    println!("  --preview [--fixture 路径] [--inspect JSON]  打开独立样例");
    println!("  --new-fixture                               创建可复用夹具，输出路径");
    println!("  --preview --fixture 路径 --layout-state JSON  保存该夹具的布局");
    println!("  --takeover-preflight | --status-desktop | --restore-desktop");
    println!("  --takeover-recovery-check                   验证隔离守护与恢复");
    println!("  --desktop-help                              查询布局自动化命令");
    println!("  --shortcut-arrow system|hide|show  --admin-shield system|hide|show");
    if cfg!(debug_assertions) {
        println!("  --preview --native-fixture-menu             在新建样例验证原生项目菜单");
    }
    Ok(())
}

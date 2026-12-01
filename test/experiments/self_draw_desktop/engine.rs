// Single Windows surface implementation, shared by the application and example.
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
mod organizer_projection;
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
pub fn run_prototype() -> Result<()> {
    run(false)
}

#[cfg(windows)]
pub fn run_application() -> Result<()> {
    run(true)
}

#[cfg(windows)]
fn run(product: bool) -> Result<()> {
    use std::{ffi::OsString, path::PathBuf};
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if product {
        if arguments.as_slice() == ["--organizer-help"] {
            window::organizer_ipc::help();
            return Ok(());
        }
        if arguments.first().is_some_and(|arg| arg == "--organizer") {
            return window::organizer_ipc::run(&arguments[1..]);
        }
    }
    if let [arg] = arguments.as_slice() {
        match arg.to_str() {
            Some("--internal-takeover-guard") => return takeover_recovery::run_helper(),
            Some("--internal-takeover-recovery-probe") => {
                return takeover_recovery::run_probe_parent();
            }
            Some("--takeover-recovery-check") => return takeover_recovery::run_checks(),
            Some("--restore-desktop") => return takeover_recovery::request_restore(),
            _ => {}
        }
    }
    let mut args = arguments.into_iter();
    let mut live = None;
    let mut badges = badge_settings::Overrides::default();
    let (mut fixture_path, mut inspect, mut matte) = (None, None, false);
    let mut projection = false;
    let mut layout_state = None;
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
            Some("--fixture") if fixture_path.is_none() => fixture_path = Some(path(args.next())?),
            Some("--layout-state") if product && layout_state.is_none() => {
                layout_state = Some(path(args.next())?)
            }
            Some("--inspect") if inspect.is_none() => inspect = Some(path(args.next())?),
            Some("--matte") if !matte => matte = true,
            Some("--organizer-projection") if !projection => projection = true,
            Some("--preview") if product && !preview => preview = true,
            Some("--native-fixture-menu")
                if product && cfg!(debug_assertions) && !native_fixture_menu =>
            {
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
            Some("--help" | "-h") => {
                if product {
                    println!("desktop-drawing 默认接管 Windows 桌面；--preview 打开独立样例");
                    println!("  --organizer-help  查看正在运行的桌面收纳命令");
                    println!(
                        "  --preview --fixture 路径 --layout-state JSON   在同一夹具中保留布局"
                    );
                    if cfg!(debug_assertions) {
                        println!(
                            "  --preview --native-fixture-menu  仅在新建样例中验证正式项目菜单"
                        );
                    }
                } else {
                    println!(
                        "cargo run --example self_draw_desktop -- [--fixture 路径] [--inspect 路径] [--matte]"
                    );
                }
                println!(
                    "  --takeover-desktop | --takeover-preflight | --status-desktop | --restore-desktop"
                );
                println!("  --shortcut-arrow system|hide|show    --admin-shield system|hide|show");
                println!("  --organizer-projection [--fixture 路径]  输出新版整理模型的夹具投影");
                return Ok(());
            }
            _ => return Err(format!("未知或重复的选项：{}", arg.to_string_lossy()).into()),
        }
    }
    if layout_state.is_some() && (!preview || fixture_path.is_none() || layout_state == inspect) {
        return Err("--layout-state 需要独立 --preview --fixture，且不能与检查报告共用文件".into());
    }
    if preview && live.is_some() {
        return Err("样例预览不能与真实桌面选项混用".into());
    }
    if native_fixture_menu && (!preview || fixture_path.is_some()) {
        return Err("原生菜单验证只能在独立预览的新建样例中运行".into());
    }
    if projection {
        if live.is_some()
            || preview
            || inspect.is_some()
            || matte
            || badges.arrow.is_some()
            || badges.shield.is_some()
        {
            return Err("整理投影只接受夹具，不能与桌面或绘制选项混用".into());
        }
        let fixture = if product && fixture_path.is_none() {
            fixture::Fixture::standalone()?
        } else {
            fixture::Fixture::prepare(fixture_path)?
        };
        return organizer_projection::run(fixture);
    }
    if product && !preview && live.is_none() {
        live = Some("takeover");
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
    if live == Some("status") && (badges.arrow.is_some() || badges.shield.is_some()) {
        return Err("查询既有会话状态不改变角标外观".into());
    }
    if let Some(mode) = live {
        if fixture_path.is_some() || inspect.is_some() || matte {
            return Err("真实桌面模式不使用夹具、覆盖背景或输出个人项目明细".into());
        }
        return match mode {
            "takeover" => window::run_live(false, product, badges),
            "preflight" => window::run_live(true, product, badges),
            _ => window::status(),
        };
    }
    let fixture = if product && fixture_path.is_none() {
        fixture::Fixture::standalone()?
    } else {
        fixture::Fixture::prepare(fixture_path)?
    };
    let layout_state = layout_state
        .map(|path| fixture::report_path(&path))
        .transpose()?;
    let inspect = inspect
        .map(|path| fixture::report_path(&path))
        .transpose()?;
    if layout_state
        .as_ref()
        .is_some_and(|layout| layout.starts_with(&fixture.root) || Some(layout) == inspect.as_ref())
    {
        return Err("布局文件必须在夹具目录以外，且不能与检查报告共用文件".into());
    }
    if product {
        let host = fixture::PreviewHost::standalone(fixture)?
            .with_native_fixture_menu(native_fixture_menu)
            .with_badges(badges.for_fixture());
        window::run_preview(host, inspect, true, layout_state)
    } else {
        let host = fixture::PreviewHost::new(fixture, matte)?.with_badges(badges.for_fixture());
        window::run(host, inspect)
    }
}

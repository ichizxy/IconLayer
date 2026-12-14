use std::ffi::OsString;
use windows::{
    Win32::UI::HiDpi::*,
    core::{PCWSTR, w},
};

mod accessibility;
mod check;
mod fixture;
mod icon;
mod live;
mod menu;
mod model;
mod ole;
mod operations;
mod pixels;
mod reference;
mod render;
mod screens;
mod settings;
mod shelf;
mod shell;
mod snapshot;
mod text;
mod window;

pub const LAYER_CLASS: PCWSTR = w!("RustIconLayer.Surface");

pub type AppResult<T> = Result<T, String>;

#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub source: OsString,
}

const ISOLATED_STUDIES: [&str; 49] = [
    "--test-desktop",
    "--check-portable",
    "--check-dnd-trial",
    check::menus::process::DND,
    "--check-desktop-transfer",
    check::menus::process::TRANSFER,
    "--check-trial-peer",
    "--trial-preflight",
    "--trial-desktop",
    "--trial-preview",
    "--trial-owner",
    "--check-trial",
    check::menus::process::TRIAL,
    "--check-recovery",
    check::menus::process::RECOVERY,
    check::menus::process::LABEL_CLIENT,
    "--check-dense-labels",
    check::menus::process::LABELS,
    "--check-capacity",
    check::menus::process::COMPARE,
    "--check-perf",
    check::menus::process::VISUAL,
    check::menus::process::NO_OVERLAY,
    "--check-visual",
    "--check-visual-no-overlay",
    check::menus::process::INPUT,
    check::menus::process::SINGLE,
    "--check-input-single-screen",
    check::menus::process::ACCESS,
    check::menus::process::CLIENT,
    "--check-input",
    "--check-accessibility",
    check::menus::process::WORKER,
    check::menus::process::FILES,
    check::menus::process::WRITE,
    check::menus::process::RELOAD,
    check::menus::process::RECOVER,
    check::menus::process::DENSE,
    check::menus::process::PREVIEWS,
    check::menus::process::PEER,
    "--check-layout-previews",
    "--check-layout",
    "--check-operations",
    "--check-sync",
    "--check-menu-integration",
    "--probe-menu-source",
    "--check-shell-view",
    "--check-shell-owner",
    "--check-shell-services",
];

fn validate_experiment(args: &[OsString]) -> AppResult<()> {
    for option in ISOLATED_STUDIES
        .into_iter()
        .chain(check::perf::flags())
        .chain(check::capacity::WORKERS)
    {
        if args.len() != 1 && args.iter().any(|arg| arg == option) {
            return Err(format!("{option} 仅可独立运行"));
        }
    }
    Ok(())
}

#[test]
fn shell_view_is_standalone() {
    for option in ISOLATED_STUDIES
        .into_iter()
        .chain(check::perf::flags())
        .chain(check::capacity::WORKERS)
    {
        let arg = OsString::from(option);
        assert!(validate_experiment(&[]).is_ok());
        assert!(validate_experiment(std::slice::from_ref(&arg)).is_ok());
        for extra in [
            "--check",
            "--check-dnd-trial",
            "--check-desktop-transfer",
            "--trial-preview",
            "--trial-desktop",
            "--test-desktop",
            "--restore",
            "--watch",
            "--takeover",
            "--check-shell-view",
            "--check-shell-owner",
            "--check-shell-services",
            "--menu",
            "--menu-mode",
            "source",
        ] {
            assert!(validate_experiment(&[arg.clone(), extra.into()]).is_err());
            assert!(validate_experiment(&[extra.into(), arg.clone()]).is_err());
        }
    }
}

fn main() -> AppResult<std::process::ExitCode> {
    match run() {
        Ok(()) => Ok(std::process::ExitCode::SUCCESS),
        Err(reason) if reason == check::input::NEEDS_SCREENS => {
            Ok(std::process::ExitCode::from(check::input::BLOCKED_EXIT))
        }
        Err(reason) if reason == check::visual::NEEDS_OVERLAY => {
            Ok(std::process::ExitCode::from(check::visual::BLOCKED_EXIT))
        }
        Err(reason) => Err(reason),
    }
}

fn run() -> AppResult<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    validate_experiment(&args)?;
    if fixture::receive(&args)? {
        return Ok(());
    }
    if matches!(args.as_slice(), [arg] if arg == "--check-portable") {
        check::isolate();
        return fixture::portable::check();
    }
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| e.to_string())?;
    if let [arg] = args.as_slice()
        && let Some(worker) = check::menus::process::worker(arg)
    {
        return check::menus::process::child(worker);
    }
    if let [arg] = args.as_slice() {
        match arg.to_str() {
            Some("--test-desktop") => return live::trial::review(),
            Some("--trial-preflight") => return live::trial::preflight(),
            Some("--trial-desktop") => return live::trial::run(true),
            Some("--trial-preview") => return live::trial::run(false),
            Some("--trial-owner") => return live::trial::owner(),
            Some("--check-trial-peer") => return live::trial::peer(),
            _ => {}
        }
    }
    // The integration driver only joins its private desktop thread here.
    // An idle first STA could block COM while that worker unwinds.
    let _com = if matches!(args.as_slice(), [arg] if check::perf::option(arg) || matches!(arg.to_str(), Some(
        "--compare" | "--check-shell" | "--check-recovery" | "--check-trial" | "--check-dnd-trial" | "--check-desktop-transfer" | "--check-menu-integration" | "--check-sync" | "--check-operations" | "--check-visual" | "--check-visual-no-overlay" |
        "--check-layout" | "--check-layout-previews" | "--check-input" | "--check-input-single-screen" | "--check-accessibility" | "--check-capacity" | "--check-dense-labels"
    ))) || matches!(args.as_slice(),
        [arg] if arg == "--restore"
    ) || matches!(args.as_slice(),
        [arg, role, ..] if arg == "--watch" && (role == "guard" || role == "probe-restore")
    ) {
        None
    } else {
        Some(shell::Apartment::enter()?)
    };
    if args.first().and_then(|a| a.to_str()).is_some_and(|s| {
        s.starts_with("--check") || matches!(s, "--probe-menu" | "--probe-menu-source")
    }) {
        check::isolate();
    }
    let result = window::outcome(dispatch(&args));
    if let [arg] = args.as_slice()
        && let Some(check) = arg.to_str()
        && check.starts_with("--check")
    {
        let status = match &result {
            Ok(()) => "pass",
            Err(reason)
                if reason == check::input::NEEDS_SCREENS
                    || reason == check::visual::NEEDS_OVERLAY =>
            {
                "blocked"
            }
            Err(_) => "fail",
        };
        if check.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            println!(r#"{{"check":"{check}","status":"{status}"}}"#);
        }
    }
    result
}

fn dispatch(args: &[OsString]) -> AppResult<()> {
    match args {
        [arg, tail @ ..] if arg == "--watch" => live::watch(tail),
        [arg] if arg == "--check-trial" => check::menus::process::run("trial"),
        [arg] if arg == "--check-dnd-trial" => check::menus::process::run("dnd-trial"),
        [arg] if arg == "--check-desktop-transfer" => {
            check::menus::process::run("desktop-transfer")
        }
        [arg] if arg == "--check-recovery" => check::menus::process::run("recovery"),
        [arg] if arg == "--restore" => live::restore(),
        [arg] if arg == "--probe-menu" => check::menus::observe(),
        [arg] if arg == "--probe-menu-source" => check::menus::private(check::probe_source),
        [arg] if arg == "--check-shell-view" => check::menus::private(check::shell_view::run),
        [arg] if arg == "--check-shell-owner" => check::menus::private(check::shell_view::owners),
        [arg] if arg == "--check-shell-services" => {
            check::menus::private(check::shell_view::services)
        }
        [arg] if arg == "--check-menu-modes" => check::menus::private(check::menus::modes),
        [arg] if arg == "--check-menu-interaction" => {
            check::menus::private(check::menus::interactions)
        }
        [arg] if arg == "--check-menu-actions" => check::menus::private(check::menus::actions),
        [arg] if arg == "--check-menu-integration" => {
            check::menus::private(check::menu_integration::run)
        }
        [arg] if arg == "--check-sync" => check::menus::process::run("sync"),
        [arg] if arg == "--check-capacity" => check::menus::process::run("capacity"),
        [arg] if arg == "--check-dense-labels" => check::menus::process::run("labels"),
        [arg] if arg == "--check-visual" => check::menus::process::run("visual"),
        [arg] if arg == "--check-visual-no-overlay" => check::menus::process::run("visual-empty"),
        [arg] if check::perf::option(arg) => check::perf::run(arg),
        [arg] if arg == "--check-input" => check::menus::process::run("input"),
        [arg] if arg == "--check-input-single-screen" => check::menus::process::run("input-single"),
        [arg] if arg == "--check-accessibility" => check::menus::process::run("accessibility"),
        [arg] if arg == "--check-layout" => check::menus::process::run("layout"),
        [arg] if arg == "--check-layout-previews" => check::menus::process::run("previews"),
        [arg] if arg == "--check-operations" => check::menus::process::run("operations"),
        [arg] if arg == "--check-model" => model::check_scenarios(),
        [arg] if arg == "--check-drag-drop" => ole::check(),
        [arg] if arg == "--check-shell" => check::menus::private(check::actions::run),
        [arg] if arg == "--check-context-menu" => check::actions::menus(),
        [arg] if arg == "--check-cross-screen" => check::cross::run(),
        [arg] if arg == "--compare" => check::menus::process::run("compare"),
        [arg] if arg == "--check" => compare(true),
        _ => {
            let (source, mode) = menu::parse(args)?;
            let _sample;
            let items = match source {
                menu::Source::Layer => Vec::new(),
                menu::Source::Shell => fixture::ShellSamples::create(true)?.items,
                menu::Source::Preview => {
                    let items;
                    (_sample, items) = fixture::Samples::create()?;
                    items
                }
            };
            window::Window::run_interactive(items, source, mode)
        }
    }
}

fn compare(full: bool) -> AppResult<()> {
    let (_samples, items) = fixture::Samples::create()?;
    let dir = fixture::fresh_dir("icon-check")?;
    let _lease = snapshot::Bound::directory(&dir)?.lock_directory()?;
    println!("Evidence: {}", fixture::evidence(&dir));
    reference::compare(&items[0], &dir)?;
    if full {
        model::check_scenarios()?;
        check::run(items, &dir)?;
        check::menus::process::run("recovery")?;
        println!("PASS safe checks: {}", fixture::evidence(&dir));
    }
    Ok(())
}

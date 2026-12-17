#![cfg_attr(all(feature = "desktop", not(test)), windows_subsystem = "windows")]

use std::ffi::OsString;
use windows::{
    Win32::UI::HiDpi::*,
    core::{PCWSTR, w},
};

mod accessibility;
mod animation;
mod app_icon;
mod check;
mod command;
mod fixture;
mod icon;
mod live;
mod menu;
mod model;
mod motion_preview;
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
mod storage;
mod text;
mod wallpaper;
mod window;

pub const LAYER_CLASS: PCWSTR = w!("RustIconLayer.Surface");

pub type AppResult<T> = Result<T, String>;

#[derive(Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub source: OsString,
}

fn main() -> AppResult<std::process::ExitCode> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = run(&args);
    // Report after COM, the window and the recovery lease are torn down.
    // No dialogs in the guard, CLI checks or their child processes.
    if desktop_entry(&args)
        && let Err(reason) = &result
    {
        window::report_stop(reason, true);
    }
    match result {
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

fn desktop_entry(args: &[OsString]) -> bool {
    cfg!(feature = "desktop") && args.is_empty()
}

fn interactive_mode(args: &[OsString]) -> AppResult<(menu::Source, menu::Mode)> {
    interactive_launch(args).map(|(source, mode, _)| (source, mode))
}

fn interactive_launch(
    args: &[OsString],
) -> AppResult<(menu::Source, menu::Mode, menu::mode::Overrides)> {
    if desktop_entry(args) {
        Ok((
            menu::Source::Layer,
            settings::startup_mode(),
            Default::default(),
        ))
    } else {
        menu::mode::launch(args)
    }
}

fn run(args: &[OsString]) -> AppResult<()> {
    use check::entry::Action;
    let motion = motion_preview::requested(args)?;
    let lens = motion_preview::lens::requested(args)?;
    let action = check::entry::resolve(args)?;
    if fixture::receive(args)? {
        return Ok(());
    }
    if let Some(portable @ Action::Portable) = action {
        return portable.run();
    }
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }
        .map_err(|e| e.to_string())?;
    if let Some(direct @ (Action::Child(_) | Action::Direct(_))) = action {
        return direct.run();
    }
    // Leave COM to the workers: a launcher blocked in join cannot pump
    // messages for a first STA while a private desktop worker unwinds.
    let _com = if action.is_some_and(Action::joins_only)
        || matches!(args,
            [arg] if arg == "--restore"
        )
        || matches!(args,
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
    let result = window::outcome(match action {
        Some(command) => command.run(),
        None if motion => motion_preview::run(),
        None if lens => motion_preview::lens::run(),
        None => dispatch(args),
    });
    if let [arg] = args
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
        [arg] if arg == "--restore" => live::restore(),
        _ => {
            let graphical = desktop_entry(args);
            if graphical && live::activate_existing()? {
                return Ok(());
            }
            let (source, mode, overrides) = interactive_launch(args)?;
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
            let result = window::Window::run_interactive(items, source, mode, overrides);
            if !graphical && let Err(reason) = &result {
                window::report_stop(reason, false);
            }
            result
        }
    }
}

#[test]
fn only_an_empty_packaged_launch_takes_over() {
    check::isolate();
    let explicit = interactive_mode(&["--takeover".into()]).unwrap();
    assert_eq!(explicit.0, menu::Source::Layer);
    let expected = if cfg!(feature = "desktop") {
        assert!(dispatch(&[]).unwrap_err().contains("隔离环境"));
        explicit
    } else {
        (menu::Source::Preview, menu::Mode::Native)
    };
    assert_eq!(interactive_mode(&[]).unwrap(), expected);
    for arg in [
        "--watch",
        "--restore",
        "--check-portable",
        "--preview-motion",
        "file.txt",
        "",
    ] {
        assert!(!desktop_entry(&[arg.into()]));
    }
    assert!(interactive_mode(&["file.txt".into()]).is_err());
    assert_eq!(
        interactive_mode(&["--menu-mode".into(), "night".into()]).unwrap(),
        (menu::Source::Preview, menu::Mode::Custom)
    );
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
        check::menus::process::RECOVERY_SUITE.run()?;
        println!("PASS safe checks: {}", fixture::evidence(&dir));
    }
    Ok(())
}

use super::*;
use std::ffi::OsString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Preview,
    Shell,
    Layer,
}

use desktop_settings::MenuRenderer;
pub use desktop_settings::Mode;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Overrides {
    pub renderer: Option<MenuRenderer>,
    pub organize: Option<bool>,
}

fn mode_usage() -> String {
    format!(
        "--menu-mode {} 或 --menu-renderer native|custom，可选 --menu-organization on|off",
        Mode::ALL.map(Mode::id).join("|")
    )
}

pub fn parse(args: &[OsString]) -> AppResult<(Source, Mode)> {
    launch(args).map(|(source, mode, _)| (source, mode))
}

pub(crate) fn launch(args: &[OsString]) -> AppResult<(Source, Mode, Overrides)> {
    let (mut source, mut mode_key) = (None, None);
    let mut overrides = Overrides::default();
    let mut legacy_builtin = false;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--preview-shell") if source.is_none() => source = Some(Source::Shell),
            Some("--takeover") if source.is_none() => source = Some(Source::Layer),
            Some("--menu-mode") if mode_key.is_none() => {
                mode_key = Some(
                    args.next()
                        .and_then(|s| s.to_str())
                        .ok_or_else(mode_usage)?,
                );
            }
            Some("--menu-renderer") if overrides.renderer.is_none() => {
                overrides.renderer = Some(match args.next().and_then(|s| s.to_str()) {
                    Some("native") => MenuRenderer::Native,
                    Some("custom") => MenuRenderer::Custom,
                    _ => return Err(mode_usage()),
                });
            }
            Some("--menu-organization") if overrides.organize.is_none() => {
                overrides.organize = Some(match args.next().and_then(|s| s.to_str()) {
                    Some("on") => true,
                    Some("off") => false,
                    _ => return Err(mode_usage()),
                });
            }
            Some("--beautifier") if !legacy_builtin => {
                if args.next().and_then(|s| s.to_str()) != Some("builtin") {
                    return Err(mode_usage());
                }
                legacy_builtin = true;
            }
            _ => {
                return Err(format!(
                    "参数错误或重复。可选 --preview-shell 或 --takeover，以及 {}",
                    mode_usage(),
                ));
            }
        }
    }
    let source = source.unwrap_or(Source::Preview);
    // Only the original "beautified" spelling accepted an explicit builtin selector.
    if legacy_builtin && mode_key != Some("beautified") {
        return Err(mode_usage());
    }
    if mode_key.is_some() && overrides.renderer.is_some() {
        return Err("--menu-mode 已指定菜单显示方式，不能与 --menu-renderer 同用".into());
    }
    let mode = match mode_key {
        Some("beautified") => Mode::Builtin,
        Some(key) => Mode::ALL
            .into_iter()
            .find(|mode| key == mode.id() || key == mode.name())
            .ok_or_else(mode_usage)?,
        None if source == Source::Layer => crate::settings::startup_mode(),
        None => Mode::Native,
    };
    if mode_key.is_some() {
        overrides.renderer = Some(MenuRenderer::legacy(mode));
    }
    Ok((source, mode, overrides))
}

#[test]
fn parse_real_start_modes() {
    let run = |s: &str| parse(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>());
    assert_eq!(run("").unwrap(), (Source::Preview, Mode::Native));
    assert_eq!(
        run("--preview-shell --menu-mode beautified").unwrap(),
        (Source::Shell, Mode::Builtin)
    );
    assert_eq!(
        run("--preview-shell").unwrap(),
        (Source::Shell, Mode::Native)
    );
    for mode in Mode::ALL {
        for value in [mode.id(), mode.name()] {
            assert_eq!(
                run(&format!("--takeover --menu-mode {value}")).unwrap(),
                (Source::Layer, mode)
            );
        }
    }
    assert_eq!(
        run("--menu-mode custom --takeover").unwrap(),
        (Source::Layer, Mode::Custom)
    );
    for bad in [
        "--takeover --preview-shell",
        "--takeover --check",
        "--restore --menu-mode custom",
        "--menu-mode other",
        "--menu-mode",
        "--menu-mode custom --menu-mode native",
    ] {
        assert!(run(bad).is_err());
    }
}

#[test]
fn legacy_builtin_requires_the_exact_original_pair_in_either_order() {
    let run = |s: &str| parse(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>());
    for (args, source) in [
        (
            "--menu-mode beautified --beautifier builtin",
            Source::Preview,
        ),
        (
            "--beautifier builtin --menu-mode beautified",
            Source::Preview,
        ),
        (
            "--beautifier builtin --takeover --menu-mode beautified",
            Source::Layer,
        ),
        (
            "--menu-mode beautified --preview-shell --beautifier builtin",
            Source::Shell,
        ),
    ] {
        assert_eq!(run(args).unwrap(), (source, Mode::Builtin), "{args}");
    }
    for bad in [
        "--beautifier builtin",
        "--menu-mode beautified --beautifier",
        "--menu-mode beautified --beautifier other",
        "--menu-mode day --beautifier builtin",
        "--menu-mode builtin --beautifier builtin",
        "--menu-mode native --beautifier builtin",
        "--beautifier builtin --menu-mode night",
        "--beautifier builtin --menu-mode custom",
        "--menu-mode beautified --beautifier builtin --beautifier builtin",
        "--menu-mode beautified --beautifier builtin --menu-mode beautified",
    ] {
        assert!(run(bad).is_err(), "{bad}");
    }
}

#[test]
fn explicit_menu_overrides_are_independent_and_duplicates_are_errors() {
    let run = |s: &str| launch(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>());
    assert_eq!(run("").unwrap().2, Overrides::default());
    assert_eq!(run("--takeover").unwrap().2, Overrides::default());
    for (arg, renderer) in [
        ("native", MenuRenderer::Native),
        ("custom", MenuRenderer::Custom),
    ] {
        let (_, theme, overrides) =
            run(&format!("--menu-renderer {arg} --menu-organization on")).unwrap();
        assert_eq!(theme, Mode::Native);
        assert_eq!(
            overrides,
            Overrides {
                renderer: Some(renderer),
                organize: Some(true)
            }
        );
    }
    for mode in Mode::ALL {
        let (_, theme, overrides) = run(&format!(
            "--menu-mode {} --menu-organization off",
            mode.name()
        ))
        .unwrap();
        assert_eq!(theme, mode);
        assert_eq!(overrides.renderer, Some(MenuRenderer::legacy(mode)));
        assert_eq!(overrides.organize, Some(false));
    }
    for bad in [
        "--menu-renderer native --menu-mode night",
        "--menu-mode day --menu-renderer custom",
        "--menu-organization off --menu-organization on",
        "--menu-renderer custom --menu-renderer native",
        "--menu-renderer day",
        "--menu-organization true",
        "--menu-organization",
    ] {
        assert!(run(bad).is_err());
    }
}

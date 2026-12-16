use super::*;
use std::ffi::OsString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Preview,
    Shell,
    Layer,
}

pub use desktop_settings::Mode;

fn mode_usage() -> String {
    format!("--menu-mode {}", Mode::ALL.map(Mode::id).join("|"))
}

pub fn parse(args: &[OsString]) -> AppResult<(Source, Mode)> {
    let (mut source, mut mode_key) = (None, None);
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
    let mode = match mode_key {
        Some("beautified") => Mode::Builtin,
        Some(key) => Mode::ALL
            .into_iter()
            .find(|mode| key == mode.id() || key == mode.name())
            .ok_or_else(mode_usage)?,
        None if source == Source::Layer => crate::settings::startup_mode(),
        None => Mode::Native,
    };
    Ok((source, mode))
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
    for (key, mode) in [
        ("day", Mode::Builtin),
        ("night", Mode::Custom),
        ("native", Mode::Native),
    ] {
        for value in [key, mode.name()] {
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

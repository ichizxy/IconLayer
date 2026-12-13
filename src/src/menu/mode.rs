use super::*;
use std::ffi::OsString;
use windows::core::HSTRING;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Preview,
    Shell,
    Layer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Native,
    Builtin,
    Custom,
}

pub fn parse(args: &[OsString]) -> AppResult<(Source, Mode)> {
    const MODE_USAGE: &str = "--menu-mode day|night|native";
    let (mut source, mut mode_key) = (None, None);
    let mut legacy_builtin = false;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--preview-shell") if source.is_none() => source = Some(Source::Shell),
            Some("--takeover") if source.is_none() => source = Some(Source::Layer),
            Some("--menu-mode") if mode_key.is_none() => {
                mode_key = Some(args.next().and_then(|s| s.to_str()).ok_or(MODE_USAGE)?);
            }
            Some("--beautifier") if !legacy_builtin => {
                if args.next().and_then(|s| s.to_str()) != Some("builtin") {
                    return Err(MODE_USAGE.into());
                }
                legacy_builtin = true;
            }
            _ => {
                return Err(
                    "参数错误或重复。可选 --preview-shell 或 --takeover，以及 --menu-mode day|night|native"
                        .into(),
                );
            }
        }
    }
    let source = source.unwrap_or(Source::Preview);
    // Only the original "beautified" spelling accepted an explicit builtin selector.
    if legacy_builtin && mode_key != Some("beautified") {
        return Err(MODE_USAGE.into());
    }
    let mode = match mode_key {
        Some("native") => Mode::Native,
        Some("day" | "beautified" | "builtin") => Mode::Builtin,
        Some("night" | "custom") => Mode::Custom,
        Some(_) => return Err(MODE_USAGE.into()),
        None if source == Source::Layer => crate::settings::startup_mode(),
        None => Mode::Native,
    };
    Ok((source, mode))
}

const BASE: u32 = 0x8100;
pub(super) const MODES: [(Mode, &str); 3] = [
    (Mode::Builtin, "白天模式(&D)"),
    (Mode::Custom, "夜晚模式(&K)"),
    (Mode::Native, "原生模式(&N)"),
];
impl Mode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Native => "native",
            Mode::Builtin => "builtin",
            Mode::Custom => "custom",
        }
    }
    pub(super) fn from_id(id: u32) -> Option<Self> {
        MODES.get(id.checked_sub(BASE)? as usize).map(|m| m.0)
    }

    pub(super) fn list(self) -> AppResult<Popup> {
        let popup = Popup(unsafe { CreatePopupMenu() }.map_err(error)?);
        for (i, (mode, label)) in MODES.into_iter().enumerate() {
            let flags = if mode == self {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            unsafe { AppendMenuW(popup.0, flags, BASE as usize + i, &HSTRING::from(label)) }
                .map_err(error)?;
        }
        Ok(popup)
    }
}

pub fn choose_mode(owner: HWND, current: Mode) -> AppResult<Option<Mode>> {
    let popup = current.list()?;
    let mut pt = POINT { x: 12, y: 12 };
    unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(owner, &mut pt) }
        .ok()
        .map_err(error)?;
    let id = unsafe {
        TrackPopupMenuEx(
            popup.0,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
            pt.x,
            pt.y,
            owner,
            None,
        )
    }
    .0;
    Ok(Mode::from_id(id as u32))
}

pub(super) fn attach(root: HMENU, mode: Mode, shared_tail: bool) -> AppResult<HMENU> {
    let list = mode.list()?;
    unsafe {
        if !shared_tail {
            AppendMenuW(root, MF_SEPARATOR, 0, None).map_err(error)?;
        }
        AppendMenuW(
            root,
            MF_POPUP,
            list.0.0 as usize,
            windows::core::w!("菜单样式(&M)\tCtrl+Alt+M"),
        )
        .map_err(error)?;
    }
    let handle = list.0;
    std::mem::forget(list); // DestroyMenu(root) now releases the attached child.
    Ok(handle)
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

#[test]
fn selector_ids_match_the_visible_order() {
    assert_eq!(Mode::from_id(BASE - 1), None);
    for (index, (mode, label)) in MODES.iter().enumerate() {
        assert_eq!(Mode::from_id(BASE + index as u32), Some(*mode));
        assert_eq!(
            *label,
            ["白天模式(&D)", "夜晚模式(&K)", "原生模式(&N)"][index]
        );
    }
    assert_eq!(Mode::from_id(BASE + 3), None);
    assert_eq!(
        MODES.map(|(mode, _)| mode.name()),
        ["builtin", "custom", "native"]
    );
}

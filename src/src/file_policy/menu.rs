//! Application file intents for one popup. Canonical verbs describe provider
//! slots, never permission to invoke them. The host owns all slot proofs.
use alloc::vec::Vec;
use icon_kernel::command::{Command, Command::*, FileTarget, LayoutAction};

#[cfg(test)]
mod tests;

// Also the insertion order for commands missing from the provider. Permanent
// is a modifier sampled when Delete is invoked, never a provider command.
const SELECTION: [Command; 4] = [Cut, Copy, Recycle, Rename];
const PASTE: [Command; 2] = [Paste, PasteLink];
const HISTORY: [Command; 2] = [Undo, Redo];

pub fn command(verb: &str) -> Option<Command> {
    SELECTION
        .into_iter()
        .chain(PASTE)
        .chain(HISTORY)
        .find(|cmd| cmd.tag() == verb)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Native,
    Blocked,
    GlobalHistory,
    Redirect(Command),
}

/// Only an anonymous *root background leaf* lacks a numeric fallback.
/// An unrecognized but present verb is still the provider's own command.
pub fn provider(verb: Option<&str>, strict: bool, background_leaf: bool) -> Provider {
    match verb {
        None if background_leaf => Provider::Blocked,
        Some("empty" | "emptyrecyclebin" | "deletepermanently") => Provider::Blocked,
        Some("copyaspath") if strict => Provider::Blocked,
        _ => match verb.and_then(command) {
            Some(cmd) if matches!(cmd.target(), FileTarget::History(_)) => Provider::GlobalHistory,
            Some(cmd) => Provider::Redirect(cmd),
            None => Provider::Native,
        },
    }
}

/// Applies to canonical verbs at any depth, including lazy submenus.
pub fn prohibited(verb: Option<&str>, strict: bool) -> bool {
    matches!(
        provider(verb, strict, false),
        Provider::Blocked | Provider::GlobalHistory
    )
}

/// A missing destination omits paste entirely. A valid destination with no
/// available clipboard offer still has a disabled paste command.
pub fn choices(
    blank: bool,
    mut selection: impl FnMut(Command) -> bool,
    mut paste: impl FnMut(Command) -> Option<bool>,
) -> Vec<(Command, bool)> {
    let mut rows = Vec::new();
    if !blank {
        rows.extend(SELECTION.map(|cmd| (cmd, selection(cmd))));
    }
    for cmd in PASTE {
        if let Some(enabled) = paste(cmd) {
            rows.push((cmd, enabled));
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Rename,
    Move,
    Copy,
    Shortcut,
    Recycle,
    Paste,
}

pub fn history(rows: &[(Command, bool)]) -> Option<Command> {
    HISTORY.into_iter().find(|&cmd| rows.contains(&(cmd, true)))
}

/// Layout has first refusal per shortcut. The same observation that enables
/// a file history command supplies its caption. Only one direction can win.
pub fn offer_history(
    rows: &mut Vec<(Command, bool)>,
    blank: bool,
    layout: impl Fn(LayoutAction) -> bool,
    mut kind: impl FnMut(Command) -> Option<Command>,
) -> Option<(Command, Change)> {
    if !blank || history(rows).is_some() {
        return None;
    }
    for cmd in HISTORY {
        if cmd.preferred_layout(&layout).is_some() {
            continue;
        }
        let change = match kind(cmd) {
            Some(Rename) => Change::Rename,
            Some(Cut) => Change::Move,
            Some(Copy) => Change::Copy,
            Some(PasteLink) => Change::Shortcut,
            Some(Recycle) => Change::Recycle,
            Some(Paste) => Change::Paste,
            _ => continue,
        };
        rows.push((cmd, true));
        return Some((cmd, change));
    }
    None
}

/// The inactive preview host's clipboard state does not apply to our paste
/// destination. This exception never waives the host's slot identity check.
pub fn overrides_disabled(cmd: Command) -> bool {
    cmd.target() == FileTarget::Paste
}

pub fn replacement_enabled(
    rows: &[(Command, bool)],
    cmd: Command,
    source_enabled: bool,
) -> Option<bool> {
    if matches!(cmd.target(), FileTarget::History(_)) {
        return None;
    }
    let (_, allowed) = rows.iter().find(|&&(c, _)| c == cmd)?;
    Some(*allowed && (source_enabled || overrides_disabled(cmd)))
}

/// Preserve original indices for native command IDs even when some rows
/// are already provided, hidden or unavailable.
pub fn additions(
    rows: &[(Command, bool)],
    show_disabled: bool,
    mut provided: impl FnMut(Command) -> bool,
) -> impl Iterator<Item = (usize, Command, bool)> {
    rows.iter()
        .enumerate()
        .filter_map(move |(index, &(cmd, enabled))| {
            ((enabled || show_disabled) && !provided(cmd)).then_some((index, cmd, enabled))
        })
}

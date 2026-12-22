//! Register each single-argument command together with its startup contract.
//! Multi-argument watch/menu parsing stays in main, after standalone validation.
use super::{
    menus::{self, process},
    perf,
};
use crate::{AppResult, fixture, live};
use std::ffi::OsString;

type Run = fn() -> AppResult<()>;

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Portable,
    Direct(Run),
    Child(process::Worker),
    Sta(Run),
    PrivateSta(Run),
    Suite(&'static process::Suite),
    Perf(Option<&'static perf::Job>),
}

impl Action {
    pub(crate) fn joins_only(self) -> bool {
        matches!(self, Self::PrivateSta(_) | Self::Suite(_) | Self::Perf(_))
    }

    pub(crate) fn run(self) -> AppResult<()> {
        match self {
            Self::Portable => {
                crate::session::isolate();
                fixture::portable::check()
            }
            Self::Direct(run) | Self::Sta(run) => run(),
            Self::PrivateSta(run) => menus::private(run),
            Self::Child(worker) => process::child(worker),
            Self::Suite(suite) => suite.run(),
            Self::Perf(job) => perf::run(job),
        }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    flag: &'static str,
    standalone: bool,
    action: Action,
}

const fn only(flag: &'static str, action: Action) -> Entry {
    Entry {
        flag,
        standalone: true,
        action,
    }
}

// These options historically fall through to the watch/menu parsers when
// mixed with other arguments. Do not turn them into standalone switches.
const fn regular(flag: &'static str, action: Action) -> Entry {
    Entry {
        flag,
        standalone: false,
        action,
    }
}

fn entries() -> impl Iterator<Item = Entry> {
    use Action::*;
    const LOCAL: &[Entry] = &[
        only("--preview-motion", Sta(crate::motion_preview::run)),
        only("--preview-wallpaper", Sta(crate::motion_preview::lens::run)),
        only("--check-portable", Portable),
        only("--test-desktop", Direct(live::trial::review)),
        only("--trial-preflight", Direct(live::trial::preflight)),
        only("--trial-desktop", Direct(|| live::trial::run(true))),
        only("--trial-preview", Direct(|| live::trial::run(false))),
        only("--trial-owner", Direct(live::trial::owner)),
        only("--check-trial-peer", Direct(live::trial::peer)),
        only("--check-perf", Perf(None)),
        only("--probe-menu-source", PrivateSta(super::probe_source)),
        only(
            "--check-menu-explorer",
            PrivateSta(super::explorer_probe::run),
        ),
        only(
            "--probe-menu-explorer-dedicated",
            Sta(super::explorer_probe::dedicated),
        ),
        only(
            "--check-menu-session",
            PrivateSta(crate::menu::probe::session_experiment),
        ),
        only(
            "--check-menu-extensions",
            PrivateSta(super::extension_probe::run),
        ),
        only("--check-shell-view", PrivateSta(super::shell_view::run)),
        only("--check-shell-owner", PrivateSta(super::shell_view::owners)),
        only(
            "--check-shell-services",
            PrivateSta(super::shell_view::services),
        ),
        only(
            "--check-menu-integration",
            PrivateSta(super::menu_integration::run),
        ),
        regular("--probe-menu", Sta(menus::observe)),
        regular("--check-menu-modes", PrivateSta(menus::modes)),
        regular("--check-menu-interaction", PrivateSta(menus::interactions)),
        regular("--check-menu-actions", PrivateSta(menus::actions)),
        regular("--check-model", Sta(crate::model::check_scenarios)),
        regular("--check-drag-drop", Sta(crate::ole::check)),
        regular("--check-shell", PrivateSta(super::actions::run)),
        regular("--check-context-menu", Sta(super::actions::menus)),
        regular("--check-cross-screen", Sta(super::cross::run)),
        regular("--check", Sta(|| super::compare(true))),
    ];
    LOCAL
        .iter()
        .copied()
        .chain(process::SUITES.iter().map(|suite| Entry {
            flag: suite.flag,
            standalone: suite.standalone,
            action: Suite(suite),
        }))
        .chain(process::workers().map(|worker| only(worker.flag, Child(worker))))
        .chain(
            perf::JOBS
                .iter()
                .map(|job| only(job.check, Perf(Some(job)))),
        )
}

pub(crate) fn resolve(args: &[OsString]) -> AppResult<Option<Action>> {
    if args.is_empty() {
        return Ok(None);
    }
    if let [arg] = args {
        return Ok(entries().find(|e| arg == e.flag).map(|e| e.action));
    }
    if let Some(entry) = entries().find(|e| e.standalone && args.iter().any(|a| a == e.flag)) {
        return Err(format!("{} 仅可独立运行", entry.flag));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn standalone_flags_reject_mixed_arguments() {
        // Only these legacy switches may fall through to the menu/watch parsers.
        let mut regular = BTreeSet::from([
            "--probe-menu",
            "--check-menu-modes",
            "--check-menu-interaction",
            "--check-menu-actions",
            "--check-model",
            "--check-drag-drop",
            "--check-shell",
            "--check-context-menu",
            "--check-cross-screen",
            "--check",
            "--compare",
        ]);
        let mut flags = BTreeSet::new();
        assert!(resolve(&[]).unwrap().is_none());
        for entry in entries() {
            assert!(flags.insert(entry.flag), "duplicate command {}", entry.flag);
            let arg = OsString::from(entry.flag);
            assert!(resolve(std::slice::from_ref(&arg)).unwrap().is_some());
            if regular.remove(entry.flag) {
                assert!(resolve(&[arg, "--menu".into()]).unwrap().is_none());
                continue;
            }
            for extra in [
                "--preview-motion",
                "--preview-wallpaper",
                "--preview",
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
                assert!(resolve(&[arg.clone(), extra.into()]).is_err());
                assert!(resolve(&[extra.into(), arg.clone()]).is_err());
            }
        }
        assert!(regular.is_empty(), "missing commands: {regular:?}");
    }

    #[test]
    fn private_sta_joins_without_changing_argument_rules() {
        for (flag, standalone) in [
            ("--probe-menu-source", true),
            ("--check-menu-explorer", true),
            ("--check-menu-session", true),
            ("--check-menu-extensions", true),
            ("--check-shell-view", true),
            ("--check-shell-owner", true),
            ("--check-shell-services", true),
            ("--check-menu-integration", true),
            ("--check-menu-modes", false),
            ("--check-menu-interaction", false),
            ("--check-menu-actions", false),
            ("--check-shell", false),
        ] {
            let action = resolve(&[flag.into()]).unwrap().unwrap();
            assert!(matches!(action, Action::PrivateSta(_)), "{flag}");
            assert!(action.joins_only(), "{flag}");
            let mixed = resolve(&[flag.into(), "--menu".into()]);
            if standalone {
                assert!(mixed.is_err(), "{flag}");
            } else {
                assert!(mixed.unwrap().is_none(), "{flag}");
            }
        }
    }

    #[test]
    fn startup_contracts() {
        let action = |flag: &str| resolve(&[flag.into()]).unwrap().unwrap();
        assert!(matches!(action("--check-portable"), Action::Portable));
        assert!(matches!(action("--check-trial-peer"), Action::Direct(_)));
        for flag in [
            "--preview-motion",
            "--preview-wallpaper",
            "--probe-menu",
            "--probe-menu-explorer-dedicated",
            "--check-model",
            "--check-drag-drop",
            "--check-context-menu",
            "--check-cross-screen",
            "--check",
        ] {
            let command = action(flag);
            assert!(matches!(command, Action::Sta(_)), "{flag}");
            assert!(!command.joins_only(), "{flag}");
        }
        assert!(
            resolve(&["--compare".into(), "--check".into()])
                .unwrap()
                .is_none()
        );
        for flag in ["--compare", "--check-perf"] {
            assert!(action(flag).joins_only(), "{flag}");
        }
        for suite in process::SUITES {
            assert!(action(suite.flag).joins_only());
            for &flag in suite.workers {
                assert!(matches!(action(flag), Action::Child(_)), "{flag}");
            }
        }
        for job in &perf::JOBS {
            assert!(action(job.check).joins_only());
            assert!(matches!(action(job.worker), Action::Child(_)));
        }
    }
}

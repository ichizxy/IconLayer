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
    Driver(Run),
    Suite(&'static process::Suite),
    Perf(Option<&'static perf::Job>),
}

impl Action {
    pub(crate) fn joins_only(self) -> bool {
        matches!(self, Self::Driver(_) | Self::Suite(_) | Self::Perf(_))
    }

    pub(crate) fn run(self) -> AppResult<()> {
        match self {
            Self::Portable => {
                super::isolate();
                fixture::portable::check()
            }
            Self::Direct(run) | Self::Sta(run) | Self::Driver(run) => run(),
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
        only("--check-portable", Portable),
        only("--test-desktop", Direct(live::trial::review)),
        only("--trial-preflight", Direct(live::trial::preflight)),
        only("--trial-desktop", Direct(|| live::trial::run(true))),
        only("--trial-preview", Direct(|| live::trial::run(false))),
        only("--trial-owner", Direct(live::trial::owner)),
        only("--check-trial-peer", Direct(live::trial::peer)),
        only("--check-perf", Perf(None)),
        only(
            "--probe-menu-source",
            Sta(|| menus::private(super::probe_source)),
        ),
        only(
            "--check-shell-view",
            Sta(|| menus::private(super::shell_view::run)),
        ),
        only(
            "--check-shell-owner",
            Sta(|| menus::private(super::shell_view::owners)),
        ),
        only(
            "--check-shell-services",
            Sta(|| menus::private(super::shell_view::services)),
        ),
        only(
            "--check-menu-integration",
            Driver(|| menus::private(super::menu_integration::run)),
        ),
        regular("--probe-menu", Sta(menus::observe)),
        regular("--check-menu-modes", Sta(|| menus::private(menus::modes))),
        regular(
            "--check-menu-interaction",
            Sta(|| menus::private(menus::interactions)),
        ),
        regular(
            "--check-menu-actions",
            Sta(|| menus::private(menus::actions)),
        ),
        regular("--check-model", Sta(crate::model::check_scenarios)),
        regular("--check-drag-drop", Sta(crate::ole::check)),
        regular(
            "--check-shell",
            Driver(|| menus::private(super::actions::run)),
        ),
        regular("--check-context-menu", Sta(super::actions::menus)),
        regular("--check-cross-screen", Sta(super::cross::run)),
        regular("--check", Sta(|| crate::compare(true))),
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
    fn shell_view_is_standalone() {
        let mut flags = BTreeSet::new();
        let mut standalone = 0;
        assert!(resolve(&[]).unwrap().is_none());
        for entry in entries() {
            assert!(flags.insert(entry.flag), "duplicate command {}", entry.flag);
            let arg = OsString::from(entry.flag);
            assert!(resolve(std::slice::from_ref(&arg)).unwrap().is_some());
            if !entry.standalone {
                assert!(resolve(&[arg, "--menu".into()]).unwrap().is_none());
                continue;
            }
            standalone += 1;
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
                assert!(resolve(&[arg.clone(), extra.into()]).is_err());
                assert!(resolve(&[extra.into(), arg.clone()]).is_err());
            }
        }
        assert_eq!(standalone, 67);
        assert_eq!(flags.len() - standalone, 11);
    }

    #[test]
    fn startup_contracts() {
        let action = |flag: &str| resolve(&[flag.into()]).unwrap().unwrap();
        assert!(matches!(action("--check-portable"), Action::Portable));
        assert!(matches!(action("--check-trial-peer"), Action::Direct(_)));
        assert!(matches!(action("--check"), Action::Sta(_)));
        assert!(matches!(action("--check-shell-view"), Action::Sta(_)));
        assert!(
            resolve(&["--compare".into(), "--check".into()])
                .unwrap()
                .is_none()
        );
        for flag in [
            "--compare",
            "--check-shell",
            "--check-menu-integration",
            "--check-perf",
        ] {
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

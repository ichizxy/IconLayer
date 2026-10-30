//! Extra watches invalidate shortcut health; they never become scan roots or
//! directory contents. The Windows catalog supplies verified local paths only.
use crate::domain::catalog::DirectorySnapshot;
use std::{collections::BTreeSet, path::PathBuf};
pub(super) const LIMIT: usize = 256;
pub(super) fn affected(target: &std::path::Path, changed: &std::path::Path) -> bool {
    if target.starts_with(changed) {
        return true;
    }
    #[cfg(windows)]
    {
        // Observation only: conservative case folding may cause an extra
        // refresh, never retarget a file or authorize an operation.
        let mut parts = target.components();
        changed.components().all(|part| {
            parts.next().is_some_and(|p| {
                p.as_os_str().to_string_lossy().to_lowercase()
                    == part.as_os_str().to_string_lossy().to_lowercase()
            })
        })
    }
    #[cfg(not(windows))]
    false
}
pub(super) fn collect(snapshots: &[DirectorySnapshot]) -> (BTreeSet<PathBuf>, bool) {
    let mut targets = BTreeSet::new();
    let mut limited = false;
    for target in snapshots
        .iter()
        .flat_map(|s| &s.items)
        .filter_map(|i| i.shortcut_status())
        .filter_map(|s| s.target())
    {
        if targets.len() >= LIMIT && !targets.contains(target) {
            limited = true;
            continue;
        }
        targets.insert(target.to_owned());
    }
    (targets, limited)
}
pub(super) fn directories(targets: &BTreeSet<PathBuf>) -> BTreeSet<PathBuf> {
    targets
        .iter()
        .filter_map(|target| {
            target
                .parent()?
                .ancestors()
                .find(|path| path.is_dir())
                .map(PathBuf::from)
        })
        .collect()
}
#[cfg(test)]
mod checks {
    use super::*;
    use crate::domain::{catalog::*, shortcut::ShortcutStatus};
    #[test]
    fn target_dependencies_are_bounded_and_unverified_or_missing_link_files_add_no_watch() {
        let root = std::env::current_dir().unwrap();
        let mut items: Vec<_> = (0..LIMIT + 20)
            .map(|i| Item {
                target: root.join(format!("link-{i}.lnk")).into(),
                name: format!("link-{i}"),
                kind: ItemKind::Shortcut,
                availability: Availability::Available,
                metadata: ItemMetadata {
                    shortcut: Some(ShortcutStatus::Missing(root.join(format!("targets/{i}")))),
                    ..Default::default()
                },
            })
            .collect();
        let (targets, limited) = collect(&[DirectorySnapshot {
            root: root.clone(),
            state: DirectoryState::Ready,
            items: items.clone(),
        }]);
        assert_eq!(targets.len(), LIMIT);
        assert!(limited);
        for item in &mut items {
            item.availability = Availability::Missing;
        }
        assert!(
            collect(&[DirectorySnapshot {
                root: root.clone(),
                state: DirectoryState::Ready,
                items: items.clone()
            }])
            .0
            .is_empty()
        );
        for item in &mut items {
            item.availability = Availability::Available;
            item.metadata.shortcut = Some(ShortcutStatus::Unverified("network".into()));
        }
        assert!(
            collect(&[DirectorySnapshot {
                root,
                state: DirectoryState::Ready,
                items
            }])
            .0
            .is_empty()
        );
    }
    #[test]
    fn events_on_a_target_or_ancestor_invalidate_it_but_siblings_and_children_do_not() {
        let root = std::env::current_dir().unwrap();
        let target = root.join("parent/target.txt");
        assert!(affected(&target, &target));
        assert!(affected(&target, &root.join("parent")));
        assert!(!affected(&target, &root.join("parent/sibling.txt")));
        assert!(!affected(&target, &target.join("child")));
        #[cfg(windows)]
        assert!(affected(
            &target,
            &PathBuf::from(target.to_string_lossy().to_uppercase())
        ));
    }
}

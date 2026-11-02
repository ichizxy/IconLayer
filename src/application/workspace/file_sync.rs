use super::*;
use crate::domain::{
    catalog::FileIdentity,
    path_changes::{PathChange, PathChanges},
};
pub(super) type Observations = BTreeMap<FileIdentity, Vec<(PathBuf, bool)>>;
/// Snapshot-to-snapshot identity tracking for the standalone shared view.
/// Ambiguous identities and incomplete source scans never prove a rename.
#[derive(Default)]
pub struct SnapshotIdentityTracker(Observations);
impl SnapshotIdentityTracker {
    pub fn update(&mut self, snapshots: &[DirectorySnapshot]) -> PathChanges {
        let snapshots: BTreeMap<_, _> = snapshots
            .iter()
            .map(|s| (s.root.clone(), s.clone()))
            .collect();
        let changes = detect(&self.0, &snapshots);
        self.0 = observed(&snapshots);
        changes
    }
}
pub(super) fn observed(snapshots: &BTreeMap<PathBuf, DirectorySnapshot>) -> Observations {
    let mut result: Observations = BTreeMap::new();
    for snapshot in snapshots.values() {
        if snapshot.state != DirectoryState::Ready {
            continue;
        }
        for item in &snapshot.items {
            if item.availability != Availability::Available {
                continue;
            }
            if let (Some(identity), Some(path)) = (&item.metadata.identity, item.target.file_path())
            {
                if !identity.usable() {
                    continue;
                }
                result
                    .entry(identity.clone())
                    .or_default()
                    .push((path.to_owned(), item.kind == ItemKind::Folder));
            }
        }
    }
    result
}
#[derive(Default)]
pub struct RefreshChanges {
    pub paths: PathChanges,
    pub config_changed: bool,
    pub warning: Option<String>,
}
pub(super) fn detect(
    before: &Observations,
    after: &BTreeMap<PathBuf, DirectorySnapshot>,
) -> PathChanges {
    let next = observed(after);
    let present: BTreeSet<_> = after
        .values()
        .flat_map(|s| &s.items)
        .filter_map(|i| i.target.file_path())
        .collect();
    let mut changes = Vec::new();
    for (identity, previous) in before {
        let Some(current) = next.get(identity) else {
            continue;
        };
        if previous.len() != 1 || current.len() != 1 {
            continue;
        }
        let (from, directory) = &previous[0];
        let (to, new_directory) = &current[0];
        if from == to || directory != new_directory || present.contains(from.as_path()) {
            continue;
        }
        if from
            .parent()
            .and_then(|p| after.get(p))
            .is_none_or(|s| !matches!(s.state, DirectoryState::Ready | DirectoryState::Missing))
        {
            continue;
        }
        changes.push(PathChange {
            from: from.clone(),
            to: to.clone(),
            directory: *directory,
        });
    }
    PathChanges(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_identity_tracking_requires_unique_complete_observations() {
        let root = std::env::current_dir()
            .unwrap()
            .join("test/output/identity-only");
        let item = |name: &str| Item {
            target: root.join(name).into(),
            name: name.into(),
            kind: ItemKind::File,
            availability: Availability::Available,
            metadata: crate::domain::catalog::ItemMetadata {
                identity: Some(FileIdentity {
                    volume: "volume".into(),
                    file_id: [1; 16],
                    created_ticks: 1,
                }),
                ..Default::default()
            },
        };
        let snapshot = |items| DirectorySnapshot {
            root: root.clone(),
            state: DirectoryState::Ready,
            items,
        };
        for scenario in 0..6 {
            let mut tracker = SnapshotIdentityTracker::default();
            let mut before = snapshot(vec![item("old.txt")]);
            let mut after = snapshot(vec![item("new.txt")]);
            match scenario {
                1 => before.items.push(item("hardlink.txt")),
                2 => after.items.push(item("hardlink.txt")),
                3 => after.state = DirectoryState::Partial("denied".into()),
                4 => after.items[0].metadata.identity.as_mut().unwrap().file_id = [2; 16],
                5 => {
                    let mut replacement = item("old.txt");
                    replacement.metadata.identity.as_mut().unwrap().file_id = [3; 16];
                    after.items.push(replacement);
                }
                _ => {}
            }
            assert!(tracker.update(&[before]).is_empty());
            let changes = tracker.update(&[after.clone()]);
            if scenario == 0 {
                assert_eq!(changes.0.len(), 1);
                assert_eq!(changes.0[0].from, root.join("old.txt"));
                assert_eq!(changes.0[0].to, root.join("new.txt"));
                changes.validate().unwrap();
            } else {
                assert!(changes.is_empty(), "scenario {scenario}");
            }
            assert!(tracker.update(&[after]).is_empty());
        }
    }
}

use super::*;
use crate::domain::{
    catalog::FileIdentity,
    path_changes::{PathChange, PathChanges},
};
pub(super) type Observations = BTreeMap<FileIdentity, Vec<(PathBuf, bool)>>;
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

use crate::{application::ports::FileCatalog, domain::catalog::*};
use std::{fs, io, path::Path};

pub struct FsCatalog;
impl FileCatalog for FsCatalog {
    fn scan(&self, root: &Path) -> DirectorySnapshot {
        self.scan_cancellable(root, &|| false)
            .expect("unconditional catalog scan cannot be cancelled")
    }

    fn scan_cancellable(
        &self,
        root: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<DirectorySnapshot> {
        if cancelled() {
            return None;
        }
        let mut result = DirectorySnapshot {
            root: root.to_owned(),
            state: DirectoryState::Ready,
            items: Vec::new(),
        };
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                result.state = if error.kind() == io::ErrorKind::NotFound {
                    DirectoryState::Missing
                } else {
                    DirectoryState::Inaccessible(error.to_string())
                };
                return (!cancelled()).then_some(result);
            }
        };
        for entry in entries {
            if cancelled() {
                return None;
            }
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    let metadata = fs::metadata(&path);
                    if cancelled() {
                        return None;
                    }
                    let availability = match &metadata {
                        Ok(_) => Availability::Available,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            Availability::Missing
                        }
                        Err(error) => Availability::Inaccessible(error.to_string()),
                    };
                    let kind = if metadata.as_ref().is_ok_and(|m| m.is_dir()) {
                        ItemKind::Folder
                    } else if path.extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("lnk") || ext.eq_ignore_ascii_case("url")
                    }) {
                        ItemKind::Shortcut
                    } else {
                        ItemKind::File
                    };
                    result.items.push(Item {
                        target: path.into(),
                        name: entry.file_name().to_string_lossy().into_owned(),
                        kind,
                        availability,
                        metadata: ItemMetadata {
                            shortcut: None,
                            identity: None,
                            size_bytes: metadata
                                .as_ref()
                                .ok()
                                .filter(|m| m.is_file())
                                .map(|m| m.len()),
                            modified_ms: metadata
                                .as_ref()
                                .ok()
                                .and_then(|m| m.modified().ok())
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .and_then(|d| u64::try_from(d.as_millis()).ok()),
                        },
                    });
                }
                Err(error) => result.state = DirectoryState::Partial(error.to_string()),
            }
        }
        if cancelled() {
            return None;
        }
        result
            .items
            .sort_by_cached_key(|item| (item.name.to_lowercase(), item.target.clone()));
        (!cancelled()).then_some(result)
    }
}

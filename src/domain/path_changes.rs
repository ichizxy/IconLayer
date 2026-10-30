//! Proven filesystem changes retarget display state; no filesystem operations.
use super::{
    catalog::{Item, ItemKind, ItemTarget},
    organizer::{Config, GroupKind},
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
#[derive(Clone, Debug, Serialize)]
pub struct PathChange {
    pub from: PathBuf,
    pub to: PathBuf,
    pub directory: bool,
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct PathChanges(pub Vec<PathChange>);
impl PathChanges {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn path(&self, path: &Path) -> PathBuf {
        self.0
            .iter()
            .filter_map(|change| {
                if path == change.from {
                    Some((change.from.components().count(), change.to.clone()))
                } else if change.directory {
                    path.strip_prefix(&change.from)
                        .ok()
                        .map(|suffix| (change.from.components().count(), change.to.join(suffix)))
                } else {
                    None
                }
            })
            .max_by_key(|(length, _)| *length)
            .map_or_else(|| path.to_owned(), |(_, path)| path)
    }
    pub fn target(&self, target: &ItemTarget) -> ItemTarget {
        match target {
            ItemTarget::FileSystem(path) => self.path(path).into(),
            ItemTarget::Shell(_) => target.clone(),
        }
    }
    pub fn item(&self, item: &mut Item) {
        let new = self.target(&item.target);
        if new != item.target {
            // A fresh scan must reread the actual .lnk. Do not rewrite the
            // target stored inside it merely because another file moved.
            item.metadata.shortcut = None;
            if let Some(path) = new.file_path() {
                item.name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                if item.kind != ItemKind::Folder {
                    item.kind = if path.extension().is_some_and(|e| {
                        e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url")
                    }) {
                        ItemKind::Shortcut
                    } else {
                        ItemKind::File
                    };
                }
            }
            item.target = new;
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        for change in &self.0 {
            if !change.from.is_absolute()
                || !change.to.is_absolute()
                || change.from == change.to
                || !seen.insert(&change.from)
                || (change.directory && change.to.starts_with(&change.from))
            {
                return Err("文件路径变更无效或重复".into());
            }
        }
        Ok(())
    }
    pub fn config(&self, config: &mut Config) -> Result<bool, String> {
        self.validate()?;
        let mut paths = BTreeSet::new();
        paths.extend(config.references.iter().cloned());
        paths.extend(config.manual.keys().cloned());
        for item in &config.remembered {
            if let Some(path) = item.target.file_path() {
                paths.insert(path.to_owned());
            }
        }
        for group in &config.groups {
            if let GroupKind::Directory { root } = &group.kind {
                paths.insert(root.clone());
            }
        }
        for presentation in config.presentation.values() {
            for target in presentation.hidden.iter().chain(&presentation.order) {
                if let Some(path) = target.file_path() {
                    paths.insert(path.to_owned());
                }
            }
            for entry in &presentation.free.positions {
                if let Some(path) = entry.target.file_path() {
                    paths.insert(path.to_owned());
                }
            }
            if let Some(desktop) = &presentation.desktop {
                for entry in &desktop.positions {
                    if let Some(path) = entry.target.file_path() {
                        paths.insert(path.to_owned());
                    }
                }
            }
        }
        let mut destinations = BTreeSet::new();
        for path in paths {
            if !destinations.insert(self.path(&path)) {
                return Err("文件重命名与现有映射冲突，已保留原展示关系并等待检查".into());
            }
        }
        let before = serde_json::to_vec(config).map_err(|e| e.to_string())?;
        let mut next = config.clone();
        next.references = next.references.iter().map(|p| self.path(p)).collect();
        next.manual = next
            .manual
            .iter()
            .map(|(p, g)| (self.path(p), *g))
            .collect();
        for group in &mut next.groups {
            if let GroupKind::Directory { root } = &mut group.kind {
                *root = self.path(root);
            }
        }
        for item in &mut next.remembered {
            self.item(item);
        }
        for recovery in &mut next.native_recoveries {
            recovery.target = self.target(&recovery.target);
        }
        for presentation in next.presentation.values_mut() {
            presentation.hidden = presentation.hidden.iter().map(|t| self.target(t)).collect();
            presentation.order = presentation.order.iter().map(|t| self.target(t)).collect();
            for entry in &mut presentation.free.positions {
                entry.target = self.target(&entry.target);
            }
            if let Some(desktop) = &mut presentation.desktop {
                for entry in &mut desktop.positions {
                    entry.target = self.target(&entry.target);
                }
            }
        }
        next.validate()?;
        let changed = before != serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        *config = next;
        Ok(changed)
    }
}

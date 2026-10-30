//! Virtual display hierarchy only. No filesystem path or I/O capability.
use super::organizer::{Config, GroupId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
mod drop;
mod visibility;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderNode {
    pub group: GroupId,
    pub parent: GroupId,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderLink {
    pub id: GroupId,
    pub name: String,
    pub entries: usize,
    pub hidden: bool,
}
impl Config {
    pub fn folder_parent(&self, id: GroupId) -> Option<GroupId> {
        self.folders
            .iter()
            .find(|f| f.group == id)
            .map(|f| f.parent)
    }
    pub fn folder_children(&self, id: GroupId) -> impl Iterator<Item = GroupId> + '_ {
        self.folders
            .iter()
            .filter(move |f| f.parent == id)
            .map(|f| f.group)
    }
    pub fn folder_path(&self, id: GroupId) -> Vec<GroupId> {
        let mut path = Vec::new();
        let mut current = Some(id);
        while let Some(id) = current {
            if path.contains(&id) || path.len() >= 17 {
                break;
            }
            path.push(id);
            current = self.folder_parent(id);
        }
        path.reverse();
        path
    }
    pub fn folder_label(&self, id: GroupId) -> String {
        self.folder_path(id)
            .iter()
            .filter_map(|id| self.groups.iter().find(|g| g.id == *id))
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    }
    pub(super) fn validate_folders(&self) -> Result<(), String> {
        if self.folders.len() > 127 {
            return Err("虚拟文件夹超过数量限制".into());
        }
        let mut seen = BTreeSet::new();
        for node in &self.folders {
            if !seen.insert(node.group)
                || node.group == self.fallback
                || Some(node.group) == self.native_recovery_group
                || !self.is_classification(node.group)
                || !self.is_classification(node.parent)
            {
                return Err("虚拟文件夹的归属、父级或 ID 无效".into());
            }
            for id in [node.group, node.parent] {
                if self
                    .presentation
                    .get(&id)
                    .is_some_and(|p| p.desktop.is_some())
                {
                    return Err("原生桌面归属不能包含虚拟文件夹".into());
                }
            }
            if self
                .presentation
                .get(&node.group)
                .is_some_and(|p| p.dock.is_some())
            {
                return Err("请先移出虚拟文件夹层级，再转为 Dock".into());
            }
            let mut visited = BTreeSet::new();
            let mut current = node.group;
            loop {
                if !visited.insert(current) {
                    return Err("虚拟文件夹不能形成循环".into());
                }
                if visited.len() > 17 {
                    return Err("虚拟文件夹最多 16 层".into());
                }
                let Some(parent) = self.folder_parent(current) else {
                    break;
                };
                current = parent;
            }
        }
        Ok(())
    }
    /// Unlink one folder and promote its children; never removes their groups.
    pub(super) fn unlink_folder(&mut self, id: GroupId) {
        let parent = self.folder_parent(id);
        if let Some(parent) = parent {
            for recovery in &mut self.native_recoveries {
                if recovery.previous_group == id {
                    recovery.previous_group = parent;
                }
            }
            for target in self
                .manual
                .values_mut()
                .chain(self.shell_manual.values_mut())
            {
                if *target == id {
                    *target = parent;
                }
            }
            for rule in &mut self.rules {
                if rule.target == id {
                    rule.target = parent;
                }
            }
            for child in &mut self.folders {
                if child.parent == id {
                    child.parent = parent;
                }
            }
        } else {
            self.folders.retain(|f| f.parent != id);
        }
        self.folders.retain(|f| f.group != id);
    }
}

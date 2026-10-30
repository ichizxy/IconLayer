use super::*;
use crate::domain::folders::{FolderLink, FolderNode};
impl Workspace {
    pub fn create_folder(
        &mut self,
        parent: GroupId,
        name: String,
        layout: BoxLayout,
    ) -> Result<GroupId, String> {
        let id = (1..)
            .find(|id| self.config.groups.iter().all(|g| g.id != *id))
            .ok_or("没有可用文件夹 ID")?;
        self.edit(|c| {
            c.groups.push(Group {
                id,
                name: name.trim().to_owned(),
                kind: GroupKind::Classification,
                layout,
            });
            c.folders.push(FolderNode {
                group: id,
                parent,
                hidden: false,
            });
            Ok(())
        })?;
        Ok(id)
    }
    pub fn reparent_folder(
        &mut self,
        id: GroupId,
        parent: Option<GroupId>,
        before: Option<GroupId>,
    ) -> Result<(), String> {
        self.edit(|c| {
            if c.folder_parent(id).is_none() {
                return Err("该项目不是虚拟文件夹".into());
            }
            if let Some(parent) = parent {
                c.folder_drop_allowed(id, parent, before)?;
            }
            if before == Some(id) {
                return if parent == c.folder_parent(id) {
                    Ok(())
                } else {
                    Err("排序位置无效".into())
                };
            }
            let hidden = c.folder_hidden(id);
            c.folders.retain(|f| f.group != id);
            if let Some(parent) = parent {
                let index = if let Some(before) = before {
                    c.folders
                        .iter()
                        .position(|f| f.group == before && f.parent == parent)
                        .ok_or("排序位置已失效")?
                } else {
                    c.folders.len()
                };
                c.folders.insert(
                    index,
                    FolderNode {
                        group: id,
                        parent,
                        hidden,
                    },
                );
            } else if before.is_some() {
                return Err("顶层盒子不能使用文件夹排序位置".into());
            }
            Ok(())
        })
    }
    pub fn folder_links(&self, parent: GroupId) -> Vec<FolderLink> {
        let counts: BTreeMap<_, _> = self
            .classified_items()
            .into_iter()
            .map(|(id, items)| (id, items.len()))
            .collect();
        self.folder_links_with_counts(parent, &counts)
    }
    pub(super) fn folder_links_with_counts(
        &self,
        parent: GroupId,
        counts: &BTreeMap<GroupId, usize>,
    ) -> Vec<FolderLink> {
        self.config
            .visible_folder_children(parent)
            .filter_map(|id| {
                let group = self.config.groups.iter().find(|g| g.id == id)?;
                Some(FolderLink {
                    id,
                    name: group.name.clone(),
                    entries: counts.get(&id).copied().unwrap_or(0)
                        + self.config.folder_children(id).count(),
                    hidden: self.config.folder_hidden(id),
                })
            })
            .collect()
    }
    /// Sets display flags only. A stale parent or any invalid node rejects the
    /// whole edit; node IDs never enter filesystem target collections.
    pub fn set_folders_hidden(
        &mut self,
        parent: GroupId,
        nodes: &[GroupId],
        hidden: bool,
    ) -> Result<(), String> {
        self.edit(|c| {
            if nodes.is_empty() || nodes.iter().any(|id| c.folder_parent(*id) != Some(parent)) {
                return Err("文件夹或其父级已改变，未调整隐藏状态".into());
            }
            for node in &mut c.folders {
                if nodes.contains(&node.group) {
                    node.hidden = hidden;
                }
            }
            Ok(())
        })
    }
}

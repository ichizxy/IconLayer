use super::*;
impl Config {
    /// Cheap preview: no cloning the filesystem catalog/config and no I/O.
    pub fn folder_drop_allowed(
        &self,
        id: GroupId,
        parent: GroupId,
        before: Option<GroupId>,
    ) -> Result<(), String> {
        let source_parent = self.folder_parent(id).ok_or("源文件夹已经失效")?;
        if !self.is_classification(parent)
            || self
                .presentation
                .get(&parent)
                .is_some_and(|p| p.desktop.is_some())
        {
            return Err("虚拟文件夹只能放到分类分组，不能伪装为真实目录内容".into());
        }
        if let Some(before) = before {
            if before == id && parent == source_parent {
                return Ok(());
            }
            if self.folder_parent(before) != Some(parent) {
                return Err("排序位置已失效".into());
            }
        }
        let path = self.folder_path(parent);
        if path.contains(&id) {
            return Err("不能放入自身或后代文件夹".into());
        }
        let height = self
            .folders
            .iter()
            .filter_map(|node| {
                let path = self.folder_path(node.group);
                path.iter()
                    .position(|p| *p == id)
                    .map(|i| path.len() - i - 1)
            })
            .max()
            .unwrap_or(0);
        if path.len() + 1 + height > 17 {
            return Err("虚拟文件夹最多 16 层".into());
        }
        Ok(())
    }
}

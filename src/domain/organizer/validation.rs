use super::*;

impl Config {
    pub fn validate(&self) -> Result<(), String> {
        self.preferences.appearance.validate()?;
        self.preferences.filenames.validate()?;
        self.preferences.shortcuts.validate()?;
        self.validate_folders()?;
        if self.remembered.len() > 32768 {
            return Err("备份项目超过 32768 项限制".into());
        }
        let mut remembered = BTreeSet::new();
        for item in &self.remembered {
            if let Some(shortcut) = &item.metadata.shortcut {
                shortcut.validate()?;
            }
            if !remembered.insert(&item.target)
                || item.name.contains('\0')
                || item.name.len() > 32768
            {
                return Err("备份项目名称或标识无效".into());
            }
            match &item.target {
                ItemTarget::FileSystem(path)
                    if !path.is_absolute() || !self.references.contains(path) =>
                {
                    return Err("备份文件必须是有效引用".into());
                }
                ItemTarget::Shell(id) if !valid_shell_id(id) => {
                    return Err("备份系统项目标识无效".into());
                }
                _ => {}
            }
        }
        if self.schema != CURRENT_SCHEMA {
            return Err(format!("不支持配置版本 {}", self.schema));
        }
        if self.groups.is_empty() || self.groups.len() > 128 {
            return Err("盒子数量必须为 1–128".into());
        }
        let mut ids = BTreeSet::new();
        for group in &self.groups {
            if self
                .presentation
                .get(&group.id)
                .is_none_or(|p| p.dock.is_none() && p.desktop.is_none())
                && !self.effective_appearance(group.id).title_visible
                && group.layout.collapsed
            {
                return Err("无标题栏盒子不能保持折叠状态".into());
            }
            if !ids.insert(group.id)
                || group.name.trim().is_empty()
                || group.name.contains('\0')
                || group.name.chars().count() > 120
            {
                return Err("盒子 ID 重复或名称无效".into());
            }
            if group.layout.rect.width < 1
                || group.layout.rect.height < 1
                || group.layout.rect.width > 16384
                || group.layout.rect.height > 16384
            {
                return Err("盒子尺寸无效".into());
            }
            if let GroupKind::Directory { root } = &group.kind {
                if !root.is_absolute() {
                    return Err("目录映射需要绝对路径".into());
                }
            }
        }
        if !self.is_classification(self.fallback) {
            return Err("未分类盒子不存在或不是分类盒子".into());
        }
        if self.layer_order.len() > 128
            || self.layer_order.iter().collect::<BTreeSet<_>>().len() != self.layer_order.len()
            || self.layer_order.iter().any(|id| !ids.contains(id))
        {
            return Err("盒子层序包含重复、已移除的分组或超过数量限制".into());
        }
        for (id, presentation) in &self.presentation {
            if !ids.contains(id) {
                return Err("显示设置指向不存在的盒子".into());
            }
            presentation.validate()?;
        }
        if self.rules.iter().any(|r| !self.is_classification(r.target))
            || self.manual.values().any(|id| !self.is_classification(*id))
            || self
                .shell_manual
                .values()
                .any(|id| !self.is_classification(*id))
        {
            return Err("规则或手动归属指向无效的分类盒子".into());
        }
        if self
            .manual
            .keys()
            .chain(self.references.iter())
            .any(|path| !path.is_absolute())
        {
            return Err("文件映射需要绝对路径".into());
        }
        if self.shell_manual.keys().any(|id| !valid_shell_id(id)) {
            return Err("系统项目标识无效".into());
        }
        crate::domain::native_reference::validate(self)?;
        Ok(())
    }
}

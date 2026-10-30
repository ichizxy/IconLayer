use super::*;

impl BoxSession {
    pub fn item_label(&self, index: usize) -> Option<String> {
        let item = self.items.get(index)?;
        let name = self.filenames.display_name(item);
        Some(
            if item.availability == Availability::Missing || item.target_missing() {
                format!("⚠ {name}")
            } else if item.display_warning() {
                format!("! {name}")
            } else {
                name
            },
        )
    }
    pub(super) fn append_item_warnings(&mut self) {
        let missing = self
            .items
            .iter()
            .filter(|i| i.availability == Availability::Missing)
            .count();
        let targets = self.items.iter().filter(|i| i.target_missing()).count();
        let inaccessible = self
            .items
            .iter()
            .filter(|i| matches!(i.availability, Availability::Inaccessible(_)))
            .count();
        let links = self
            .items
            .iter()
            .filter(|i| i.shortcut_status().is_some_and(|s| s.warning()) && !i.target_missing())
            .count();
        for (count, label) in [
            (missing, "⚠ 失效"),
            (targets, "⚠ 目标不存在"),
            (inaccessible, "不可访问"),
            (links, "快捷方式异常"),
        ] {
            if count > 0 {
                self.status.push_str(&format!(" · {label} {count}"));
            }
        }
    }
    pub fn full_name(&self, index: usize) -> Option<String> {
        if let Some(folder) = self.folder_at(index) {
            return Some(format!(
                "{}\n虚拟文件夹 · {} 项{}\n仅整理映射，真实文件位置保持不变",
                folder.name,
                folder.entries,
                if folder.hidden {
                    " · 已隐藏（预览）"
                } else {
                    ""
                }
            ));
        }
        let item = self.items.get(index)?;
        if self.synthetic {
            return Some(item.name.clone());
        }
        let mut state = match &item.availability {
            Availability::Available => String::new(),
            Availability::Missing => "\n映射失效：文件不存在".into(),
            Availability::Inaccessible(error) => format!("\n无法访问：{error}"),
        };
        if let Some(shortcut) = item.shortcut_status() {
            state.push('\n');
            state.push_str(&shortcut.description());
        }
        Some(match &item.target {
            ItemTarget::FileSystem(path) => format!(
                "{}\n{}{state}",
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy(),
                path.display()
            ),
            ItemTarget::Shell(_) => format!(
                "{}\n系统项目 · {}打开；拖到分类盒子调整分组，拖出仅提供链接{state}",
                item.name,
                if self
                    .presentation
                    .dock
                    .as_ref()
                    .is_some_and(|d| d.options.single_click)
                {
                    "单击"
                } else {
                    "双击"
                }
            ),
        })
    }
}

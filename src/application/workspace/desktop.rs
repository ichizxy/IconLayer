use super::*;
use crate::domain::{
    desktop_surface::DesktopSurface,
    presentation::{BoxPresentation, SortKey},
};

impl Workspace {
    pub fn belongs_to_native_desktop(&self, target: &ItemTarget) -> bool {
        match target {
            ItemTarget::FileSystem(path) => path
                .parent()
                .is_some_and(|root| self.desktop_roots.contains(root)),
            ItemTarget::Shell(_) => self.shell_items.iter().any(|item| &item.target == target),
        }
    }
    pub fn dissolve_group(&mut self, id: GroupId, monitors: &[Monitor]) -> Result<(), String> {
        if self.config.folder_parent(id).is_some() {
            return self.remove_group(id);
        }
        let group = self
            .config
            .groups
            .iter()
            .find(|g| g.id == id)
            .cloned()
            .ok_or("盒子不存在")?;
        let mut next = self.clone();
        if matches!(group.kind, GroupKind::Classification) {
            let items = next.classified_items().remove(&id).unwrap_or_default();
            let mut targets = Vec::new();
            for item in items {
                if item.availability == Availability::Available
                    && next.belongs_to_native_desktop(&item.target)
                {
                    targets.push(item.target);
                } else {
                    // Dissolving never moves an external reference onto Desktop.
                    next.config.remove_target(&item.target);
                }
            }
            if !targets.is_empty() || next.config.fallback == id {
                let monitor = monitors
                    .iter()
                    .find(|m| m.name == group.layout.monitor)
                    .or_else(|| monitors.iter().find(|m| m.primary))
                    .or_else(|| monitors.first())
                    .ok_or("显示器暂不可用，未解散盒子")?;
                let desktop = next.native_desktop_group(monitor)?;
                if !targets.is_empty() {
                    next.map_drop(&targets, desktop)?;
                }
                // The fallback remains visible on the native desktop; do not
                // silently recreate the just-dissolved box under the same ID.
                if next.config.fallback == id {
                    next.config.fallback = desktop;
                }
            }
        }
        next.remove_group(id)?;
        self.config = next.config;
        Ok(())
    }
    /// Existing desktop members only change organizer membership. Explorer owns
    /// the actual grid/positions; no synthetic capacity or duplicate file move.
    pub fn release_to_desktop(
        &mut self,
        targets: &[ItemTarget],
        monitor: &Monitor,
        _: (i32, i32),
    ) -> Result<GroupId, String> {
        if targets.is_empty() {
            return Err("拖放项目为空".into());
        }
        if targets
            .iter()
            .any(|target| !self.belongs_to_native_desktop(target))
        {
            return Err("外部引用需要由 Windows 执行真实移动，不能伪装为原生桌面内容".into());
        }
        let mut next = self.clone();
        let id = next.native_desktop_group(monitor)?;
        next.map_drop(targets, id)?;
        let display = next
            .config
            .presentation
            .get_mut(&id)
            .ok_or("原生桌面归属不存在")?;
        for target in targets {
            display.hidden.remove(target);
        }
        next.config.validate()?;
        self.config = next.config;
        Ok(id)
    }
    fn native_desktop_group(&mut self, monitor: &Monitor) -> Result<GroupId, String> {
        if let Some(group) = self.config.groups.iter().find(|g| {
            g.layout.monitor == monitor.name
                && self
                    .config
                    .presentation
                    .get(&g.id)
                    .is_some_and(|p| p.desktop.is_some())
        }) {
            return Ok(group.id);
        }
        let id = self.create_group(
            format!("桌面 · {}", monitor.name),
            GroupKind::Classification,
            BoxLayout {
                rect: monitor.work,
                monitor: monitor.name.clone(),
                collapsed: false,
                opacity: 0,
                pass_blank: true,
            },
        )?;
        self.config.presentation.insert(
            id,
            BoxPresentation {
                desktop: Some(DesktopSurface::default()),
                locked: true,
                sort: SortKey::Manual,
                ..Default::default()
            },
        );
        Ok(id)
    }
}

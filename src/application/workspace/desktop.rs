use super::*;
use crate::domain::{
    desktop_surface::{DesktopPosition, DesktopSurface},
    presentation::{BoxPresentation, SortKey, ViewMode},
};

impl Workspace {
    /// Every configured desktop root must have a complete observation before
    /// replacing Explorer's presentation. Missing roots are complete absence;
    /// partial/inaccessible or not-yet-scanned roots are not an empty desktop.
    pub fn desktop_sources_ready(&self) -> bool {
        self.desktop_roots.iter().all(|root| {
            self.snapshots.get(root).is_some_and(|snapshot| {
                matches!(
                    snapshot.state,
                    DirectoryState::Ready | DirectoryState::Missing
                )
            })
        })
    }
    /// Prepare every connected monitor transactionally, including empty drop areas.
    /// Never discard ownership on a disconnected monitor during takeover.
    pub fn prepare_desktop_surfaces(&mut self, monitors: &[Monitor]) -> Result<bool, String> {
        if monitors.is_empty()
            || monitors
                .iter()
                .any(|m| m.dpi == 0 || m.work.width <= 0 || m.work.height <= 0)
        {
            return Err("显示器参数无效，未准备桌面接管".into());
        }
        let mut next = self.clone();
        for group in &next.config.groups {
            if next
                .config
                .presentation
                .get(&group.id)
                .is_some_and(|p| p.desktop.is_some())
                && !monitors.iter().any(|m| m.name == group.layout.monitor)
            {
                return Err("存在未连接显示器的散放归属，请连接显示器后重试".into());
            }
        }
        let mut changed = false;
        for monitor in monitors {
            let count = next.config.groups.len();
            let id = next.native_desktop_group(monitor)?;
            changed |= next.config.groups.len() != count;
            let group = next.config.groups.iter_mut().find(|g| g.id == id).unwrap();
            changed |= group.layout.rect != monitor.work
                || group.layout.collapsed
                || group.layout.pass_blank;
            group.layout.rect = monitor.work;
            group.layout.collapsed = false;
            group.layout.pass_blank = false;
        }
        next.config.validate()?;
        self.config = next.config;
        Ok(changed)
    }
    /// Populate legacy ownership-only surfaces and reconcile complete snapshots.
    /// Incomplete sources and disconnected monitors retain their saved layout.
    pub fn layout_desktops(&mut self, monitors: &[Monitor]) -> Result<bool, String> {
        if !self
            .config
            .presentation
            .values()
            .any(|p| p.desktop.is_some())
        {
            return Ok(false);
        }
        if !self.desktop_sources_ready()
            || (!self.shell_snapshot_ready
                && self
                    .config
                    .presentation
                    .values()
                    .filter_map(|p| p.desktop.as_ref())
                    .flat_map(|d| &d.positions)
                    .any(|p| matches!(p.target, ItemTarget::Shell(_))))
        {
            return Ok(false);
        }
        let mut members = self.classified_items();
        let mut next = self.config.clone();
        let mut changed = false;
        for group in &mut next.groups {
            let Some(display) = next
                .presentation
                .get_mut(&group.id)
                .filter(|p| p.desktop.is_some())
            else {
                continue;
            };
            let Some(monitor) = monitors.iter().find(|m| m.name == group.layout.monitor) else {
                continue;
            };
            if monitor.dpi == 0 || monitor.work.width <= 0 || monitor.work.height <= 0 {
                return Err("散放显示器参数无效，未修改布局".into());
            }
            let targets: Vec<_> = members
                .remove(&group.id)
                .unwrap_or_default()
                .into_iter()
                .map(|i| i.target)
                .collect();
            let columns = ((i64::from(monitor.work.width) * 96 / i64::from(monitor.dpi))
                / i64::from(display.view.icon_size() + 48))
            .clamp(1, 32768) as i32;
            let grid = display.desktop.as_mut().unwrap();
            let before = grid.clone();
            grid.reflow(
                &targets,
                columns,
                (display.view.icon_size() + 48, display.view.icon_size() + 52),
            )?;
            changed |= *grid != before || group.layout.rect != monitor.work;
            group.layout.rect = monitor.work;
        }
        if changed {
            next.validate()?;
            self.config = next;
        }
        Ok(changed)
    }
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
                    next.release_to_desktop(&targets, monitor, (monitor.work.x, monitor.work.y))?;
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
    /// Commit membership and logical grid coordinates together, without file IO.
    /// The runtime's native presentation remains until desktop takeover is ready.
    pub fn release_to_desktop(
        &mut self,
        targets: &[ItemTarget],
        monitor: &Monitor,
        point: (i32, i32),
    ) -> Result<GroupId, String> {
        if targets.is_empty() {
            return Err("拖放项目为空".into());
        }
        let moving: BTreeSet<_> = targets.iter().collect();
        if moving.len() != targets.len()
            || monitor.dpi == 0
            || !monitor.work.contains(point.0, point.1)
        {
            return Err("散放位置、显示器或项目批次无效".into());
        }
        let available: BTreeSet<_> = self
            .classified_items()
            .into_values()
            .flatten()
            .filter(|item| item.availability == Availability::Available)
            .map(|item| item.target)
            .collect();
        if targets
            .iter()
            .any(|target| !self.belongs_to_native_desktop(target) || !available.contains(target))
        {
            return Err("外部引用需要由 Windows 执行真实移动，不能伪装为原生桌面内容".into());
        }
        let mut next = self.clone();
        let id = next.native_desktop_group(monitor)?;
        next.map_drop(targets, id)?;
        let mut members: Vec<_> = next
            .classified_items()
            .remove(&id)
            .unwrap_or_default()
            .into_iter()
            .map(|item| item.target)
            .filter(|target| !moving.contains(target))
            .collect();
        members.extend_from_slice(targets);
        let display = next
            .config
            .presentation
            .get_mut(&id)
            .ok_or("原生桌面归属不存在")?;
        for target in targets {
            display.hidden.remove(target);
        }
        let logical = |value: i64| (value * 96 / i64::from(monitor.dpi)).clamp(0, 65536) as i32;
        let columns =
            (logical(i64::from(monitor.work.width)) / (display.view.icon_size() + 48)).max(1);
        let cell = (display.view.icon_size() + 48, display.view.icon_size() + 52);
        let grid = display.desktop.as_mut().ok_or("散放坐标不存在")?;
        grid.positions.retain(|p| !moving.contains(&p.target));
        for target in targets {
            grid.positions.push(DesktopPosition {
                target: target.clone(),
                x: logical(i64::from(point.0) - i64::from(monitor.work.x)),
                y: logical(i64::from(point.1) - i64::from(monitor.work.y)),
            });
        }
        grid.reflow(&members, columns, cell)?;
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
                view: ViewMode::MediumIcons,
                ..Default::default()
            },
        );
        Ok(id)
    }
}

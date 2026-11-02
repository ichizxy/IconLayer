use super::*;
use crate::domain::desktop_surface::{DesktopPosition, NativeDesktopPosition};

impl Workspace {
    /// Import and resolve the complete grid as one configuration transaction.
    /// A later reflow failure must not consume the legacy empty-layout state.
    pub fn migrate_desktop_layout(
        &mut self,
        positions: &[NativeDesktopPosition],
        monitors: &[Monitor],
    ) -> Result<bool, String> {
        let mut staged = self.clone();
        let imported = staged.import_desktop_positions(positions, monitors)?;
        let reflowed = staged.layout_desktops(monitors)?;
        if imported || reflowed {
            staged.config.validate()?;
            self.config = staged.config;
        }
        Ok(imported || reflowed)
    }

    /// Seed only legacy empty grids. Existing user coordinates always win.
    /// Ownership is unchanged; unknown/ambiguous/out-of-monitor entries are ignored.
    pub fn import_desktop_positions(
        &mut self,
        positions: &[NativeDesktopPosition],
        monitors: &[Monitor],
    ) -> Result<bool, String> {
        if !self.desktop_sources_ready() {
            return Ok(false);
        }
        let key = |target: &ItemTarget| match target {
            ItemTarget::FileSystem(path) => (
                false,
                path.to_string_lossy()
                    .replace('/', "\\")
                    .to_ascii_lowercase(),
            ),
            ItemTarget::Shell(name) => (true, name.to_ascii_lowercase()),
        };
        let mut observed = BTreeMap::new();
        for position in positions {
            observed
                .entry(key(&position.target))
                .or_insert_with(Vec::new)
                .push(position);
        }
        let members = self.classified_items();
        let mut counts = BTreeMap::new();
        for item in members.values().flatten() {
            *counts.entry(key(&item.target)).or_insert(0usize) += 1;
        }
        let mut next = self.config.clone();
        let mut changed = false;
        for group in &next.groups {
            let Some(display) = next.presentation.get_mut(&group.id) else {
                continue;
            };
            let Some(grid) = display.desktop.as_mut().filter(|d| d.positions.is_empty()) else {
                continue;
            };
            let Some(monitor) = monitors.iter().find(|m| m.name == group.layout.monitor) else {
                continue;
            };
            if monitor.dpi == 0 || monitor.work.width <= 0 || monitor.work.height <= 0 {
                return Err("导入桌面位置的显示器参数无效".into());
            }
            for item in members.get(&group.id).into_iter().flatten() {
                if counts.get(&key(&item.target)) != Some(&1)
                    || !self.belongs_to_native_desktop(&item.target)
                {
                    continue;
                }
                let Some(points) = observed.get(&key(&item.target)).filter(|p| p.len() == 1) else {
                    continue;
                };
                let point = points[0];
                if !monitor.work.contains(point.x, point.y) {
                    continue;
                }
                let logical =
                    |value: i64| (value * 96 / i64::from(monitor.dpi)).clamp(0, 65536) as i32;
                grid.positions.push(DesktopPosition {
                    target: item.target.clone(),
                    x: logical(i64::from(point.x) - i64::from(monitor.work.x)),
                    y: logical(i64::from(point.y) - i64::from(monitor.work.y)),
                });
                changed = true;
            }
        }
        if changed {
            next.validate()?;
            self.config = next;
        }
        Ok(changed)
    }
}

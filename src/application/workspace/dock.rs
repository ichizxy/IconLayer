use super::*;
use crate::domain::dock::{DockAnchor, DockOptions, DockPresentation};

impl Workspace {
    pub fn configure_dock(
        &mut self,
        id: GroupId,
        options: Option<DockOptions>,
        monitors: &[Monitor],
    ) -> Result<(), String> {
        if options.is_none()
            && self
                .config
                .presentation
                .get(&id)
                .is_none_or(|p| p.dock.is_none())
        {
            return if self.config.groups.iter().any(|g| g.id == id) {
                Ok(())
            } else {
                Err("盒子不存在".into())
            };
        }
        if let Some(options) = &options {
            options.validate()?;
        }
        let count = self
            .project()
            .into_iter()
            .find(|g| g.group.id == id)
            .ok_or("盒子不存在")?
            .entry_count();
        self.edit(|config| {
            let title_visible = config.effective_appearance(id).title_visible;
            let group = config
                .groups
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or("盒子不存在")?;
            let display = config.presentation.entry(id).or_default();
            if display.desktop.is_some() {
                return Err("原生桌面归属没有 Dock 窗口".into());
            }
            if let Some(options) = options {
                let original = display
                    .dock
                    .as_ref()
                    .map_or_else(|| group.layout.clone(), |d| d.box_layout.clone());
                group.layout.collapsed = false;
                group.layout.rect = options.geometry(count, &group.layout, monitors);
                group.layout.recover(monitors);
                display.dock = Some(DockPresentation {
                    options,
                    box_layout: original,
                });
            } else if let Some(dock) = display.dock.take() {
                group.layout = dock.box_layout;
                if !title_visible {
                    group.layout.collapsed = false;
                }
                group.layout.recover(monitors);
            }
            Ok(())
        })
    }
    pub fn layout_docks(&mut self, monitors: &[Monitor]) -> Result<(), String> {
        if !self.config.presentation.values().any(|p| p.dock.is_some()) {
            return Ok(());
        }
        let counts: BTreeMap<_, _> = self
            .project()
            .into_iter()
            .map(|g| (g.group.id, g.entry_count()))
            .collect();
        self.edit(|config| {
            for group in &mut config.groups {
                if let Some(dock) = config
                    .presentation
                    .get(&group.id)
                    .and_then(|p| p.dock.as_ref())
                {
                    group.layout.collapsed = false;
                    group.layout.rect = dock.options.geometry(
                        *counts.get(&group.id).unwrap_or(&0),
                        &group.layout,
                        monitors,
                    );
                    group.layout.recover(monitors);
                }
            }
            Ok(())
        })
    }
    /// Explicit user geometry changes release anchoring. Capturing an unchanged
    /// layout or recovering a display does not silently convert its anchor.
    pub fn update_dock_layout(
        &mut self,
        id: GroupId,
        layout: BoxLayout,
        monitors: &[Monitor],
    ) -> Result<(), String> {
        if self
            .config
            .presentation
            .get(&id)
            .is_none_or(|p| p.dock.is_none())
        {
            return self.update_layout(id, layout, monitors);
        }
        let mut next = self.clone();
        let old = next
            .config
            .groups
            .iter()
            .find(|g| g.id == id)
            .ok_or("盒子不存在")?
            .layout
            .rect;
        if old != layout.rect {
            if let Some(dock) = next
                .config
                .presentation
                .get_mut(&id)
                .and_then(|p| p.dock.as_mut())
            {
                let vertical = dock.options.vertical();
                dock.options.anchor = DockAnchor::Free;
                dock.options.direction = if vertical {
                    crate::domain::dock::DockDirection::Vertical
                } else {
                    crate::domain::dock::DockDirection::Horizontal
                };
                let length = if vertical {
                    layout.rect.height
                } else {
                    layout.rect.width
                };
                if (if vertical { old.height } else { old.width }) != length {
                    let dpi = monitors
                        .iter()
                        .find(|m| m.name == layout.monitor)
                        .map_or(96, |m| m.dpi.max(1));
                    dock.options.max_length = ((i64::from(length) * 96 + i64::from(dpi) / 2)
                        / i64::from(dpi))
                    .clamp(120, 3840) as u16;
                }
            }
        }
        next.update_layout(id, layout, monitors)?;
        next.layout_docks(monitors)?;
        self.config = next.config;
        Ok(())
    }
}

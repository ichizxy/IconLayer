use super::*;

impl State {
    pub(super) fn request_visible_icons(&mut self) {
        if !self.shown || self.app.synthetic || self.app.layout.collapsed {
            self.icon_demand.clear();
            return;
        }
        let size = self
            .app
            .presentation
            .dock
            .as_ref()
            .map_or_else(
                || self.view.icon_size(&self.app),
                |d| self.view.px(d.options.peak_icon()),
            )
            .clamp(16, 256) as u32;
        if self.icon_size != size {
            self.icon_size = size;
            self.invalidate_icons();
        }
        let Some(shell) = &self.shell else {
            return;
        };
        let visible: BTreeSet<_> = self
            .app
            .items
            .iter()
            .skip(self.view.first_index(&self.app))
            .take(self.view.rows(&self.app))
            .enumerate()
            .filter(|(slot, _)| {
                self.view
                    .item_rect(&self.app, *slot)
                    .intersects(self.view.viewport(&self.app))
            })
            .map(|(_, item)| item.target.clone())
            .collect();
        self.icon_demand.retain_visible(&visible);
        for target in visible {
            if self.app.icons.contains_key(&target)
                || self.failed_icons.contains(&target)
                || self.icon_demand.requested(&target)
            {
                continue;
            }
            let request = IconRequest {
                owner: self.owner,
                target: target.clone(),
                size,
                generation: self.icon_generation,
            };
            if !self.pending_icons.contains(&request) && shell.request_icon(request.clone()) {
                self.pending_icons.insert(request);
                self.icon_demand.mark_requested(target);
            }
        }
    }
    pub(super) fn apply_shell_events(&mut self) {
        let events = self
            .shell
            .as_ref()
            .map(|worker| worker.drain())
            .unwrap_or_default();
        for event in events {
            self.apply_shell_event(event);
        }
        self.redraw();
    }
    pub(super) fn apply_shell_event(&mut self, event: ShellEvent) {
        match event {
            ShellEvent::Renamed { result, .. } => match result {
                Ok(_) => {
                    if let Some(feed) = &self.feed {
                        feed.refresh();
                    }
                }
                Err(error) => self.app.status = format!("重命名失败：{error}"),
            },
            ShellEvent::Icon { request, result } => {
                self.pending_icons.remove(&request);
                if request.generation != self.icon_generation || request.size != self.icon_size {
                    return;
                }
                self.icon_order.retain(|target| *target != request.target);
                self.icon_order.push_back(request.target.clone());
                match result {
                    Ok(image) => {
                        self.app.icons.insert(request.target, image);
                    }
                    Err(_) => {
                        self.failed_icons.insert(request.target);
                    }
                }
                while self.icon_order.len() > 128 {
                    if let Some(path) = self.icon_order.pop_front() {
                        self.app.icons.remove(&path);
                        self.failed_icons.remove(&path);
                    }
                }
            }
            ShellEvent::Opened {
                result: Err(error), ..
            } => self.app.status = format!("打开失败：{error}"),
            ShellEvent::Opened { .. } => {}
            ShellEvent::DesktopItems(_) => {}
            ShellEvent::DesktopPositioned(_) => {}
            ShellEvent::Failed(error) => {
                self.app.status = format!("Shell 服务不可用：{error}");
                self.shell = None;
            }
        }
    }
}

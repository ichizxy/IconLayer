use super::*;
impl State {
    pub(super) fn clear_dock_hover(&mut self) {
        let changed = self.app.dock_hover.strength != 0.0;
        self.dock_motion.cancel();
        self.dock_pointer = None;
        self.app.dock_hover = Default::default();
        if !self.scroll_motion.active() {
            self.scroll_clock = None;
            self.scroll_tick = None;
        }
        if changed {
            self.redraw();
        }
    }
    pub(super) fn update_dock_hover(&mut self, point: Option<(i32, i32)>) {
        if !self.shown {
            return;
        }
        let Some(options) = self
            .app
            .presentation
            .dock
            .as_ref()
            .map(|d| d.options.clone())
            .filter(|o| o.zoom)
        else {
            return;
        };
        if point == self.dock_pointer {
            return;
        }
        self.dock_pointer = point;
        let focus = point.and_then(|(x, y)| self.view.dock_focus_at(&self.app, x, y));
        if let Some(hover) =
            self.dock_motion
                .target(self.app.dock_hover, focus, options.transition_ms)
        {
            self.app.dock_hover = hover;
            self.redraw();
        }
        if self.dock_motion.active() && self.scroll_clock.is_none() {
            self.start_scroll_clock();
        }
        if point.is_some() {
            unsafe {
                let mut request = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.front,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut request);
            }
        }
        if let Some(tip) = &mut self.tooltip {
            tip.clear();
        }
    }
    pub(super) fn dock_tooltip(&mut self) {
        let Some((x, y)) = self.dock_pointer else {
            return;
        };
        if !self
            .app
            .presentation
            .dock
            .as_ref()
            .is_some_and(|d| d.options.tooltips)
        {
            return;
        }
        let index = match self.view.hit(&self.app, x, y) {
            Hit::Item(index) => index,
            Hit::Folder(id) => match self.app.folder_index(id) {
                Some(index) => index,
                None => return,
            },
            _ => return,
        };
        if let Some(text) = self.app.full_name(index) {
            let rect = self
                .view
                .item_rect(&self.app, index - self.view.first_index(&self.app));
            if let Some(tip) = &mut self.tooltip {
                tip.show_for(&text, rect);
            }
        }
    }
}

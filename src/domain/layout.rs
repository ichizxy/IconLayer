use serde::{Deserialize, Serialize};
pub const COLLAPSED_LOGICAL_HEIGHT: i32 = 40;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn intersection(self, other: Self) -> Self {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        Self {
            x,
            y,
            width: self
                .x
                .saturating_add(self.width)
                .min(other.x.saturating_add(other.width))
                .saturating_sub(x)
                .max(0),
            height: self
                .y
                .saturating_add(self.height)
                .min(other.y.saturating_add(other.height))
                .saturating_sub(y)
                .max(0),
        }
    }
    pub fn intersects(self, other: Self) -> bool {
        self.width > 0
            && self.height > 0
            && other.width > 0
            && other.height > 0
            && self.x < other.x.saturating_add(other.width)
            && other.x < self.x.saturating_add(self.width)
            && self.y < other.y.saturating_add(other.height)
            && other.y < self.y.saturating_add(self.height)
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.width)
            && y < self.y.saturating_add(self.height)
    }

    pub fn fit(self, area: Self) -> Self {
        let width = self.width.clamp(1, area.width.max(1));
        let height = self.height.clamp(1, area.height.max(1));
        Self {
            x: self
                .x
                .clamp(area.x, area.x.saturating_add(area.width - width)),
            y: self
                .y
                .clamp(area.y, area.y.saturating_add(area.height - height)),
            width,
            height,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Monitor {
    pub name: String,
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoxLayout {
    pub rect: Rect,
    pub monitor: String,
    pub collapsed: bool,
    pub opacity: u8,
    pub pass_blank: bool,
}

impl Default for BoxLayout {
    fn default() -> Self {
        Self {
            rect: Rect {
                x: 80,
                y: 100,
                width: 420,
                height: 440,
            },
            monitor: String::new(),
            collapsed: false,
            opacity: 130,
            pass_blank: false,
        }
    }
}

impl BoxLayout {
    /// Recover even when the saved display no longer exists. Physical coordinates
    /// are clamped to one current work area; a disconnected display is not trusted.
    pub fn recover(&mut self, monitors: &[Monitor]) {
        let target = monitors
            .iter()
            .find(|m| m.name == self.monitor)
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.work.contains(self.rect.x, self.rect.y))
            })
            .or_else(|| monitors.iter().find(|m| m.primary))
            .or_else(|| monitors.first());
        if let Some(monitor) = target {
            if self.collapsed {
                let expanded_height = self.rect.height.clamp(1, monitor.work.height.max(1));
                let dpi = if monitor.dpi == 0 {
                    96
                } else {
                    monitor.dpi.clamp(48, 768)
                };
                let visible_height =
                    (i64::from(COLLAPSED_LOGICAL_HEIGHT) * i64::from(dpi) + 48) / 96;
                self.rect = Rect {
                    height: visible_height as i32,
                    ..self.rect
                }
                .fit(monitor.work);
                // Recover the visible title while retaining its expanded height.
                self.rect.height = expanded_height;
            } else {
                self.rect = self.rect.fit(monitor.work);
            }
            self.monitor.clone_from(&monitor.name);
        }
    }
}

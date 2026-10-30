//! Dock appearance and geometry. Files, windows and monitor enumeration belong
//! to the callers; a Dock is another presentation of a mapping group.
use super::layout::{BoxLayout, Monitor, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockAnchor {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
    Free,
}
impl DockAnchor {
    pub const ALL: [Self; 5] = [Self::Bottom, Self::Top, Self::Left, Self::Right, Self::Free];
    pub fn label(self) -> &'static str {
        match self {
            Self::Bottom => "底部居中",
            Self::Top => "顶部居中",
            Self::Left => "左侧居中",
            Self::Right => "右侧居中",
            Self::Free => "自由位置",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockDirection {
    #[default]
    Horizontal,
    Vertical,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DockOptions {
    pub anchor: DockAnchor,
    pub direction: DockDirection,
    pub icon_size: u16,
    pub gap: u16,
    pub max_length: u16,
    pub show_names: bool,
    pub tooltips: bool,
    pub single_click: bool,
    pub zoom: bool,
    pub zoom_percent: u16,
    pub influence_radius: u16,
    pub transition_ms: u16,
    pub name_size: u16,
}
impl Default for DockOptions {
    fn default() -> Self {
        Self {
            anchor: DockAnchor::Bottom,
            direction: DockDirection::Horizontal,
            icon_size: 48,
            gap: 8,
            max_length: 960,
            show_names: false,
            tooltips: true,
            single_click: true,
            zoom: false,
            zoom_percent: 200,
            influence_radius: 180,
            transition_ms: 140,
            name_size: 14,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockPresentation {
    pub options: DockOptions,
    /// Returning to a box restores its geometry instead of leaving a short strip.
    pub box_layout: BoxLayout,
}
impl DockOptions {
    pub fn validate(&self) -> Result<(), String> {
        if !(16..=160).contains(&self.icon_size)
            || self.gap > 160
            || !(120..=3840).contains(&self.max_length)
            || !(100..=400).contains(&self.zoom_percent)
            || !(20..=600).contains(&self.influence_radius)
            || self.transition_ms > 2000
            || !(8..=32).contains(&self.name_size)
        {
            return Err("Dock 范围：图标 16–160、间距 0–160、长度 120–3840、放大 100–400%、影响 20–600、过渡 0–2000ms、字号 8–32".into());
        }
        Ok(())
    }
    pub fn vertical(&self) -> bool {
        match self.anchor {
            DockAnchor::Left | DockAnchor::Right => true,
            DockAnchor::Top | DockAnchor::Bottom => false,
            DockAnchor::Free => self.direction == DockDirection::Vertical,
        }
    }
    pub fn cell(&self) -> i32 {
        i32::from(self.icon_size)
            + 16
            + i32::from(self.gap)
            + if self.vertical() && self.show_names {
                self.name_height()
            } else {
                0
            }
    }
    pub fn cross(&self) -> i32 {
        i32::from(self.icon_size)
            + 16
            + if !self.vertical() && self.show_names {
                self.name_height()
            } else {
                0
            }
    }
    pub fn name_height(&self) -> i32 {
        i32::from(self.name_size) + 14
    }
    pub fn peak_icon(&self) -> i32 {
        if self.zoom {
            (i32::from(self.icon_size) * i32::from(self.zoom_percent) + 99) / 100
        } else {
            i32::from(self.icon_size)
        }
    }
    pub fn geometry(&self, items: usize, saved: &BoxLayout, monitors: &[Monitor]) -> Rect {
        let Some(monitor) = monitors
            .iter()
            .find(|m| m.name == saved.monitor)
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.work.contains(saved.rect.x, saved.rect.y))
            })
            .or_else(|| monitors.iter().find(|m| m.primary))
            .or_else(|| monitors.first())
        else {
            return saved.rect;
        };
        let dpi = i64::from(if monitor.dpi == 0 {
            96
        } else {
            monitor.dpi.clamp(48, 768)
        });
        let px = |value: i64| ((value * dpi + 48) / 96).clamp(1, i64::from(i32::MAX)) as i32;
        let reserve = i64::from(self.peak_icon() - i32::from(self.icon_size))
            * (items.clamp(1, 32768) as i64)
                .min((2 * i64::from(self.influence_radius) / i64::from(self.cell().max(1))) + 2);
        let length = px(
            (40 + (items.clamp(1, 32768) as i64) * i64::from(self.cell()) + reserve)
                .min(i64::from(self.max_length)),
        );
        let cross = px(i64::from(
            self.cross() + self.peak_icon() - i32::from(self.icon_size),
        ));
        let (width, height) = if self.vertical() {
            (cross, length)
        } else {
            (length, cross)
        };
        let area = monitor.work;
        let mut rect = Rect {
            width: width.min(area.width.max(1)),
            height: height.min(area.height.max(1)),
            ..saved.rect
        }
        .fit(area);
        let margin = px(12);
        let center_x = area.x.saturating_add((area.width - rect.width) / 2);
        let center_y = area.y.saturating_add((area.height - rect.height) / 2);
        match self.anchor {
            DockAnchor::Bottom => {
                rect.x = center_x;
                rect.y = area
                    .y
                    .saturating_add(area.height)
                    .saturating_sub(rect.height)
                    .saturating_sub(margin);
            }
            DockAnchor::Top => {
                rect.x = center_x;
                rect.y = area.y.saturating_add(margin);
            }
            DockAnchor::Left => {
                rect.x = area.x.saturating_add(margin);
                rect.y = center_y;
            }
            DockAnchor::Right => {
                rect.x = area
                    .x
                    .saturating_add(area.width)
                    .saturating_sub(rect.width)
                    .saturating_sub(margin);
                rect.y = center_y;
            }
            DockAnchor::Free => {}
        }
        rect.fit(area)
    }
}
impl DockPresentation {
    pub fn validate(&self) -> Result<(), String> {
        self.options.validate()?;
        if self.box_layout.rect.width < 1
            || self.box_layout.rect.height < 1
            || self.box_layout.rect.width > 16384
            || self.box_layout.rect.height > 16384
        {
            return Err("Dock 的原盒子布局无效".into());
        }
        Ok(())
    }
}

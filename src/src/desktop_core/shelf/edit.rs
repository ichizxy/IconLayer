//! Edits to a draft workspace. The host owns incomplete text, preview and commit.
use super::{
    Edge, Header, Layout, Material, Panel, PanelId, Style, Workspace, commands::PANEL_MISSING,
};
use crate::AppResult;
use ui_core::Design;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberField {
    Width,
    Height,
    X,
    Y,
    Transparency,
    Radius,
    Border,
    HeaderHeight,
    IconSize,
    Gap,
    FontSize,
    Zoom,
    DurationMs,
    DelayMs,
    LensRadius,
    LensLift,
    WheelDistance,
    ScrollMs,
    EdgeSpeed,
    HoverMs,
}

impl NumberField {
    /// Inclusive storage and editor limits, in the field's native units.
    pub const fn limits(self) -> (i32, i32) {
        match self {
            Self::Width | Self::Height => (1, 65_535),
            Self::X | Self::Y => (-1_000_000, 1_000_000),
            Self::Transparency => (0, 100),
            Self::Radius => (0, 128),
            Self::Border => (0, 12),
            Self::HeaderHeight => (20, 128),
            Self::IconSize => (16, 192),
            Self::Gap => (0, 128),
            Self::FontSize => (8, 48),
            Self::Zoom => (0, 200),
            Self::DurationMs => (0, 3000),
            Self::DelayMs => (0, 60_000),
            Self::LensRadius => (0, 400),
            Self::LensLift => (-1, 120),
            Self::WheelDistance => (1, 400),
            Self::ScrollMs => (-1, 2000),
            Self::EdgeSpeed => (0, 40),
            Self::HoverMs => (-1, 2000),
        }
    }

    pub fn accepts(self, value: i32) -> bool {
        let (min, max) = self.limits();
        (min..=max).contains(&value)
    }

    pub fn is_placement(self) -> bool {
        matches!(self, Self::Width | Self::Height | Self::X | Self::Y)
    }

    pub fn enabled(self, p: &Panel) -> bool {
        let s = p.style;
        match self {
            Self::Width | Self::Height => !p.locked,
            Self::X => !p.locked && (s.layout != Layout::Dock || !s.edge.vertical()),
            Self::Y => {
                !p.locked
                    && (s.layout != Layout::Dock || !matches!(s.edge, Edge::Top | Edge::Bottom))
            }
            Self::HeaderHeight => s.header != Header::None,
            Self::FontSize => s.labels || s.hover_labels,
            Self::DelayMs => s.auto_collapse,
            Self::LensRadius | Self::LensLift => s.layout == Layout::Dock,
            _ => true,
        }
    }

    pub fn get(self, p: &Panel) -> i32 {
        let s = p.style;
        match self {
            Self::Width => p.placement.width,
            Self::Height => p.placement.height,
            Self::X => p.origin().x,
            Self::Y => p.origin().y,
            Self::Transparency => s.transparency,
            Self::Radius => s.radius,
            Self::Border => s.border,
            Self::HeaderHeight => s.header_height,
            Self::IconSize => s.icon_size,
            Self::Gap => s.gap,
            Self::FontSize => s.font_size,
            Self::Zoom => s.zoom,
            Self::DurationMs => s.duration_ms,
            Self::DelayMs => s.delay_ms,
            Self::LensRadius => s.lens_radius,
            Self::LensLift => s.lens_lift,
            Self::WheelDistance => s.wheel_distance,
            Self::ScrollMs => s.scroll_ms,
            Self::EdgeSpeed => s.edge_speed,
            Self::HoverMs => s.hover_ms,
        }
    }

    /// A hidden or inactive style field can still store a preference.
    /// Placement changes, unlike style changes, must respect the lock.
    pub fn set(self, ws: &mut Workspace, panel: PanelId, value: i32) -> AppResult<()> {
        let p = ws.panel_mut(panel).ok_or(PANEL_MISSING)?;
        if !self.accepts(value) {
            return Err("数值超出范围".into());
        }
        let s = &mut p.style;
        match self {
            Self::Width | Self::Height | Self::X | Self::Y => {
                p.unlocked()?;
                if self.get(p) == value {
                    return Ok(());
                }
                let mut place = p.editable_placement();
                match self {
                    Self::Width => place.width = value,
                    Self::Height => place.height = value,
                    Self::X => place.x = value,
                    _ => place.y = value,
                }
                return ws.place(panel, place);
            }
            Self::Transparency => s.transparency = value,
            Self::Radius => s.radius = value,
            Self::Border => s.border = value,
            Self::HeaderHeight => s.header_height = value,
            Self::IconSize => s.icon_size = value,
            Self::Gap => s.gap = value,
            Self::FontSize => s.font_size = value,
            Self::Zoom => s.zoom = value,
            Self::DurationMs => s.duration_ms = value,
            Self::DelayMs => s.delay_ms = value,
            Self::LensRadius => s.lens_radius = value,
            Self::LensLift => s.lens_lift = value,
            Self::WheelDistance => s.wheel_distance = value,
            Self::ScrollMs => s.scroll_ms = value,
            Self::EdgeSpeed => s.edge_speed = value,
            Self::HoverMs => s.hover_ms = value,
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorField {
    Tint,
    Accent,
}

impl ColorField {
    pub(super) fn valid(color: u32) -> bool {
        color <= 0xffffff
    }

    pub fn get(self, style: Style) -> u32 {
        match self {
            Self::Tint => style.tint,
            Self::Accent => style.accent,
        }
    }

    pub fn input(self, style: &mut Style, text: &str) -> AppResult<()> {
        let text = text.trim();
        let digits = text.strip_prefix('#').unwrap_or(text);
        let color = u32::from_str_radix(digits, 16)
            .ok()
            .filter(|&v| digits.len() == 6 && !digits.starts_with('+') && Self::valid(v))
            .ok_or("请输入六位色值，如 #326BE8")?;
        match self {
            Self::Tint => style.tint = color,
            Self::Accent => style.accent = color,
        }
        Ok(())
    }
}

impl Style {
    /// Ctrl + wheel walks the box views from compact to large. A Dock
    /// shares the size stops but never converts to a box.
    pub(crate) fn step_view(&mut self, steps: i32) {
        const COMPACT: [Layout; 3] = [Layout::Details, Layout::List, Layout::Columns];
        const SIZES: [i32; 11] = [16, 24, 32, 40, 48, 64, 80, 96, 128, 160, 192];
        let dock = self.layout == Layout::Dock;
        let prefix = if dock { 0 } else { COMPACT.len() };
        let count = (prefix + SIZES.len()) as i32;
        let steps = steps % count;
        if steps == 0 {
            return;
        }

        // A custom size between two stops advances to its nearest neighbour
        // in the requested direction, without rounding past it.
        let current = match COMPACT.iter().position(|&layout| layout == self.layout) {
            Some(i) => i as i32,
            None => {
                let i = SIZES.partition_point(|&size| size < self.icon_size);
                (prefix + i) as i32 - i32::from(steps > 0 && SIZES.get(i) != Some(&self.icon_size))
            }
        };
        let next = (current + steps).rem_euclid(count) as usize;
        if next < prefix {
            self.layout = COMPACT[next];
            self.icon_size = SIZES[0];
        } else {
            self.layout = if dock { Layout::Dock } else { Layout::Grid };
            self.icon_size = SIZES[next - prefix];
        }
    }

    /// Only creation and explicit reset take theme defaults. The persisted
    /// radius drives both the painted contour and its hit test thereafter.
    pub fn reset(&mut self, design: Design) {
        *self = Self {
            edge: self.edge,
            fit_content: self.fit_content,
            ..Self::new(self.layout)
        };
        if let Some(colors) = design.initial_panel_colors() {
            (self.tint, self.accent) = colors;
        }
        if let Some(radius) = design.definition().panel_radius {
            let (min, max) = NumberField::Radius.limits();
            self.radius = radius.clamp(min, max);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelMode {
    Always,
    Hover,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Layout(Layout),
    Dock { vertical: bool },
    Edge(Edge),
    FitContent(bool),
    Dark(bool),
    Material(Material),
    Header(Header),
    Lock,
    Labels(LabelMode),
    Collapse,
    AutoCollapse,
}

/// Shared by the settings segments and both menu presenters.
pub const ARRANGEMENTS: &[(Choice, &str)] = &[
    (Choice::Layout(Layout::Grid), "网格"),
    (Choice::Layout(Layout::List), "单列"),
    (Choice::Dock { vertical: false }, "横向 Dock"),
    (Choice::Dock { vertical: true }, "纵向 Dock"),
    (Choice::Layout(Layout::Columns), "多列"),
    (Choice::Layout(Layout::Details), "详细"),
];

impl Choice {
    pub fn enabled(self, p: &Panel) -> bool {
        match self {
            Self::Layout(layout) => {
                !p.locked || (layout == Layout::Dock) == (p.style.layout == Layout::Dock)
            }
            Self::Dock { .. } | Self::FitContent(_) => !p.locked,
            Self::Edge(_) => !p.locked && p.style.layout == Layout::Dock,
            _ => true,
        }
    }

    pub fn checked(self, p: &Panel) -> bool {
        match self {
            Self::Layout(layout) => p.style.layout == layout,
            Self::Dock { vertical } => {
                p.style.layout == Layout::Dock && p.style.edge.vertical() == vertical
            }
            Self::FitContent(fit) => p.style.fit_content == fit,
            Self::Edge(edge) => p.style.edge == edge,
            Self::Dark(dark) => p.style.dark == dark,
            Self::Material(material) => p.style.material == material,
            Self::Header(header) => p.style.header == header,
            Self::Lock => p.locked,
            Self::Labels(LabelMode::Always) => p.style.labels,
            Self::Labels(LabelMode::Hover) => p.style.hover_labels,
            Self::Labels(LabelMode::Hidden) => !p.style.labels && !p.style.hover_labels,
            Self::Collapse => p.collapsed,
            Self::AutoCollapse => p.style.auto_collapse,
        }
    }

    pub fn apply(self, ws: &mut Workspace, panel: PanelId) -> AppResult<()> {
        let p = ws.panel_mut(panel).ok_or(PANEL_MISSING)?;
        match self {
            Self::Layout(layout) => return ws.convert(panel, layout),
            Self::Dock { vertical } => {
                p.unlocked()?;
                ws.convert(panel, Layout::Dock)?;
                // Keep the remembered edge when it suits the requested axis.
                if !self.checked(ws.panel(panel).expect("converted panel")) {
                    let edge = if vertical { Edge::Right } else { Edge::Bottom };
                    return Self::Edge(edge).apply(ws, panel);
                }
            }
            Self::FitContent(fit) => {
                p.unlocked()?;
                p.style.fit_content = fit;
            }
            Self::Edge(edge) => {
                p.unlocked()?;
                if p.style.layout != Layout::Dock {
                    return Err("只有 Dock 可以贴边".into());
                }
                if edge.vertical() != p.style.edge.vertical() {
                    std::mem::swap(&mut p.placement.width, &mut p.placement.height);
                }
                p.style.edge = edge;
            }
            Self::Dark(dark) => p.style.dark = dark,
            Self::Material(material) => p.style.material = material,
            Self::Header(header) => p.style.header = header,
            Self::Lock => p.locked = !p.locked,
            Self::Labels(mode) => {
                p.style.labels = mode == LabelMode::Always;
                p.style.hover_labels = mode == LabelMode::Hover;
            }
            Self::Collapse => p.collapsed = !p.collapsed,
            Self::AutoCollapse => p.style.auto_collapse = !p.style.auto_collapse,
        }
        Ok(())
    }
}

pub struct Recipe {
    pub name: &'static str,
    material: Material,
    pub dark: bool,
    pub tint: u32,
    pub accent: u32,
    pub transparency: i32,
    radius: i32,
    border: i32,
}

pub const RECIPES: [Recipe; 4] = [
    Recipe {
        name: "冰川",
        material: Material::Glass,
        dark: false,
        tint: 0xe9f2ff,
        accent: 0x326be8,
        transparency: 16,
        radius: 20,
        border: 1,
    },
    Recipe {
        name: "松青",
        material: Material::Mist,
        dark: false,
        tint: 0xcceee3,
        accent: 0x087d6c,
        transparency: 10,
        radius: 26,
        border: 1,
    },
    Recipe {
        name: "墨夜",
        material: Material::Glass,
        dark: true,
        tint: 0x1d2332,
        accent: 0xab9aff,
        transparency: 22,
        radius: 16,
        border: 1,
    },
    Recipe {
        name: "素纸",
        material: Material::Solid,
        dark: false,
        tint: 0xfff4df,
        accent: 0xad5720,
        transparency: 0,
        radius: 6,
        border: 0,
    },
];

impl Recipe {
    pub fn apply(&self, style: Style) -> Style {
        Style {
            material: self.material,
            dark: self.dark,
            tint: self.tint,
            accent: self.accent,
            transparency: self.transparency,
            radius: self.radius,
            border: self.border,
            ..style
        }
    }

    // A transparency adjustment keeps the chosen recipe selected.
    pub fn selected(&self, s: Style) -> bool {
        Style {
            transparency: s.transparency,
            ..self.apply(s)
        } == s
    }
}

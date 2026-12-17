//! One box/Dock editor projection. Declaration order, actions, physical
//! bounds and focus frames travel together for the lifetime of a layout.
//! The host owns incomplete text, the display list and commit/cancel.
use super::{
    MAX_TAB_NAME_CHARS, Panel, PanelId, Workspace,
    commands::PANEL_MISSING,
    edit::{Choice, ColorField, NumberField},
};
use crate::AppResult;
use std::ops::RangeInclusive;
use ui_core::{Design, Rect};

mod layout;
mod schema;
#[cfg(test)]
mod tests;

use ids::*;
pub use layout::Metrics;
pub use schema::ids;

pub fn adjacent_page(page: i32, reverse: bool) -> i32 {
    PAGE + (page - PAGE + if reverse { -1 } else { 1 }).rem_euclid(PAGE_COUNT as i32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Color(ColorField),
    Number(NumberField),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tab,
    Reset,
    Quick,
    Save,
    Cancel,
    Text {
        target: i32,
    },
    Shape,
    Adjust,
    Radio {
        choice: Choice,
        first: i32,
        last: i32,
    },
    Color {
        field: ColorField,
        color: u32,
        edit: i32,
    },
    Switch(Choice),
    Edit(Field),
    Track {
        field: NumberField,
        edit: i32,
    },
    Screen,
}

impl Kind {
    /// The first button starts the keyboard group. The indicator uses the
    /// same range, including the selected option when temporarily disabled.
    pub fn group(self) -> Option<RangeInclusive<i32>> {
        match self {
            Self::Shape => Some(ICON_SHAPE..=ICON_SHAPE + 4),
            Self::Tab => Some(PAGE..=LAST_PAGE),
            Self::Radio { first, last, .. } => Some(first..=last),
            _ => None,
        }
    }

    fn choice(self) -> Option<Choice> {
        match self {
            Self::Radio { choice, .. } | Self::Switch(choice) => Some(choice),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widget {
    pub id: i32,
    /// Zero for the tabs and footer shared by every page.
    pub page: i32,
    pub label: &'static str,
    pub kind: Kind,
    /// Child bounds in client pixels. The focus frame surrounds an edit;
    /// for other controls it coincides with the child.
    pub area: Rect,
    pub focus: Rect,
}

impl NumberField {
    /// The left stop can mean inheritance; a typed zero is still an
    /// explicit zero for lift and duration.
    fn automatic(self) -> Option<&'static str> {
        match self {
            Self::LensRadius | Self::LensLift => Some("随主题"),
            Self::ScrollMs | Self::HoverMs => Some("默认"),
            _ => None,
        }
    }

    pub fn display(self, value: i32) -> String {
        if value == self.limits().0
            && let Some(label) = self.automatic()
        {
            return label.into();
        }
        value.to_string()
    }

    pub fn parse(self, text: &str) -> Option<i32> {
        let text = text.trim();
        if self.automatic() == Some(text) {
            Some(self.limits().0)
        } else {
            text.parse().ok()
        }
    }

    pub fn range_hint(self) -> String {
        let (lo, hi) = self.limits();
        match self.automatic() {
            Some(label) => format!("{label} 或 {}–{hi}", lo + 1),
            None => format!("{lo} 至 {hi}"),
        }
    }
}

impl Widget {
    pub fn caption(self, p: &Panel) -> &'static str {
        match self.kind {
            Kind::Text { target: WIDTH } if p.style.fit_content => "最大宽度",
            Kind::Text { target: HEIGHT } if p.style.fit_content => "最大高度",
            _ => self.label,
        }
    }

    pub fn visible(self, page: i32) -> bool {
        self.page == 0 || self.page == page
    }

    pub fn track(self) -> Option<(i32, NumberField)> {
        match self.kind {
            Kind::Edit(Field::Number(field)) if !field.is_placement() => {
                Some((self.id + TRACK, field))
            }
            _ => None,
        }
    }

    pub fn swatches(self) -> Option<RangeInclusive<i32>> {
        match self.kind {
            Kind::Edit(Field::Color(field)) => {
                Some(self.id + 1..=self.id + schema::swatches(field).len() as i32)
            }
            _ => None,
        }
    }

    pub fn checked(self, page: i32, p: &Panel) -> bool {
        if self.kind == Kind::Tab {
            self.id == page
        } else {
            self.kind.choice().is_some_and(|choice| choice.checked(p))
        }
    }

    pub fn enabled(self, p: &Panel, screens: usize) -> bool {
        match self.kind {
            Kind::Screen => !p.locked && screens > 1,
            Kind::Edit(Field::Number(field)) | Kind::Track { field, .. } => field.enabled(p),
            _ => self.kind.choice().is_none_or(|choice| choice.enabled(p)),
        }
    }

    pub fn text(self, p: &Panel) -> String {
        match self.kind {
            Kind::Edit(Field::Name) => p.active_tab().name.clone(),
            Kind::Edit(Field::Color(field)) => format!("#{:06X}", field.get(p.style)),
            Kind::Edit(Field::Number(field)) => field.display(field.get(p)),
            _ => unreachable!("not an edit"),
        }
    }

    /// An empty name, a minus sign or an incomplete hex value must never
    /// replace the last valid value seen by live preview.
    pub fn input(self, w: &mut Workspace, panel: PanelId, text: &str) -> AppResult<()> {
        match self.kind {
            Kind::Edit(Field::Name) => {
                let tab = w.panel(panel).ok_or(PANEL_MISSING)?.active;
                w.rename(tab, text)
                    .map_err(|_| format!("名称需为 1–{MAX_TAB_NAME_CHARS} 个字符"))
            }
            Kind::Edit(Field::Color(field)) => {
                let p = w.panel_mut(panel).ok_or(PANEL_MISSING)?;
                field.input(&mut p.style, text)
            }
            Kind::Edit(Field::Number(field)) => {
                let value = field
                    .parse(text)
                    .filter(|&value| field.accepts(value))
                    .ok_or_else(|| format!("{}：{}", self.label, field.range_hint()))?;
                field.set(w, panel, value)
            }
            _ => Err("非数值项".into()),
        }
    }

    pub fn press(self, w: &mut Workspace, panel: PanelId, design: Design) -> AppResult<()> {
        if self.kind == Kind::Reset {
            w.panel_mut(panel).ok_or(PANEL_MISSING)?.style.reset(design);
            return Ok(());
        }
        self.kind.choice().ok_or("未知设置项")?.apply(w, panel)
    }
}

pub struct Form {
    widgets: Vec<Widget>,
    dividers: Vec<(i32, Rect)>,
    samples: [Option<Rect>; PAGE_COUNT],
    pub title: Rect,
    pub error: Rect,
}

impl Form {
    /// Non-focusable, painted by the host in client coordinates.
    pub fn sample(&self, page: i32) -> Option<Rect> {
        self.samples.get((page - PAGE) as usize).copied().flatten()
    }

    /// Creation and tab order, including inactive pages.
    pub fn widgets(&self) -> &[Widget] {
        &self.widgets
    }

    pub fn widget(&self, id: i32) -> Option<Widget> {
        self.widgets.iter().find(|c| c.id == id).copied()
    }

    pub fn choice_label(&self, choice: Choice) -> Option<&'static str> {
        self.widgets
            .iter()
            .find(|c| c.kind.choice() == Some(choice))
            .map(|c| c.label)
    }

    pub fn dividers(&self, page: i32) -> impl Iterator<Item = Rect> + '_ {
        self.dividers
            .iter()
            .filter_map(move |&(p, r)| (p == page).then_some(r))
    }
}

//! Project header controls from the same clipped, ordered frames as painting.
//! Logical keys survive reflow; runtime IDs only survive continuous visibility.
use super::{Id, PanelFrame, Part, Point, Rect, Tree, View};
use crate::{
    model::board::Hit,
    shelf::{PanelId, TabId},
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Key {
    Strip(PanelId),
    Tab(PanelId, TabId),
    Fold(PanelId),
    More(PanelId),
}

impl Key {
    pub(super) fn from_hit(hit: Hit) -> Option<Self> {
        Some(match hit.part {
            Part::Tab(tab) => Self::Tab(hit.panel, tab),
            Part::Fold => Self::Fold(hit.panel),
            Part::More => Self::More(hit.panel),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelAction {
    Activate(PanelId, TabId),
    Collapse(PanelId, bool),
    More(PanelId),
}

impl PanelAction {
    pub fn key(self) -> Key {
        match self {
            Self::Activate(p, t) => Key::Tab(p, t),
            Self::Collapse(p, _) => Key::Fold(p),
            Self::More(p) => Key::More(p),
        }
    }

    // Check the *live* projection before committing. Motion, temporary
    // folds or a newly covered header need not change the workspace revision.
    pub fn anchor(self, panels: &[PanelFrame]) -> Option<Point> {
        let (i, frame) = panels.iter().enumerate().find(|(_, f)| match self {
            Self::Activate(p, _) | Self::Collapse(p, _) | Self::More(p) => f.id == p,
        })?;
        let part = match self {
            Self::Activate(_, t) => Part::Tab(t),
            Self::Collapse(..) => Part::Fold,
            Self::More(_) => Part::More,
        };
        frame
            .control_target(part, &panels[i + 1..])
            .map(|t| t.anchor)
    }
}

#[derive(PartialEq, Eq)]
pub struct Tabs {
    pub children: Vec<Id>,
    // The active page may still be open behind another panel's header.
    pub selected: Option<Id>,
}

#[derive(PartialEq, Eq)]
pub enum Role {
    Strip(Tabs),
    Tab { parent: Id, selected: bool },
    Fold { collapsed: bool },
    More,
}

#[derive(PartialEq, Eq)]
pub struct Control {
    pub key: Key,
    pub rect: Rect,
    pub name: String,
    pub role: Role,
}

#[derive(Default)]
pub struct Controls {
    ids: HashMap<Key, Id>,
    nodes: HashMap<Id, Control>,
}

impl Controls {
    pub fn id(&self, key: Key) -> Option<Id> {
        self.ids.get(&key).copied()
    }
    pub fn get(&self, id: Id) -> Option<&Control> {
        self.nodes.get(&id)
    }
    pub fn tabs(&self, id: Id) -> Option<&Tabs> {
        match &self.get(id)?.role {
            Role::Strip(tabs) => Some(tabs),
            _ => None,
        }
    }
    pub fn iter(&self) -> impl Iterator<Item = (Id, &Control)> {
        self.nodes.iter().map(|(&id, node)| (id, node))
    }

    pub(super) fn project(
        view: &View,
        previous: Option<&Tree>,
        order: &mut Vec<Id>,
        mut next: impl FnMut() -> Id,
    ) -> Self {
        let mut controls = Self::default();
        let mut id_for = |key| {
            previous
                .and_then(|tree| tree.controls.id(key))
                .unwrap_or_else(&mut next)
        };
        let mut add = |id, key, rect: Rect, name, role| {
            let rect = view.viewport.project(rect);
            controls.ids.insert(key, id);
            controls.nodes.insert(
                id,
                Control {
                    key,
                    rect,
                    name,
                    role,
                },
            );
        };
        for (i, frame) in view.panels.iter().enumerate() {
            let panel = frame.id;
            let exposed = |part| {
                frame
                    .control_target(part, &view.panels[i + 1..])
                    .map(|t| t.bounds)
            };
            let mut tabs = frame
                .tabs
                .iter()
                .filter_map(|tab| Some((tab, exposed(Part::Tab(tab.id))?)))
                .peekable();
            if let Some((_, first)) = tabs.peek() {
                let key = Key::Strip(panel);
                let parent = id_for(key);
                let mut children = Vec::new();
                let mut selected = None;
                let mut strip = *first;
                for (tab, bounds) in tabs {
                    strip = strip.enclosing(bounds);
                    let key = Key::Tab(panel, tab.id);
                    let id = id_for(key);
                    let active = frame.active == tab.id;
                    if active {
                        selected = Some(id);
                    }
                    add(
                        id,
                        key,
                        bounds,
                        tab.name.clone(),
                        Role::Tab {
                            parent,
                            selected: active,
                        },
                    );
                    children.push(id);
                }
                add(
                    parent,
                    key,
                    strip,
                    frame.name.clone(),
                    Role::Strip(Tabs { children, selected }),
                );
                order.push(parent);
            }
            if let Some(rect) = exposed(Part::More) {
                let key = Key::More(panel);
                let id = id_for(key);
                add(id, key, rect, format!("更多，{}", frame.name), Role::More);
                order.push(id);
            }
            if let Some(rect) = exposed(Part::Fold) {
                let key = Key::Fold(panel);
                let id = id_for(key);
                let verb = if frame.collapsed { "展开" } else { "折叠" };
                add(
                    id,
                    key,
                    rect,
                    format!("{verb}，{}", frame.name),
                    Role::Fold {
                        collapsed: frame.collapsed,
                    },
                );
                order.push(id);
            }
        }
        controls
    }
}

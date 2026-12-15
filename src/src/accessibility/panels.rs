//! Project header controls from the same clipped, ordered frames as painting.
//! Logical keys survive reflow; runtime IDs only survive continuous visibility.
use super::*;
use crate::{
    model::board::Hit,
    shelf::{PanelId, TabId},
};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(super) enum Key {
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

    pub(super) fn automation_id(self) -> String {
        match self {
            Self::Strip(panel) => format!("shelf-{panel}-tabs"),
            Self::Tab(panel, tab) => format!("shelf-{panel}-tab-{tab}"),
            Self::Fold(panel) => format!("shelf-{panel}-fold"),
            Self::More(panel) => format!("shelf-{panel}-more"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelAction {
    Activate(PanelId, TabId),
    Collapse(PanelId, bool),
    More(PanelId),
}

impl PanelAction {
    pub(super) fn key(self) -> Key {
        match self {
            Self::Activate(p, t) => Key::Tab(p, t),
            Self::Collapse(p, _) => Key::Fold(p),
            Self::More(p) => Key::More(p),
        }
    }

    // Check the *live* projection before committing. Motion, temporary
    // folds or a newly covered header need not change the workspace revision.
    pub(crate) fn anchor(self, panels: &[PanelFrame]) -> Option<Rect> {
        let (i, frame) = panels.iter().enumerate().find(|(_, f)| match self {
            Self::Activate(p, _) | Self::Collapse(p, _) | Self::More(p) => f.id == p,
        })?;
        let rect = match self {
            Self::Activate(_, t) => frame.tabs.iter().find(|tab| tab.id == t)?.bounds,
            Self::Collapse(..) => frame.fold?,
            Self::More(_) => frame.more?,
        };
        PanelFrame::exposed(rect, &panels[i + 1..]).then_some(rect)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanelRequest {
    pub generation: u64,
    pub revision: u64,
    pub board: u64,
    pub action: PanelAction,
}

#[derive(PartialEq, Eq)]
pub(super) struct Tabs {
    pub children: Vec<Id>,
    // The active page may still be open behind another panel's header.
    pub selected: Option<Id>,
}

#[derive(PartialEq, Eq)]
pub(super) enum Role {
    Strip(Tabs),
    Tab { parent: Id, selected: bool },
    Fold { collapsed: bool },
    More,
}

#[derive(PartialEq, Eq)]
pub(super) struct Control {
    pub key: Key,
    pub rect: Rect,
    pub name: String,
    pub role: Role,
}

#[derive(Default)]
pub(super) struct Controls {
    ids: HashMap<Key, Id>,
    nodes: HashMap<Id, Control>,
}

impl Controls {
    pub(super) fn id(&self, key: Key) -> Option<Id> {
        self.ids.get(&key).copied()
    }
    pub(super) fn get(&self, id: Id) -> Option<&Control> {
        self.nodes.get(&id)
    }
    pub(super) fn tabs(&self, id: Id) -> Result<&Tabs> {
        match &self.get(id).ok_or(STALE)?.role {
            Role::Strip(tabs) => Ok(tabs),
            _ => Err(STALE.into()),
        }
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = (Id, &Control)> {
        self.nodes.iter().map(|(&id, node)| (id, node))
    }

    pub(super) fn project(
        view: &View,
        bounds: Rect,
        previous: Option<&Tree>,
        order: &mut Vec<Id>,
    ) -> Self {
        let mut controls = Self::default();
        let id_for = |key| {
            previous
                .and_then(|tree| tree.controls.id(key))
                .unwrap_or_else(|| NEXT_ID.fetch_add(1, Relaxed))
        };
        let mut add = |id, key, rect: Rect, name, role| {
            let x = bounds.left - view.origin.x;
            let y = bounds.top - view.origin.y;
            let rect = Rect {
                left: rect.left + x,
                top: rect.top + y,
                right: rect.right + x,
                bottom: rect.bottom + y,
            };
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
            let exposed = |r: &Rect| PanelFrame::exposed(*r, &view.panels[i + 1..]);
            let mut tabs = frame.tabs.iter().filter(|t| exposed(&t.bounds)).peekable();
            if let Some(first) = tabs.peek() {
                let key = Key::Strip(panel);
                let parent = id_for(key);
                let mut children = Vec::new();
                let mut selected = None;
                let mut strip = first.bounds;
                for tab in tabs {
                    strip.right = strip.right.max(tab.bounds.right);
                    let key = Key::Tab(panel, tab.id);
                    let id = id_for(key);
                    let active = frame.active == tab.id;
                    if active {
                        selected = Some(id);
                    }
                    add(
                        id,
                        key,
                        tab.bounds,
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
            if let Some(rect) = frame.more.filter(exposed) {
                let key = Key::More(panel);
                let id = id_for(key);
                add(id, key, rect, format!("更多，{}", frame.name), Role::More);
                order.push(id);
            }
            if let Some(rect) = frame.fold.filter(exposed) {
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

impl Shared {
    pub(super) fn panel(
        &self,
        id: Id,
        action: impl FnOnce(Key) -> Option<PanelAction>,
    ) -> Result<()> {
        let tree = self.tree(id)?;
        self.panel_at(&tree, id, action)
    }

    pub(super) fn panel_at(
        &self,
        tree: &Tree,
        id: Id,
        action: impl FnOnce(Key) -> Option<PanelAction>,
    ) -> Result<()> {
        if !tree.enabled(id) {
            return Err(DISABLED.into());
        }
        let key = tree.controls.get(id).ok_or(STALE)?.key;
        let request = PanelRequest {
            generation: tree.view.generation,
            revision: tree.view.revision,
            board: tree.view.board,
            action: action(key).ok_or(REFUSED)?,
        };
        self.send(id, request.generation, Ticket::Panel(request))
    }
}

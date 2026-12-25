//! Commands and bounded history for one installed board. The host supplies
//! storage, but only a successful write can advance either history stack.
use super::{Checkpoint, Edge, Layout, Panel, PanelId, TabId, Workspace, edit::Choice, placement};
use crate::{
    AppResult,
    model::{Desktop, LayoutAction, Point},
    screens::Monitor,
};

const LIMIT: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct History {
    pub undo: bool,
    pub redo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Map(TabId),
    Unmap(TabId),
    External(TabId),
    Confine(TabId),
    ReadOnly(TabId),
    /// Only Collect supplies items for the new container.
    Create(Layout),
    Collect(TabId),
    Release,
    Edit(PanelId),
    SortPage(TabId, Option<crate::model::Sort>),
    Heading(PanelId, bool),
    ToggleColumn(PanelId, crate::model::Sort),
    Organize(TabId),
    NewTab(PanelId),
    /// Also expand and raise the target, even for its current tab.
    Activate(TabId),
    Detach(TabId),
    RemoveTab(TabId),
    Convert(PanelId, Layout),
    Dock {
        id: PanelId,
        vertical: bool,
    },
    Lock(PanelId, bool),
    Collapse(PanelId, bool),
    Dissolve(PanelId),
    Undo,
    Redo,
}

#[derive(Default)]
pub struct Journal {
    undo: Vec<Checkpoint>,
    redo: Vec<Checkpoint>,
}

impl Workspace {
    fn target(&mut self, id: PanelId) -> AppResult<&mut Panel> {
        self.panel_mut(id).ok_or_else(|| "收纳盒已改变".into())
    }

    fn parent(&self, tab: TabId) -> AppResult<&Panel> {
        let (p, _) = self.location(tab).map_err(|_| "标签页已改变")?;
        Ok(&self.panels[p])
    }

    fn active_page(&self, tab: TabId) -> AppResult<&Panel> {
        let panel = self.parent(tab)?;
        if panel.active != tab || panel.tabs.len() < 2 {
            return Err("标签页已改变".into());
        }
        Ok(panel)
    }

    fn new_tab(&mut self, id: PanelId) -> AppResult<()> {
        let names: std::collections::HashSet<_> = self
            .target(id)?
            .tabs
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        let name = (1..)
            .map(|i| format!("标签页 {i}"))
            .find(|name| !names.contains(name.as_str()))
            .expect("finite tab list");
        self.add_tab(id, &name)?;
        Ok(())
    }
}

impl Journal {
    pub fn history(&self) -> History {
        History {
            undo: !self.undo.is_empty(),
            redo: !self.redo.is_empty(),
        }
    }

    /// Shared by commands, gestures and confirmed settings. Returns whether
    /// the saved workspace changed; viewport-only updates do not clear redo.
    pub fn commit(
        &mut self,
        before: &Workspace,
        next: &Workspace,
        save: impl FnOnce(&Workspace) -> AppResult<()>,
    ) -> AppResult<bool> {
        if before == next {
            return Ok(false);
        }
        save(next)?;
        if self.undo.len() == LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(Checkpoint::new(before, next));
        self.redo.clear();
        Ok(true)
    }

    /// Apply to the initiating item indices, never the current selection.
    /// The host resolves Edit via its dialog and commits the accepted preview.
    pub fn apply(
        &mut self,
        desktop: &mut Desktop,
        monitors: &[Monitor],
        command: Command,
        ids: &[usize],
        at: Point,
        save: impl FnOnce(&Workspace) -> AppResult<()>,
    ) -> AppResult<()> {
        use Command::*;
        let current = desktop.board.workspace();
        let items = desktop.layout_items();
        let mut next = current.clone();
        let show = match command {
            Create(shape) => {
                let monitor = monitors
                    .iter()
                    .find(|m| m.work.contains(at))
                    .or_else(|| monitors.first())
                    .ok_or("没有可用工作区")?;
                let new = next.create_at(shape, monitor, at, desktop.board.design(), ids.len())?;
                let (id, active) = (new.id, new.active);
                next.move_items(items, ids, Some(active), usize::MAX)?;
                Some(id)
            }
            Collect(tab) => {
                if ids.is_empty() {
                    return Err("没有可收纳的项目".into());
                }
                let id = next.parent(tab)?.id;
                next.move_items(items, ids, Some(tab), usize::MAX)?;
                Some(id)
            }
            Release => {
                if !ids.iter().any(|&id| desktop.board.owner(id).is_some()) {
                    return Err("所选项目已不在收纳盒中".into());
                }
                next.move_items(items, ids, None, 0)?;
                None
            }
            NewTab(id) => {
                next.new_tab(id)?;
                Some(id)
            }
            Activate(tab) => {
                next.activate(tab)?;
                Some(next.parent(tab)?.id)
            }
            Detach(tab) => {
                let place = placement::detached(next.active_page(tab)?);
                let new = next.detach(tab, place)?;
                let target = next.target(new)?;
                if target.style.layout == Layout::Dock && !target.style.edge.vertical() {
                    target.style.edge = Edge::Free;
                }
                Some(new)
            }
            RemoveTab(tab) => {
                next.active_page(tab)?;
                next.remove_tab(tab)?;
                None
            }
            Convert(id, shape) => {
                next.convert(id, shape)?;
                Some(id)
            }
            Dock { id, vertical } => {
                Choice::Dock { vertical }.apply(&mut next, id)?;
                Some(id)
            }
            ToggleColumn(id, field) => {
                let style = &mut next.target(id)?.style;
                style.columns = style.columns.toggled(field).ok_or("至少保留一列")?;
                None
            }
            Heading(id, visible) => {
                next.target(id)?.style.hide_heading = !visible;
                None
            }
            Lock(id, locked) => {
                next.target(id)?.locked = locked;
                None
            }
            Collapse(id, false) => Some(id),
            Collapse(id, true) => {
                next.target(id)?.collapsed = true;
                next.raise(id)?;
                None
            }
            Dissolve(id) => {
                next.dissolve(id)?;
                None
            }
            Undo | Redo => {
                let (from, to) = if command == Undo {
                    (&mut self.undo, &mut self.redo)
                } else {
                    (&mut self.redo, &mut self.undo)
                };
                next = from.last().ok_or("没有对应的收纳记录")?.restore(next);
                // History holds identities, never mutable Desktop indices.
                next.refresh(items);
                save(&next)?;
                to.push(Checkpoint::new(current, &next));
                from.pop();
                if current != &next {
                    desktop.set_workspace(next);
                }
                return Ok(());
            }
            SortPage(tab, sort) => {
                let (p, t) = next.location(tab)?;
                next.panels[p].tabs[t].sort = sort;
                None
            }
            Map(_) | Unmap(_) | External(_) | Confine(_) | ReadOnly(_) | Organize(_) | Edit(_) => {
                return Err("请通过收纳盒设置编辑".into());
            }
        };
        // Stage visibility with its own layout history. A failed shelf save
        // must not unhide the desktop or add a layout undo step.
        let mut visible = None;
        if let Some(id) = show {
            next.target(id)?.collapsed = false;
            next.raise(id)?;
            if !desktop.view().visible {
                let mut staged = desktop.clone();
                staged.apply(LayoutAction::Visible)?;
                visible = Some(staged);
            }
        }
        let changed = self.commit(current, &next, save)?;
        if let Some(staged) = visible {
            *desktop = staged;
        }
        if changed {
            desktop.set_workspace(next);
        }
        if let Some(id) = show {
            // Even an unchanged active tab may need transient unfolding or scrolling.
            desktop.reveal_shelf(id, ids);
        }
        Ok(())
    }
}

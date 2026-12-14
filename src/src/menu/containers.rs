//! Local, synchronous menus. Only stable IDs leave this session; the window
//! owns the current selection, history and commit/rollback.
use super::{Mode, manager, presenter};
use crate::{
    AppResult,
    shelf::{Layout, PanelId, TabId, Workspace},
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    UI::WindowsAndMessaging::*,
};

mod rows;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Manage,
    Collect { allow_release: bool },
    Panel(PanelId),
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct History {
    pub undo: bool,
    pub redo: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    /// Only Collect supplies items for the new container.
    Create(Layout),
    Collect(TabId),
    Release,
    Edit(PanelId),
    NewTab(PanelId),
    /// Also expand and raise the target, even for its current tab.
    Activate(TabId),
    Detach(TabId),
    RemoveTab(TabId),
    Convert(PanelId, Layout),
    Lock(PanelId, bool),
    Collapse(PanelId, bool),
    Dissolve(PanelId),
    Undo,
    Redo,
}

pub(crate) fn choose(
    owner: HWND,
    at: POINT,
    mode: Mode,
    workspace: &Workspace,
    scope: Scope,
    history: History,
    valid: &dyn Fn() -> AppResult<()>,
) -> AppResult<Option<Command>> {
    valid()?;
    let menu = rows::Menu::build(workspace, scope, history)?;
    let selected = match mode {
        Mode::Native => {
            let popup = manager::local(&menu.rows)?;
            valid()?;
            let id = unsafe {
                TrackPopupMenuEx(
                    popup.0,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    at.x,
                    at.y,
                    owner,
                    None,
                )
            };
            (id.0 as usize).checked_sub(1)
        }
        Mode::Builtin | Mode::Custom => {
            let style = if mode == Mode::Custom {
                presenter::Style::Custom
            } else {
                presenter::Style::Builtin
            };
            // The presenter stops on invalidation via a boolean. Keep the
            // original error distinct from an ordinary Escape dismissal.
            let failure = std::cell::OnceCell::new();
            let selected = presenter::show(owner, at, &menu.rows, style, &|| match valid() {
                Ok(()) => true,
                Err(e) => {
                    let _ = failure.set(e);
                    false
                }
            })?;
            if let Some(error) = failure.into_inner() {
                return Err(error);
            }
            selected
        }
    };
    valid()?;
    selected.map(|i| menu.resolve(i)).transpose()
}

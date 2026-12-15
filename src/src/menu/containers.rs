//! Synchronous host menus. Only stable shelf commands leave this session.
use super::{Mode, manager, presenter};
pub(crate) use crate::shelf::{Command, History};
use crate::{
    AppResult,
    shelf::{Layout, PanelId, Workspace},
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

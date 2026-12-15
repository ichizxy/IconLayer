//! Shelf requests stay on the same generation-checked host ticket channel.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PanelRequest {
    pub generation: u64,
    pub revision: u64,
    pub board: u64,
    pub action: PanelAction,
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
        let key = tree.controls().get(id).ok_or(STALE)?.key;
        let request = PanelRequest {
            generation: tree.view().generation,
            revision: tree.view().revision,
            board: tree.view().board,
            action: action(key).ok_or(REFUSED)?,
        };
        self.send(id, request.generation, Ticket::Panel(request))
    }
}

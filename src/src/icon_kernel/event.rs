//! Synchronous notifications within one session. Producers publish facts after
//! releasing native handles and model borrows. Only the existing refresh and
//! heartbeat policies retain work; receipts and row mappings never queue.
use crate::{command::Outcome, refresh::Hint, session::Activity};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rescan {
    None,
    Check,
    /// Retire layout undo before checking the new listing.
    AfterChange,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    ShellChanged,
    DirectoryChanged,
    ClipboardChanged,
    AppearanceChanged,
    SettingsChanged,
    /// The file provider classifies the receipt, including missing receipts.
    FileFinished {
        rescan: Rescan,
        receipt: Option<&'a Outcome>,
    },
    /// Only after the ticket was accepted and the new rows committed.
    CatalogInstalled {
        generation: u64,
        mapping: &'a [Option<usize>],
    },
}

/// Deliver in order, on the producer's stack. Each call may reenter the host.
#[derive(PartialEq, Eq)]
pub enum Effect<'a> {
    Schedule(Hint),
    RefreshContrast,
    RecheckBackground,
    ApplySettings,
    ClearLayoutHistory,
    RefreshCut,
    CheckCatalog(Option<&'a Outcome>),
    RemapAccess {
        generation: u64,
        mapping: &'a [Option<usize>],
    },
    ResetTyping,
    RedrawCatalog,
    SyncAccess,
}

impl<'a> Event<'a> {
    pub fn dispatch<E>(
        self,
        activity: &Activity,
        mut consume: impl FnMut(Effect<'a>) -> Result<(), E>,
    ) -> Result<(), E> {
        use Effect::*;
        // Committed changes still retire old history and cut marks during
        // shutdown. All other consumers recheck after every callback.
        let mut deliver = |effect| {
            if activity.closed() && !matches!(effect, ClearLayoutHistory | RefreshCut) {
                return Ok(());
            }
            consume(effect)
        };
        match self {
            Self::FileFinished { rescan, receipt } => {
                if rescan == Rescan::AfterChange {
                    deliver(ClearLayoutHistory)?;
                }
                deliver(RefreshCut)?;
                if rescan != Rescan::None {
                    deliver(CheckCatalog(receipt))?;
                }
            }
            Self::ShellChanged => deliver(Schedule(Hint::Shell))?,
            Self::DirectoryChanged => deliver(Schedule(Hint::Changed))?,
            // No host callback here: even borrowing the model can be unsafe
            // inside a clipboard owner's nested message loop.
            Self::ClipboardChanged => {
                if !activity.closed() {
                    activity.clipboard_changed();
                }
            }
            Self::AppearanceChanged | Self::SettingsChanged => {
                deliver(RefreshContrast)?;
                deliver(Schedule(Hint::Refresh))?;
                deliver(RecheckBackground)?;
                if matches!(self, Self::SettingsChanged) {
                    deliver(ApplySettings)?;
                }
            }
            Self::CatalogInstalled {
                generation,
                mapping,
            } => {
                deliver(RemapAccess {
                    generation,
                    mapping,
                })?;
                deliver(ResetTyping)?;
                deliver(RedrawCatalog)?;
                deliver(SyncAccess)?;
            }
        }
        Ok(())
    }
}

//! What a receipt means depends on where the command ran. Publishing a cut
//! can complete every item without changing a single directory entry.
use icon_kernel::command::{Command, Outcome};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Publish,
    Local,
    Paste,
    /// An incoming recycle already scheduled its listing at drop time.
    ExternalReport,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rescan {
    None,
    Check,
    /// Retire layout undo before checking the new listing.
    AfterChange,
}

impl Completion {
    pub fn command(cmd: Command) -> Self {
        use Command::*;
        match cmd {
            Copy | Cut => Self::Publish,
            Paste | PasteLink => Self::Paste,
            Recycle | Permanent | Rename | Undo | Redo => Self::Local,
        }
    }

    /// Absence of a receipt means the command returned an error, not
    /// proof that the local directory is still current.
    pub fn rescan(self, receipt: Option<&Outcome>) -> Rescan {
        match self {
            Self::Publish | Self::ExternalReport => Rescan::None,
            Self::Local | Self::Paste if receipt.is_some_and(Outcome::changed) => {
                Rescan::AfterChange
            }
            Self::Local | Self::Paste => Rescan::Check,
        }
    }

    /// Drain paste details even on success. Only an unhandled report
    /// falls back to the ordinary summary; a closed host cannot show UI.
    pub fn summary<E>(
        self,
        outcome: Outcome,
        open: bool,
        paste_report: impl FnOnce(&Outcome) -> Result<bool, E>,
    ) -> Result<Option<Outcome>, E> {
        if self == Self::Paste && open && paste_report(&outcome)? {
            return Ok(None);
        }
        Ok(outcome.needs_report().then_some(outcome))
    }
}

/// The OLE acknowledgement is all-or-nothing. Listing and placement still
/// have to account for changes made before a partial or cancelled drop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropProgress {
    Unchanged,
    Unconfirmed,
    Partial,
    Complete,
}

impl DropProgress {
    pub fn from_receipt(expected: usize, receipt: Option<&Outcome>) -> Self {
        let Some(out) = receipt.filter(|out| out.changed()) else {
            return Self::Unchanged;
        };
        if out.completed == 0 {
            Self::Unconfirmed
        } else if out.completed == expected
            && out.failed == 0
            && out.uncertain == 0
            && !out.cancelled
        {
            Self::Complete
        } else {
            Self::Partial
        }
    }

    pub fn has_completed(self) -> bool {
        matches!(self, Self::Partial | Self::Complete)
    }
}

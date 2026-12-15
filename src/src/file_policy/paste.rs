//! Clipboard paste and independent copy/link drops. The host owns names,
//! probes, consent and commits. No source is recaptured for a retry.
use alloc::vec::Vec;
use icon_kernel::command::{Command, Outcome, ResultItem};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Copy,
    Link,
    Cut { destination_volume: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Link,
    Copy,
    Move,
    CrossVolume,
    CopyInstead,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    Original,
    Generated,
    Conflict,
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub effect: Effect,
    pub name: Name,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub count: usize,
    pub cross_volume: bool,
    pub copy_only: bool,
}

impl Mode {
    /// A shortcut borrows even a cut selection. Neither copies nor links
    /// require volume probes or permission to retire the source.
    pub fn prepare<E>(
        cut: bool,
        link: bool,
        destination_volume: impl FnOnce() -> Result<u64, E>,
    ) -> Result<Self, E> {
        Ok(if link {
            Self::Link
        } else if cut {
            Self::Cut {
                destination_volume: destination_volume()?,
            }
        } else {
            Self::Copy
        })
    }

    /// None rejects a cut into its own directory before probing the source.
    pub fn plan<E>(
        self,
        same_directory: bool,
        source_volume: impl FnOnce() -> Result<u64, E>,
        movable: impl FnOnce() -> bool,
    ) -> Result<Option<Action>, E> {
        let effect = match self {
            Self::Link => Effect::Link,
            Self::Copy => Effect::Copy,
            Self::Cut { .. } if same_directory => return Ok(None),
            Self::Cut { destination_volume } => {
                if source_volume()? == destination_volume {
                    Effect::Move
                } else if movable() {
                    Effect::CrossVolume
                } else {
                    Effect::CopyInstead
                }
            }
        };
        let name = if same_directory || effect == Effect::Link {
            Name::Generated
        } else {
            Name::Original
        };
        Ok(Some(Action { effect, name }))
    }

    /// Review only the actions that survived the conflict decision.
    pub fn confirmation(
        self,
        external: bool,
        actions: impl IntoIterator<Item = Action>,
    ) -> Option<Confirmation> {
        if !matches!(self, Self::Cut { .. }) {
            return None;
        }
        let mut review = Confirmation {
            count: 0,
            cross_volume: false,
            copy_only: true,
        };
        for action in actions {
            if action.name != Name::Skipped {
                review.count += 1;
                review.cross_volume |=
                    matches!(action.effect, Effect::CrossVolume | Effect::CopyInstead);
                review.copy_only &= action.effect == Effect::CopyInstead;
            }
        }
        (review.count > 0 && (external || review.cross_volume)).then_some(review)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Blocked<E> {
    Cancelled,
    Uncertain,
    Denied(E),
}

/// A target is the verified output, never the requested name. A failed
/// retirement with a verified copy is a mutation, not a retryable failure.
#[derive(Debug, PartialEq, Eq)]
pub enum Commit<T, E> {
    Done(T),
    Renamed(T),
    CopiedOnly(T, E),
    Failed(E),
    Uncertain(E),
    Skipped,
    Unattempted(Blocked<E>),
    Aborted,
    Cancelled,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Inverse {
    MoveBack,
    Recycle(Command),
}

impl<T, E> Commit<T, E> {
    pub fn target(&self) -> Option<&T> {
        match self {
            Self::Done(dst) | Self::Renamed(dst) | Self::CopiedOnly(dst, _) => Some(dst),
            _ => None,
        }
    }

    pub fn status(&self) -> ResultItem {
        match self {
            Self::Done(_) => ResultItem::Complete,
            Self::Renamed(_) => ResultItem::Renamed,
            Self::CopiedOnly(..) | Self::Failed(_) => ResultItem::Failed,
            Self::Uncertain(_) => ResultItem::Uncertain,
            Self::Skipped => ResultItem::Skipped,
            Self::Unattempted(_) => ResultItem::Unattempted,
            Self::Aborted => ResultItem::Aborted,
            Self::Cancelled => ResultItem::Cancelled,
        }
    }

    /// The host still has to seal the exact output. A completed cross-volume
    /// cut retired the original: recycling its sole copy is never an undo.
    pub fn inverse(&self, effect: Effect) -> Option<Inverse> {
        match (self, effect) {
            (Self::Done(_) | Self::Renamed(_), Effect::Move) => Some(Inverse::MoveBack),
            (Self::Done(_) | Self::Renamed(_), Effect::Link) => {
                Some(Inverse::Recycle(Command::PasteLink))
            }
            (Self::Done(_) | Self::Renamed(_), Effect::Copy | Effect::CopyInstead)
            | (Self::CopiedOnly(..), Effect::CrossVolume) => Some(Inverse::Recycle(Command::Copy)),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Settlement<S> {
    Keep,
    Revoke,
    Cut { pending: Vec<S>, moved_all: bool },
}

pub struct Batch<S> {
    outcome: Outcome,
    settlement: Settlement<S>,
}

impl<S> Batch<S> {
    pub fn new(mode: Mode, count: usize) -> Self {
        Self {
            outcome: Outcome::batch(count),
            settlement: match mode {
                Mode::Copy | Mode::Link => Settlement::Keep,
                Mode::Cut { .. } => Settlement::Cut {
                    pending: Vec::new(),
                    moved_all: count > 0,
                },
            },
        }
    }

    /// One row per original ordinal. An open batch checks the gate even
    /// for a skip, but a skip wins over a block in the item report.
    pub fn step<T, E>(
        &mut self,
        action: Action,
        check: impl FnOnce() -> Result<(), E>,
        execute: impl FnOnce() -> Result<Commit<T, E>, E>,
        stopped: impl FnOnce() -> bool,
        retain_source: impl FnOnce() -> Option<S>,
    ) -> Commit<T, E> {
        let out = &mut self.outcome;
        let blocked = if out.cancelled {
            Some(Blocked::Cancelled)
        } else if out.uncertain > 0 {
            Some(Blocked::Uncertain)
        } else {
            check().err().map(|error| {
                out.cancelled = true;
                Blocked::Denied(error)
            })
        };
        let attempt = if action.name == Name::Skipped {
            Ok(Commit::Skipped)
        } else if let Some(reason) = blocked {
            Ok(Commit::Unattempted(reason))
        } else {
            execute()
        };
        let stopped = stopped();
        let result = match attempt {
            Ok(Commit::Done(dst)) if action.name == Name::Conflict => Commit::Renamed(dst),
            Ok(result) => result,
            Err(_) if stopped => Commit::Cancelled,
            Err(e) => Commit::Failed(e),
        };
        out.add(result.status());
        out.copied_only += usize::from(matches!(result, Commit::CopiedOnly(..)));
        out.cancelled |= stopped;
        if let Settlement::Cut { pending, moved_all } = &mut self.settlement {
            if !out.cancelled
                && matches!(
                    result,
                    Commit::Failed(_) | Commit::Skipped | Commit::Unattempted(_)
                )
                && let Some(source) = retain_source()
            {
                pending.push(source);
            }
            *moved_all &= matches!(result, Commit::Done(_) | Commit::Renamed(_))
                && matches!(action.effect, Effect::Move | Effect::CrossVolume);
        }
        result
    }

    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Only clipboard commands settle an offer. Copies and links keep
    /// the exact borrowed selection or revoke it; they never narrow it.
    pub fn finish(
        self,
        current: impl FnOnce() -> bool,
        sources_valid: impl FnOnce() -> bool,
    ) -> Settlement<S> {
        if self.outcome.cancelled || !current() {
            return Settlement::Revoke;
        }
        match self.settlement {
            Settlement::Keep if self.outcome.uncertain > 0 || !sources_valid() => {
                Settlement::Revoke
            }
            Settlement::Cut { pending, moved_all } => Settlement::Cut {
                pending,
                moved_all: moved_all && self.outcome.unattempted == 0,
            },
            other => other,
        }
    }
}

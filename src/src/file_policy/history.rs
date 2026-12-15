//! One committed batch. The opposite direction opens only when no retryable
//! steps remain, in reverse order of actual commits (including later retries).
use alloc::{rc::Rc, vec::Vec};
use core::cell::{Cell, RefCell};
use icon_kernel::command::{Command, Outcome, ResultItem};

#[cfg(test)]
mod tests;

/// A host-sealed inverse. These probes are for offering history, never
/// authority to commit. A changed source retires the receipt permanently;
/// a temporarily occupied destination does not.
pub trait Receipt {
    fn kind(&self) -> Command;
    fn valid(&self) -> bool;
    fn vacant(&self) -> bool;
}

pub struct Batch<S> {
    direction: Command,
    pending: Vec<Rc<S>>,
    reversed: Vec<Rc<S>>,
    unavailable: usize,
}

impl<S> Default for Batch<S> {
    fn default() -> Self {
        Self {
            direction: Command::Undo,
            pending: Vec::new(),
            reversed: Vec::new(),
            unavailable: 0,
        }
    }
}

impl<S> Batch<S> {
    /// Record a mutation in command order. None means there was a mutation
    /// but the host could not seal a safe inverse.
    pub fn add(&mut self, step: Option<S>) {
        if let Some(step) = step {
            self.pending.push(Rc::new(step));
        } else {
            self.unavailable += 1;
        }
    }

    fn turn(&mut self) {
        if self.pending.is_empty() && !self.reversed.is_empty() {
            self.pending = core::mem::take(&mut self.reversed);
            self.pending.reverse();
            self.direction = if self.direction == Command::Undo {
                Command::Redo
            } else {
                Command::Undo
            };
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocked {
    Occupied,
    Unavailable,
    Empty,
}

/// A single writer. Callbacks may invalidate or re-observe history; never
/// hold a slot borrow over host code or publish over a replacement batch.
pub struct History<S> {
    slot: RefCell<Option<Rc<Batch<S>>>>,
    busy: Cell<bool>,
    invalidated: Cell<bool>,
}

impl<S> Default for History<S> {
    fn default() -> Self {
        Self {
            slot: RefCell::new(None),
            busy: Cell::new(false),
            invalidated: Cell::new(false),
        }
    }
}

/// Shared exclusion for file commands and their availability probes.
#[must_use]
pub struct Session<'a, S>(&'a History<S>);

impl<S> Drop for Session<'_, S> {
    fn drop(&mut self) {
        self.0.busy.set(false);
    }
}

impl<S> History<S> {
    pub fn enter(&self) -> Option<Session<'_, S>> {
        if self.busy.replace(true) {
            return None;
        }
        self.invalidated.set(false);
        Some(Session(self))
    }

    /// Revoke the current command as well as any previous receipts.
    pub fn invalidate(&self) {
        self.invalidated.set(true);
        self.forget();
    }

    pub fn invalidated(&self) -> bool {
        self.invalidated.get()
    }

    /// A new mutation supersedes history even before its receipt is known.
    pub fn forget(&self) {
        self.slot.take();
    }

    pub fn remember(&self, batch: Batch<S>) {
        if !self.invalidated() {
            self.slot.replace(Some(Rc::new(batch)));
        }
    }

    fn owns(&self, batch: &Rc<Batch<S>>) -> bool {
        self.slot
            .borrow()
            .as_ref()
            .is_some_and(|h| Rc::ptr_eq(h, batch))
    }

    /// Explain a failed offer without a second round of host probes.
    pub fn blocked(&self, cmd: Command) -> Blocked {
        match self.slot.borrow().as_deref() {
            Some(b) if b.direction == cmd && !b.pending.is_empty() => Blocked::Occupied,
            Some(b) if b.unavailable > 0 => Blocked::Unavailable,
            _ => Blocked::Empty,
        }
    }
}

impl<S: Receipt> History<S> {
    /// A listing can disprove a receipt even if its source still validates.
    pub fn observe(&self, listed: impl FnMut(&S) -> bool) {
        self.refresh(listed);
    }

    fn refresh(&self, mut listed: impl FnMut(&S) -> bool) -> Option<Rc<Batch<S>>> {
        let before = self.slot.borrow().clone()?;
        let pending: Vec<_> = before
            .pending
            .iter()
            .filter(|s| s.valid() && listed(s))
            .cloned()
            .collect();
        if !self.owns(&before) {
            return None;
        }
        let retired = before.pending.len() - pending.len();
        if retired == 0 {
            return Some(before);
        }
        let mut next = Batch {
            direction: before.direction,
            pending,
            reversed: before.reversed.clone(),
            unavailable: before.unavailable + retired,
        };
        next.turn();
        if next.direction != before.direction {
            // The last conflict disappeared. Its siblings' inverses may
            // have changed while waiting; do not offer them unobserved.
            let count = next.pending.len();
            next.pending.retain(|s| s.valid() && listed(s));
            next.unavailable += count - next.pending.len();
            if !self.owns(&before) {
                return None;
            }
        }
        let next = Rc::new(next);
        self.slot.replace(Some(next.clone()));
        Some(next)
    }
}

impl<S: Receipt> Session<'_, S> {
    fn candidate(&self, cmd: Command) -> Option<Rc<Batch<S>>> {
        if !matches!(cmd, Command::Undo | Command::Redo) {
            return None;
        }
        let batch = self.0.refresh(|_| true)?;
        (batch.direction == cmd && batch.pending.iter().any(|s| s.vacant()) && self.0.owns(&batch))
            .then_some(batch)
    }

    pub fn offer(&self, cmd: Command) -> Option<Command> {
        let batch = self.candidate(cmd)?;
        let first = batch.pending.first()?.kind();
        let mixed = batch.pending.iter().any(|s| s.kind() != first);
        self.0
            .owns(&batch)
            .then_some(if mixed { Command::Paste } else { first })
    }

    /// The host must call the supplied gate again at its commit point.
    /// Err means a pre-commit failure stopping the provider batch. In
    /// contrast, Ok(Failed) is a confirmed item-local conflict: continue
    /// now, retry that item only on a new command.
    pub fn replay<E>(
        self,
        cmd: Command,
        check: impl Fn() -> bool,
        mut apply: impl FnMut(&S, &dyn Fn() -> bool) -> Result<(ResultItem, Option<S>), E>,
    ) -> Option<Outcome> {
        let batch = self.candidate(cmd)?;
        let mut next = Batch {
            direction: batch.direction,
            reversed: batch.reversed.clone(),
            ..Batch::default()
        };
        // Retired receipts are reported once, not added to the retry set.
        let mut out = Outcome {
            failed: batch.unavailable,
            ..Outcome::batch(batch.pending.len())
        };
        let denied = Cell::new(false);
        let gate = || {
            let allowed = !denied.get() && check() && self.0.owns(&batch);
            denied.set(!allowed);
            allowed
        };
        for (index, step) in batch.pending.iter().enumerate() {
            let attempted = if gate() {
                apply(step, &gate).ok()
            } else {
                None
            };
            let Some((result, inverse)) = attempted else {
                if denied.get() {
                    out.cancelled = true;
                } else {
                    out.add(ResultItem::Failed);
                }
                next.pending.extend_from_slice(&batch.pending[index..]);
                break;
            };
            out.add(result);
            match result {
                ResultItem::Failed | ResultItem::Cancelled => next.pending.push(step.clone()),
                ResultItem::Complete | ResultItem::Renamed => {
                    if let Some(inverse) = inverse {
                        next.reversed.push(Rc::new(inverse));
                    }
                }
                // An uncertain mutation must never be replayed or reversed.
                ResultItem::Aborted
                | ResultItem::Uncertain
                | ResultItem::Skipped
                | ResultItem::Unattempted => {}
            }
            if !matches!(result, ResultItem::Complete | ResultItem::Failed) {
                next.pending.extend_from_slice(&batch.pending[index + 1..]);
                break;
            }
        }
        next.turn();
        if self.0.owns(&batch) {
            self.0.remember(next);
        }
        Some(out)
    }
}

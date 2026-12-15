//! A clipboard observation binds names to one selection. The host supplies
//! the data object, sequence observations, source checks and final receipt.
use crate::paste::{Batch, Settlement};
use alloc::{rc::Rc, vec::Vec};
use core::cell::{Cell, RefCell};

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub enum AccessError<E> {
    Unavailable,
    InvalidSource,
    Changed,
    Host(E),
}

#[derive(Clone, Copy)]
struct External {
    sequence: u32,
    clock: fn() -> u32,
}

#[derive(Clone, Copy)]
enum Intent {
    Unread,
    Reading,
    Known { cut: bool },
}

pub struct Offer<S, D> {
    pub items: Vec<S>,
    pub data: Rc<D>,
    intent: Cell<Intent>,
    active: Rc<Cell<bool>>,
    external: Option<External>,
    retry: bool,
}

impl<S, D> Offer<S, D> {
    pub fn is_external(&self) -> bool {
        self.external.is_some()
    }

    /// A bound selection with an unresolved intent is not a copy.
    pub fn cut(&self) -> Option<bool> {
        match self.intent.get() {
            Intent::Known { cut } => Some(cut),
            Intent::Unread | Intent::Reading => None,
        }
    }

    pub fn revoke(&self) {
        self.active.set(false);
    }

    /// A visibility probe must not consume the offer. Source validation can
    /// pump messages, including cancellation or publication of a new owner.
    pub fn valid(&self, validate: impl FnOnce(&[S]) -> bool) -> bool {
        self.active.get() && validate(&self.items) && self.active.get()
    }

    /// For execution, a sequence change invalidates all outstanding clones.
    pub fn current(&self) -> bool {
        if self.active.get()
            && let Some(ext) = self.external
            && (ext.clock)() != ext.sequence
        {
            self.revoke();
        }
        self.active.get() && self.cut().is_some()
    }
}

type Slot<S, D> = RefCell<Option<Rc<Offer<S, D>>>>;

pub struct Clipboard<S, D> {
    owned: Slot<S, D>,
    external: Slot<S, D>,
}

impl<S, D> Default for Clipboard<S, D> {
    fn default() -> Self {
        Self {
            owned: RefCell::new(None),
            external: RefCell::new(None),
        }
    }
}

impl<S, D> Clipboard<S, D> {
    pub fn owned(&self) -> Option<Rc<Offer<S, D>>> {
        self.owned.borrow().clone()
    }

    /// A hit includes inactive offers: a consumed or revoked sequence must
    /// never fall through to a fresh lookup of the same paths.
    pub fn external(&self, clock: impl FnOnce() -> u32) -> Option<Rc<Offer<S, D>>> {
        let saved = self.external.borrow().clone()?;
        saved.external.filter(|ext| ext.sequence == clock())?;
        Some(saved)
    }

    pub fn cut_items(&self, validate: impl FnOnce(&[S]) -> bool) -> Vec<S>
    where
        S: Clone,
    {
        self.owned()
            .filter(|o| o.cut() == Some(true) && o.valid(validate))
            .map_or_else(Vec::new, |o| o.items.clone())
    }

    pub fn cancel_cut(&self) {
        if let Some(offer) = self.owned().filter(|o| o.cut() == Some(true)) {
            offer.revoke();
        }
    }

    pub fn publish<E>(
        &self,
        items: Vec<S>,
        cut: bool,
        send: impl FnOnce(Rc<Cell<bool>>) -> Result<D, E>,
    ) -> Result<Rc<Offer<S, D>>, AccessError<E>> {
        self.bind(None, |active| {
            Ok((
                items,
                Intent::Known { cut },
                send(active).map_err(AccessError::Host)?,
            ))
        })
    }

    /// Only an explicit paste may invoke read. Keep the original binding
    /// even when its source is stale or the batch has already completed.
    pub fn read_external<E>(
        &self,
        clock: fn() -> u32,
        read: impl FnOnce() -> Result<(Vec<S>, D), E>,
        preferred: impl FnOnce(&D) -> Result<bool, E>,
        validate: impl FnOnce(&[S]) -> bool,
    ) -> Result<Rc<Offer<S, D>>, AccessError<E>> {
        let sequence = clock();
        if sequence == 0 {
            return Err(AccessError::Unavailable);
        }
        let (offer, invalid) = if let Some(saved) = self.external(|| sequence) {
            (saved, AccessError::InvalidSource)
        } else {
            // Bind the original sources and payload before asking the provider
            // for its intent. Either that read or validation may fail or reenter.
            let captured = self.bind(Some(External { sequence, clock }), |_| {
                let (items, data) = read().map_err(AccessError::Host)?;
                if sequence != clock() {
                    return Err(AccessError::Changed);
                }
                Ok((items, Intent::Unread, data))
            })?;
            (captured, AccessError::Changed)
        };
        if !offer.active.get() {
            return Err(invalid);
        }
        match offer.intent.get() {
            Intent::Reading => return Err(AccessError::Changed),
            Intent::Known { .. } => (),
            Intent::Unread => {
                offer.intent.set(Intent::Reading);
                let result = preferred(&offer.data);
                if sequence != clock() || !offer.active.get() {
                    offer.revoke();
                    return Err(AccessError::Changed);
                }
                let cut = result
                    .inspect_err(|_| offer.intent.set(Intent::Unread))
                    .map_err(AccessError::Host)?;
                offer.intent.set(Intent::Known { cut });
            }
        }
        if !offer.valid(validate) || !offer.current() {
            return Err(invalid);
        }
        Ok(offer)
    }

    // No slot borrows over a host call, including dropping an old payload.
    fn bind<E>(
        &self,
        source: Option<External>,
        prepare: impl FnOnce(Rc<Cell<bool>>) -> Result<(Vec<S>, Intent, D), AccessError<E>>,
    ) -> Result<Rc<Offer<S, D>>, AccessError<E>> {
        let owned = self.owned();
        let external = self.external.borrow().clone();
        if source.is_some()
            && let Some(old) = &external
        {
            old.revoke();
        }
        let active = Rc::new(Cell::new(true));
        let (items, intent, data) = prepare(active.clone()).inspect_err(|_| active.set(false))?;
        let unchanged = |slot: &Slot<S, D>, prior: &Option<Rc<Offer<S, D>>>| {
            slot.borrow().as_ref().map(Rc::as_ptr) == prior.as_ref().map(Rc::as_ptr)
        };
        if !unchanged(&self.owned, &owned) || !unchanged(&self.external, &external) {
            active.set(false);
            return Err(AccessError::Changed);
        }
        let next = Rc::new(Offer {
            items,
            intent: Cell::new(intent),
            data: Rc::new(data),
            active,
            external: source,
            retry: false,
        });
        let slot = if source.is_some() {
            &self.external
        } else {
            if let Some(old) = external {
                old.revoke();
            }
            &self.owned
        };
        if let Some(old) = slot.replace(Some(next.clone())) {
            old.revoke();
        }
        Ok(next)
    }

    /// Only the original, completely moved cut can earn a receipt. A retry
    /// has its own lifetime but still refers to the original data object.
    pub fn finish(
        &self,
        offer: &Rc<Offer<S, D>>,
        batch: Batch<S>,
        current: impl FnOnce() -> bool,
        validate: impl Fn(&[S]) -> bool,
        moved: impl FnOnce(&D),
    ) -> usize
    where
        S: PartialEq,
    {
        let completed = batch.outcome().completed;
        let (mut pending, moved_all) = match batch.finish(current, || offer.valid(&validate)) {
            Settlement::Keep => return 0,
            Settlement::Revoke => {
                offer.revoke();
                return 0;
            }
            Settlement::Cut { pending, moved_all } => (pending, moved_all),
        };
        // A later step can invalidate a previously retryable source. Only
        // accept an ordered subset of the bound selection, never new paths.
        let mut originals = offer.items.iter();
        if offer.cut() != Some(true) || !pending.iter().all(|p| originals.any(|item| item == p)) {
            offer.revoke();
            return 0;
        }
        let whole = moved_all && pending.is_empty() && completed == offer.items.len();
        pending.retain(|item| validate(core::slice::from_ref(item)));
        let current = offer.current();
        offer.revoke();
        let slot = if offer.is_external() {
            &self.external
        } else {
            &self.owned
        };
        if !current || !slot.borrow().as_ref().is_some_and(|o| Rc::ptr_eq(o, offer)) {
            return 0;
        }
        let count = pending.len();
        if count != 0 {
            slot.replace(Some(Rc::new(Offer {
                items: pending,
                intent: Cell::new(Intent::Known { cut: true }),
                data: offer.data.clone(),
                active: Rc::new(Cell::new(true)),
                external: offer.external,
                retry: true,
            })));
        } else if whole && !offer.retry {
            moved(&offer.data);
        }
        count
    }
}

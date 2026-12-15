//! Carry layout, selection, accessibility and image candidates across
//! snapshots, never authority to operate on a file. Names and file IDs
//! are opaque, exact host keys.
use std::{borrow::Borrow, collections::HashMap, hash::Hash};

#[cfg(test)]
mod tests;

/// A file ID can be reused. Creation time distinguishes its incarnations;
/// size, write time and other mutable metadata do not define continuity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File<K> {
    pub id: K,
    pub created: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum Observation<K> {
    Live(File<K>),
    /// Last trusted stamp, copied forward while the source is unavailable.
    Retained(File<K>),
    Virtual,
    Placeholder,
    Unresolved,
}

impl<K: Eq> Observation<K> {
    fn matches_name(&self, old: Option<File<K>>) -> bool {
        match self {
            Self::Live(file) | Self::Retained(file) => old.as_ref() == Some(file),
            Self::Virtual => true,
            Self::Placeholder => old.is_none(),
            Self::Unresolved => false,
        }
    }
}

/// Layout-only continuity for an already ordered listing.
pub fn mapping<N: Eq + Hash, K: Copy + Eq + Hash>(
    before: impl ExactSizeIterator<Item = (N, Option<File<K>>)> + Clone,
    now: impl ExactSizeIterator<Item = (N, Observation<K>)>,
) -> Vec<Option<usize>> {
    Previous::new(before).mapping(now)
}

/// One exact-name index serves offline retention, ordering and matching.
/// Pass borrowed names and a replayable view over the old columns.
pub struct Previous<N, K, Rows> {
    rows: Rows,
    names: HashMap<N, (usize, Option<File<K>>)>,
}

impl<N, K, Rows> Previous<N, K, Rows>
where
    N: Eq + Hash,
    K: Copy + Eq + Hash,
    Rows: ExactSizeIterator<Item = (N, Option<File<K>>)> + Clone,
{
    pub fn new(rows: Rows) -> Self {
        let names = rows
            .clone()
            .enumerate()
            .map(|(i, (name, file))| (name, (i, file)))
            .collect();
        Self { rows, names }
    }

    /// Prefer the last displayed row over a failed observation of that
    /// name, but keep first sightings even if they could not be resolved.
    /// Live aliases must win normalization *before* restoring old order.
    pub fn merge<R, Q: ?Sized + Hash + Eq>(
        &self,
        rows: &mut Vec<R>,
        name: impl Fn(&R) -> &Q,
        incomplete: bool,
        disconnected: impl Fn(&Q) -> bool,
        restore: impl Fn(usize) -> R,
        normalize: impl FnOnce(&mut Vec<R>),
    ) where
        N: Borrow<Q>,
    {
        if incomplete {
            rows.retain(|row| {
                let key = name(row);
                !disconnected(key) || !self.names.contains_key(key)
            });
            for (id, (key, _)) in self.rows.clone().enumerate() {
                if disconnected(key.borrow()) {
                    rows.push(restore(id));
                }
            }
            normalize(rows);
        }
        // Stable for newcomers. Hash each name once, not per comparison.
        rows.sort_by_cached_key(|row| self.names.get(name(row)).map_or(usize::MAX, |p| p.0));
    }

    /// Both comparisons receive (previous index, new index). Reject
    /// cross-root matches only after counting all possible hard links.
    pub fn plan(
        self,
        now: impl ExactSizeIterator<Item = (N, Observation<K>)>,
        origin_changed: bool,
        same_parent: impl Fn(usize, usize) -> bool,
        same_parsing: impl Fn(usize, usize) -> bool,
    ) -> Plan {
        let mut layout = self.mapping(now);
        if origin_changed {
            for (id, prior) in layout.iter_mut().enumerate() {
                if prior.is_some_and(|old| !same_parent(old, id)) {
                    *prior = None;
                }
            }
        }
        let mut images = None;
        for (id, prior) in layout.iter().enumerate() {
            if prior.is_some_and(|old| !same_parsing(old, id)) {
                images.get_or_insert_with(|| layout.clone())[id] = None;
            }
        }
        Plan { layout, images }
    }

    fn mapping(
        self,
        now: impl ExactSizeIterator<Item = (N, Observation<K>)>,
    ) -> Vec<Option<usize>> {
        let Self {
            rows: before,
            names,
        } = self;
        let mut used = vec![false; before.len()];
        let mut previous = Vec::with_capacity(now.len());
        let mut candidates = HashMap::new();
        for (name, observation) in now {
            let exact = names.get(&name).and_then(|&(i, file)| {
                if used[i] || !observation.matches_name(file) {
                    return None;
                }
                used[i] = true;
                Some(i)
            });
            match observation {
                // Keeping a stale name in its cell cannot prove which of
                // the other links survived. Veto all renames for that ID.
                Observation::Retained(file) => {
                    candidates.insert(file.id, None);
                }
                Observation::Live(file) if exact.is_none() => {
                    candidates
                        .entry(file.id)
                        .and_modify(|entry| *entry = None)
                        .or_insert(Some((previous.len(), file.created)));
                }
                _ => {}
            }
            previous.push(exact);
        }
        if candidates.is_empty() {
            return previous;
        }

        // Count unmatched names on both sides by ID, not by incarnation.
        // A conflicting creation time must not make a pair look unique.
        let mut unmatched = HashMap::new();
        for (i, (_, file)) in before.enumerate() {
            if !used[i]
                && let Some(file) = file
            {
                unmatched
                    .entry(file.id)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some((i, file.created)));
            }
        }
        for (id, candidate) in candidates {
            if let Some((new, created)) = candidate
                && let Some(&Some((old, prior))) = unmatched.get(&id)
                && created == prior
            {
                previous[new] = Some(old);
            }
        }
        previous
    }
}

/// A single layout/UIA remap. Image reuse may be stricter, and is
/// always subject to the host cache's own binding and version checks.
pub struct Plan {
    layout: Vec<Option<usize>>,
    images: Option<Vec<Option<usize>>>,
}

impl Plan {
    pub fn layout(&self) -> &[Option<usize>] {
        &self.layout
    }

    pub fn images(&self) -> &[Option<usize>] {
        self.images.as_deref().unwrap_or(&self.layout)
    }
}

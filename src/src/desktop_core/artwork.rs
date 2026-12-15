//! Saved artwork follows a persistent object key, not a live row or a path.
//! The host supplies keys in snapshot order and owns the opaque image bytes.
mod codec;
#[cfg(test)]
mod tests;

use crate::model::ObjectKey;
pub use codec::{INVALID, LIMIT, decode, encode, full};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A present key with no image reserves the name of a default hard link.
/// It participates in matching just like a customized sibling.
pub type Entries<T> = BTreeMap<ObjectKey, Option<T>>;

/// Row to saved key. Resolving a new snapshot never changes the collection.
#[derive(Default)]
pub struct Bindings(HashMap<usize, ObjectKey>);

impl Bindings {
    /// Keep absent keys in the iterator so row numbers remain stable.
    pub fn new<T>(entries: &Entries<T>, rows: impl IntoIterator<Item = Option<ObjectKey>>) -> Self {
        let mut bound = Self::default();
        if entries.is_empty() {
            return bound;
        }
        let mut unused = entries.keys().collect::<HashSet<_>>();
        let mut unmatched = HashMap::new();
        for (row, key) in rows.into_iter().enumerate() {
            let Some(key) = key else { continue };
            if unused.remove(&key) {
                bound.0.insert(row, key);
            } else {
                unmatched
                    .entry(key.identity)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(row));
            }
        }
        // Only one unmatched name on EACH side proves a rename. In
        // particular, do not drop default siblings when counting old names.
        let mut unique = HashMap::new();
        for key in unused {
            if let Some(&Some(row)) = unmatched.get(&key.identity) {
                unique
                    .entry(row)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(key));
            }
        }
        bound.0.extend(
            unique
                .into_iter()
                .filter_map(|(row, key)| Some((row, key?.clone()))),
        );
        bound
    }

    pub fn key(&self, row: usize) -> Option<&ObjectKey> {
        self.0.get(&row)
    }

    /// An added link can make a unique rename ambiguous even if the host
    /// would otherwise reuse the old row's cached pixels.
    pub fn retain_unchanged(&self, before: &Self, remap: &mut HashMap<usize, usize>) {
        remap.retain(|old, new| before.key(*old) == self.key(*new));
    }

    /// Stage an edit, including resolved renames of this object's siblings.
    /// The host publishes the copy and invalidates these rows only after save.
    pub fn prepare<T: Clone>(
        &self,
        entries: &Entries<T>,
        rows: impl IntoIterator<Item = Option<ObjectKey>>,
        id: usize,
        current: ObjectKey,
        replacement: Option<T>,
    ) -> (Entries<T>, HashSet<usize>) {
        let mut next = entries.clone();
        let mut affected = HashSet::from([id]);
        if !current.leaf.is_empty() {
            for (row, key) in rows.into_iter().enumerate() {
                let Some(key) = key else { continue };
                if key.identity != current.identity {
                    continue;
                }
                affected.insert(row);
                if let Some(previous) = self.key(row)
                    && previous != &key
                    && let Some(art) = next.remove(previous)
                {
                    next.insert(key, art);
                } else {
                    next.entry(key).or_insert(None);
                }
            }
        }
        next.insert(current.clone(), replacement);
        // Restoring the last custom image releases all its name reservations.
        if !next
            .iter()
            .any(|(k, art)| k.identity == current.identity && art.is_some())
        {
            next.retain(|k, _| k.identity != current.identity);
        }
        (next, affected)
    }
}

//! Per-object artwork belongs only to the daily surface. Shell sources and
//! file associations never change; the original remains the fallback.
mod cleanup;
pub(crate) mod codec;
pub(crate) mod editor;
mod store;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::fill_fixture;

use crate::{AppResult, model::ObjectKey, pixels::Image, shell::recycle, snapshot::Bound};
pub(crate) use cleanup::{Cleanup, Confirmed};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
pub(crate) use store::Store;

pub(crate) fn supported(item: &Bound) -> bool {
    item.version.is_some_and(|v| v.local())
        || item.version.is_none() && item.source.as_encoded_bytes().starts_with(b"::")
}

pub(crate) const SIDE: i32 = 256;

pub(crate) enum Change {
    Replace(Image),
    Restore,
    Clean,
}

pub(crate) struct Pending {
    next: store::Entries,
    affected: HashSet<usize>,
    version: Option<crate::snapshot::Stamp>,
    clean_only: bool,
}

// The immutable payload can travel with a thumbnail job. Decoding, resizing
// and applying Shell overlays all happen on the existing image STA.
#[derive(Clone)]
pub(crate) struct Artwork(Arc<[u8]>);

impl Artwork {
    pub(crate) fn scaled(&self, size: i32) -> AppResult<Image> {
        let original = self.image()?;
        if size == SIDE {
            return Ok(original);
        }
        codec::crop(&original, 0, 0, SIDE, size)
    }
}

fn key(item: &Bound, full: Option<bool>) -> Option<ObjectKey> {
    if !supported(item) {
        return None;
    }
    // Reuse the layout's parent ID, object ID and both creation times.
    // Never match a replacement by path, or a namespace item by its label.
    let parsing = item.source.to_ascii_uppercase();
    let mut key = item.layout_item("", &parsing).key?;
    if recycle::is_bin(item) {
        key.identity.push(u8::from(full?));
    }
    Some(key)
}

impl Store {
    // A new hard link may make a previously unique rename ambiguous. The
    // unchanged row must then drop its old pixels, not just its binding.
    pub(crate) fn rebind_images(&mut self, sources: &[Bound], remap: &mut HashMap<usize, usize>) {
        let old = std::mem::take(&mut self.bound);
        self.bind(sources);
        remap.retain(|before, after| old.get(before) == self.bound.get(after));
    }

    // A leaf disambiguates hard links. A new spelling inherits a custom
    // icon only when exactly one old and one new leaf remain unmatched.
    pub(crate) fn bind(&mut self, sources: &[Bound]) {
        self.bound.clear();
        if self.entries.is_empty() {
            return;
        }
        let mut unused = self.entries.keys().collect::<HashSet<_>>();
        let mut unmatched = HashMap::new();
        for (id, item) in sources.iter().enumerate() {
            if recycle::is_bin(item) {
                continue;
            }
            let Some(k) = key(item, None) else { continue };
            if unused.remove(&k) {
                self.bound.insert(id, k);
            } else {
                unmatched
                    .entry(k.identity)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(id));
            }
        }
        let mut unique = HashMap::new();
        for k in unused {
            if let Some(&Some(id)) = unmatched.get(&k.identity) {
                unique
                    .entry(id)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(k));
            }
        }
        self.bound.extend(
            unique
                .into_iter()
                .filter_map(|(id, k)| Some((id, k?.clone()))),
        );
    }

    pub(crate) fn artwork(&self, id: usize, item: &Bound, full: Option<bool>) -> Option<&Artwork> {
        if full.is_some() {
            return self.entries.get(&key(item, full)?)?.as_ref();
        }
        self.entries.get(self.bound.get(&id)?)?.as_ref()
    }

    pub(crate) fn prepare(
        &self,
        id: usize,
        sources: &[Bound],
        full: Option<bool>,
        change: Change,
    ) -> AppResult<Pending> {
        let item = &sources[id];
        let current = key(item, full).ok_or("无法确认图标身份，请刷新后重试")?;
        let mut next = self.entries.clone();
        if matches!(change, Change::Clean) {
            return Ok(Pending {
                next,
                affected: HashSet::new(),
                version: self.version,
                clean_only: true,
            });
        }
        let mut affected = HashSet::from([id]);
        // Persist only the edited object's siblings. Without a record for
        // unmodified B, moving A away would look exactly like renaming A to B.
        // Commit uniquely matched renames (including default siblings) only
        // on Save, never on refresh. Ambiguous old names remain unassigned.
        if !current.leaf.is_empty() {
            for (row, candidate) in sources.iter().enumerate() {
                let Some(k) = key(candidate, None) else {
                    continue;
                };
                if k.identity != current.identity {
                    continue;
                }
                affected.insert(row);
                if let Some(previous) = self.bound.get(&row)
                    && previous != &k
                    && let Some(art) = next.remove(previous)
                {
                    next.insert(k, art);
                } else {
                    next.entry(k).or_insert(None);
                }
            }
        }
        let replacement = match change {
            Change::Clean => unreachable!(),
            Change::Restore => None,
            Change::Replace(image) => Some(Artwork::encode(image)?),
        };
        next.insert(current.clone(), replacement);
        // Once all custom images of this object are restored, no record of
        // it or its otherwise unmodified sibling names needs to remain.
        if !next
            .iter()
            .any(|(k, art)| k.identity == current.identity && art.is_some())
        {
            next.retain(|k, _| k.identity != current.identity);
        }
        Ok(Pending {
            next,
            affected,
            version: self.version,
            clean_only: false,
        })
    }

    pub(crate) fn apply(
        &mut self,
        id: usize,
        sources: &[Bound],
        mut pending: Pending,
        cleanup: Option<Confirmed>,
    ) -> AppResult<HashSet<usize>> {
        if pending.version != self.version || pending.clean_only && cleanup.is_none() {
            return Err(store::CONFLICT.into());
        }
        if let Some(verified) = &cleanup {
            verified.prune(&mut pending.next, sources, self.version)?;
        }
        self.save(&pending.next, &sources[id], cleanup.as_ref())?;
        self.entries = pending.next;
        self.bind(sources);
        Ok(pending.affected)
    }

    #[cfg(test)]
    fn commit(
        &mut self,
        id: usize,
        sources: &[Bound],
        full: Option<bool>,
        change: Change,
    ) -> AppResult<HashSet<usize>> {
        self.apply(id, sources, self.prepare(id, sources, full, change)?, None)
    }
}

//! A workspace-owned pixel budget. No native handles or process-wide state.
use super::ports::IconImage;
use crate::domain::catalog::ItemTarget;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub const PIXEL_BUDGET: usize = 8 * 1024 * 1024;
const ENTRY_LIMIT: usize = 1024;
const OWNER_LIMIT: usize = 128;
type Key = (u64, ItemTarget);
struct Entry {
    image: Rc<IconImage>,
    bytes: usize,
    used: u64,
}
struct Cache {
    entries: BTreeMap<Key, Entry>,
    clock: u64,
    bytes: usize,
    budget: usize,
    next_owner: u64,
}
impl Cache {
    fn remove(&mut self, key: &Key) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.bytes;
        }
    }
    fn touch(&mut self, key: &Key) {
        if self.clock == u64::MAX {
            // Preserve order if the counter ever wraps, without duplicating pixels.
            let mut order: Vec<_> = self
                .entries
                .iter()
                .map(|(k, v)| (v.used, k.clone()))
                .collect();
            order.sort_unstable();
            for (used, (_, key)) in order.into_iter().enumerate() {
                self.entries.get_mut(&key).unwrap().used = used as u64;
            }
            self.clock = self.entries.len() as u64;
        }
        self.clock += 1;
        self.entries.get_mut(key).expect("cached entry").used = self.clock;
    }
    fn oldest(&self, owner: Option<u64>) -> Option<Key> {
        // Search only on admission/eviction; drawing a cached icon is O(log n).
        self.entries
            .iter()
            .filter(|(key, _)| owner.is_none_or(|owner| key.0 == owner))
            .min_by_key(|(_, entry)| entry.used)
            .map(|(key, _)| key.clone())
    }
}

/// Shared only by the sessions of one workspace, on its UI thread.
pub struct IconCachePool(Rc<RefCell<Cache>>);
impl Default for IconCachePool {
    fn default() -> Self {
        Self::new(PIXEL_BUDGET)
    }
}
impl IconCachePool {
    pub fn new(budget: usize) -> Self {
        Self(Rc::new(RefCell::new(Cache {
            entries: BTreeMap::new(),
            clock: 0,
            bytes: 0,
            budget,
            next_owner: 0,
        })))
    }
    pub fn session(&self) -> IconCache {
        let mut cache = self.0.borrow_mut();
        let owner = cache.next_owner;
        cache.next_owner = owner
            .checked_add(1)
            .expect("icon cache owner IDs exhausted");
        IconCache {
            shared: self.0.clone(),
            owner,
        }
    }
    /// Pixel allocation capacity, excluding keys/metadata and worker results.
    pub fn allocated_bytes(&self) -> usize {
        self.0.borrow().bytes
    }
}

/// Dropping a box releases its entries without affecting another box's images.
pub struct IconCache {
    shared: Rc<RefCell<Cache>>,
    owner: u64,
}
impl Default for IconCache {
    fn default() -> Self {
        IconCachePool::default().session()
    }
}
impl IconCache {
    pub fn get(&self, target: &ItemTarget) -> Option<Rc<IconImage>> {
        let mut cache = self.shared.borrow_mut();
        let key = (self.owner, target.clone());
        let image = cache.entries.get(&key)?.image.clone();
        cache.touch(&key);
        Some(image)
    }
    pub fn contains_key(&self, target: &ItemTarget) -> bool {
        self.shared
            .borrow()
            .entries
            .contains_key(&(self.owner, target.clone()))
    }
    pub fn len(&self) -> usize {
        self.shared
            .borrow()
            .entries
            .keys()
            .filter(|key| key.0 == self.owner)
            .count()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn insert(&mut self, target: ItemTarget, image: IconImage) -> bool {
        let Some(pixels) = (image.size as usize).checked_mul(image.size as usize) else {
            return false;
        };
        let Some(bytes) = image.pixels.capacity().checked_mul(size_of::<u32>()) else {
            return false;
        };
        let mut cache = self.shared.borrow_mut();
        if pixels == 0 || image.pixels.len() != pixels || bytes > cache.budget {
            return false;
        }
        let key = (self.owner, target);
        cache.remove(&key);
        if cache.entries.keys().filter(|k| k.0 == self.owner).count() >= OWNER_LIMIT {
            if let Some(oldest) = cache.oldest(Some(self.owner)) {
                cache.remove(&oldest);
            }
        }
        while cache.bytes > cache.budget - bytes || cache.entries.len() >= ENTRY_LIMIT {
            let Some(oldest) = cache.oldest(None) else {
                break;
            };
            cache.remove(&oldest);
        }
        cache.bytes += bytes;
        cache.entries.insert(
            key.clone(),
            Entry {
                image: Rc::new(image),
                bytes,
                used: 0,
            },
        );
        cache.touch(&key);
        true
    }
    pub fn remove(&mut self, target: &ItemTarget) {
        self.shared
            .borrow_mut()
            .remove(&(self.owner, target.clone()));
    }
    pub fn clear(&mut self) {
        let mut cache = self.shared.borrow_mut();
        let keys: Vec<_> = cache
            .entries
            .keys()
            .filter(|key| key.0 == self.owner)
            .cloned()
            .collect();
        for key in keys {
            cache.remove(&key);
        }
    }
}
impl Drop for IconCache {
    fn drop(&mut self) {
        self.clear();
    }
}

/// An evicted icon must not trigger a request/redraw/eviction loop at rest.
/// Retry when it re-enters the viewport or the catalog/DPI is invalidated.
#[derive(Default)]
pub struct IconDemand {
    requested: BTreeSet<ItemTarget>,
}
impl IconDemand {
    pub fn retain_visible(&mut self, visible: &BTreeSet<ItemTarget>) {
        self.requested.retain(|target| visible.contains(target));
    }
    pub fn requested(&self, target: &ItemTarget) -> bool {
        self.requested.contains(target)
    }
    pub fn mark_requested(&mut self, target: ItemTarget) {
        self.requested.insert(target);
    }
    pub fn clear(&mut self) {
        self.requested.clear();
    }
}

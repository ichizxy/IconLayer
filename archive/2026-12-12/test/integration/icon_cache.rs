use desktop_organizer::{
    application::{
        icon_cache::{IconCachePool, IconDemand},
        ports::IconImage,
    },
    domain::catalog::ItemTarget,
};
use std::{collections::BTreeSet, rc::Rc};

fn target(name: impl Into<String>) -> ItemTarget {
    ItemTarget::FileSystem(name.into().into())
}
fn image(size: u32) -> IconImage {
    IconImage {
        size,
        pixels: vec![0xff112233; (size * size) as usize],
    }
}

#[test]
fn global_lru_budget_and_owner_drop_release_actual_images() {
    let pool = IconCachePool::new(512);
    let mut a = pool.session();
    let mut b = pool.session();
    let same = target("same-item");
    assert!(a.insert(same.clone(), image(8)));
    assert!(b.insert(same.clone(), image(8)));
    let removed = Rc::downgrade(&b.get(&same).unwrap());
    let retained = Rc::downgrade(&a.get(&same).unwrap()); // last used
    assert!(b.insert(target("new"), image(8)));
    assert!(!b.contains_key(&same));
    assert!(removed.upgrade().is_none());
    assert!(retained.upgrade().is_some());
    assert_eq!(pool.allocated_bytes(), 512);
    drop(a);
    assert!(retained.upgrade().is_none());
    assert_eq!(pool.allocated_bytes(), 256);
    assert_eq!(b.len(), 1);
    b.clear();
    assert_eq!(pool.allocated_bytes(), 0);
}

#[test]
fn many_boxes_and_large_icons_share_one_budget_instead_of_multiplying_it() {
    let budget = 1024 * 1024;
    let pool = IconCachePool::new(budget);
    let mut boxes: Vec<_> = (0..40).map(|_| pool.session()).collect();
    for (owner, icons) in boxes.iter_mut().enumerate() {
        for index in 0..16 {
            assert!(icons.insert(target(format!("{owner}-{index}")), image(128)));
            assert!(pool.allocated_bytes() <= budget);
        }
    }
    assert_eq!(boxes.iter().map(|c| c.len()).sum::<usize>(), 16);
    assert_eq!(pool.allocated_bytes(), budget);
    boxes.clear();
    assert_eq!(pool.allocated_bytes(), 0);
    let mut boxes: Vec<_> = (0..9).map(|_| pool.session()).collect();
    for icons in &mut boxes {
        for index in 0..128 {
            icons.insert(target(index.to_string()), image(1));
        }
    }
    assert_eq!(boxes.iter().map(|c| c.len()).sum::<usize>(), 1024);
    assert_eq!(pool.allocated_bytes(), 4096);
    drop(boxes);
    assert_eq!(pool.allocated_bytes(), 0);
}

#[test]
fn cache_accounts_for_capacity_replacement_and_rejects_invalid_pixels() {
    let pool = IconCachePool::new(512);
    let mut icons = pool.session();
    let key = target("image");
    let mut pixels = Vec::with_capacity(128);
    pixels.resize(64, 0xff112233);
    assert!(icons.insert(key.clone(), IconImage { size: 8, pixels }));
    assert_eq!(pool.allocated_bytes(), 512);
    assert!(!icons.insert(key.clone(), image(16)));
    assert!(!icons.insert(
        key.clone(),
        IconImage {
            size: 8,
            pixels: vec![0; 2]
        }
    ));
    assert_eq!(icons.get(&key).unwrap().size, 8);
    assert!(icons.insert(key.clone(), image(4)));
    assert_eq!(pool.allocated_bytes(), 64);
    icons.remove(&key);
    assert_eq!(pool.allocated_bytes(), 0);

    // A byte budget alone must not allow unlimited tiny entries per owner.
    for i in 0..200 {
        icons.insert(target(i.to_string()), image(1));
    }
    assert_eq!(icons.len(), 128);
    assert_eq!(pool.allocated_bytes(), 512);
}

#[test]
fn eviction_does_not_repeat_loads_until_viewport_changes_or_invalidation() {
    let pool = IconCachePool::new(256);
    let mut icons = pool.session();
    let mut other = pool.session();
    let mut demand = IconDemand::default();
    let key = target("visible");
    let visible = BTreeSet::from([key.clone()]);
    demand.retain_visible(&visible);
    assert!(!demand.requested(&key));
    demand.mark_requested(key.clone());
    icons.insert(key.clone(), image(8));
    other.insert(target("pressure"), image(8));
    assert!(!icons.contains_key(&key));
    for _ in 0..100 {
        demand.retain_visible(&visible);
        assert!(demand.requested(&key));
    }
    demand.retain_visible(&BTreeSet::new());
    demand.retain_visible(&visible);
    assert!(!demand.requested(&key));
    demand.mark_requested(key.clone());
    demand.clear();
    assert!(!demand.requested(&key));
}

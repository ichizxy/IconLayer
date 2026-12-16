use super::*;

#[test]
fn a_small_budget_limits_dispatch_retry_and_replacement_together() {
    let mut limits = *DESKTOP.limits();
    limits.images.bytes = 8;
    limits.images.entries = 2;
    limits.image_jobs = 1;
    let budget = Budget::reserve((60 << 20) + 8, limits).unwrap();
    let mut schedule = Schedule::with_budget(&budget);
    let now = Instant::now();
    let a = (0, 48);
    let b = (1, 48);
    schedule.show([a, b]);
    let retry = schedule.missed(now - Duration::from_millis(300), None);
    assert!(schedule.request(a, 1, None));
    schedule.submitted(a);
    assert!(schedule.at_capacity(usize::MAX));
    assert!(!schedule.request(b, 1, Some(Reload::Now)));
    assert!(
        schedule
            .retries(now, std::iter::once((b, retry)))
            .is_empty()
    );
    let pressure = schedule.begin_poll();
    assert!(schedule.finish(a));
    assert_eq!(schedule.retries(now, std::iter::once((b, retry))), [b]);
    schedule.submitted(b);
    assert!(!schedule.needs_refill(pressure, 2));
    assert!(schedule.finish(b));
    assert!(!schedule.request(a, 2, None));
    assert!(schedule.request(a, 2, Some(Reload::Now)));
    let place = |used, old, cost| placement_with(&budget, used, old, cost);
    assert_eq!(place(8, Some(4), 4), Placement::Install { bytes: 8 });
    assert_eq!(place(8, Some(4), 5), Placement::Keep);
    assert_eq!(place(0, Some(4), 1), Placement::Keep);
    assert_eq!(place(4, None, usize::MAX), Placement::Fallback);
}

#[test]
fn a_pending_size_reserves_a_slot_but_a_refresh_can_reuse_its_own() {
    let mut schedule = Schedule::default();
    let cached = MAX_IMAGES - 1;
    let key = (4, 48);
    assert!(schedule.request(key, cached, None));
    schedule.submitted(key);
    assert!(!schedule.request(key, cached, Some(Reload::Now)));
    assert!(schedule.at_capacity(cached));
    assert!(!schedule.request((4, 72), cached, None));
    assert!(!schedule.request((5, 48), cached, Some(Reload::Idle)));
    assert!(schedule.request((5, 48), cached, Some(Reload::Now)));
    assert!(schedule.finish(key));
    assert!(!schedule.finish(key));
    assert!(schedule.request((4, 72), cached, None));
}

#[test]
fn cache_pressure_wakes_only_a_blocked_visible_frame_after_space_opens() {
    let mut schedule = Schedule::default();
    let cached = MAX_IMAGES - 1;
    let a = (0, 48);
    let b = (1, 48);
    let poll = |schedule: &mut Schedule, count| {
        let pressure = schedule.begin_poll();
        schedule.needs_refill(pressure, count)
    };
    schedule.show([a, b]);
    schedule.submitted(a);
    assert!(!schedule.request(b, cached, None));
    assert!(!poll(&mut schedule, cached));
    assert!(!poll(&mut schedule, cached));
    assert!(schedule.finish(a));
    assert!(poll(&mut schedule, cached));
    assert!(!poll(&mut schedule, cached));

    // A genuinely full cache must not spin, and a different frame must
    // not inherit a blocked row that is no longer visible.
    assert!(!schedule.request(b, MAX_IMAGES, None));
    assert!(!poll(&mut schedule, MAX_IMAGES));
    schedule.show([a]);
    assert!(!poll(&mut schedule, cached));
    schedule.submitted(a);
    assert!(!schedule.request(a, cached, None));
    assert!(!schedule.request(b, cached, None));
    assert!(schedule.finish(a));
    assert!(!poll(&mut schedule, cached));
}

#[test]
fn only_due_visible_versions_retry_and_a_hidden_deadline_can_be_rearmed() {
    let mut schedule = Schedule::default();
    let start = Instant::now();
    let first = start + Duration::from_millis(300);
    let last = first + Duration::from_secs(2);
    let key = (0, 48);
    let other = (0, 72);
    let retry = schedule.missed(start, None);
    let entries = [(key, retry), (other, retry)];
    assert_eq!(schedule.next_retry(), Some(first));
    schedule.show([key]);
    let early = std::iter::from_fn(|| panic!("early cache scan"));
    assert!(
        schedule
            .retries(first - Duration::from_millis(1), early)
            .is_empty()
    );
    assert_eq!(schedule.retries(first, entries.into_iter()), [key]);
    schedule.submitted(key);
    assert!(!schedule.request(key, 2, Some(retry)));
    assert_eq!(schedule.next_retry(), None);
    assert!(schedule.finish(key));
    let second = schedule.missed(first, Some(retry));
    assert_eq!(schedule.next_retry(), Some(last));
    schedule.show([key, other]);
    assert!(!schedule.request(other, 2, Some(retry)));
    assert_eq!(schedule.next_retry(), Some(first));
    let entries = [(key, second), (other, retry)];
    assert_eq!(schedule.retries(first, entries.into_iter()), [other]);
    schedule.submitted(other);
    assert_eq!(schedule.next_retry(), Some(last));
    assert_eq!(schedule.retries(last, entries.into_iter()), [key]);
    assert_eq!(schedule.missed(last, Some(second)), Reload::Idle);
    assert_eq!(schedule.next_retry(), None);
}

#[test]
fn retries_take_only_freed_slots_and_keep_the_earliest_unsent_deadline() {
    let mut schedule = Schedule::default();
    let due = Instant::now();
    let retry = schedule.missed(due - Duration::from_millis(300), None);
    let keys = [(0, 72), (1, 72)];
    schedule.show(keys);
    let entries = || keys.into_iter().map(|key| (key, retry));
    for id in 0..MAX_JOBS {
        assert!(schedule.request((id, 48), 2, None));
        schedule.submitted((id, 48));
    }
    assert!(!schedule.request((MAX_JOBS, 48), 2, None));
    assert!(schedule.retries(due, entries()).is_empty());
    let pressure = schedule.begin_poll();
    assert!(schedule.finish((0, 48)));
    assert_eq!(schedule.retries(due, entries()), [keys[0]]);
    schedule.submitted(keys[0]);
    assert!(!schedule.needs_refill(pressure, 2));
    assert_eq!(schedule.next_retry(), Some(due));
    let pressure = schedule.begin_poll();
    assert!(schedule.finish((1, 48)));
    assert!(schedule.finish((2, 48)));
    assert_eq!(schedule.retries(due, entries()), [keys[1]]);
    schedule.submitted(keys[1]);
    assert!(schedule.needs_refill(pressure, 2));
    assert_eq!(schedule.next_retry(), None);
}

#[test]
fn artwork_edits_preserve_unrelated_wakeups_but_relisting_forgets_rows() {
    let mut schedule = Schedule::default();
    let key = (7, 48);
    schedule.show([key]);
    schedule.submitted((2, 72));
    schedule.missed(Instant::now(), None);
    schedule.blocked();
    schedule.invalidate(Invalidation::Artwork);
    assert!(schedule.pending().is_empty());
    assert!(schedule.next_retry().is_some());
    let pressure = schedule.begin_poll();
    assert!(schedule.needs_refill(pressure, 1));
    let pressure = schedule.begin_poll();
    assert!(!schedule.needs_refill(pressure, 1));
    schedule.invalidate(Invalidation::Refresh);
    assert!(schedule.visible().contains(&key));
    assert_eq!(schedule.next_retry(), None);
    schedule.blocked();
    schedule.invalidate(Invalidation::Replace);
    assert!(schedule.visible().is_empty());
    assert!(!schedule.queue_full());
}

#[test]
fn replacing_pixels_spends_only_the_difference_and_prefers_retention_to_fallback() {
    use Placement::*;
    assert_eq!(
        placement(IMAGE_BYTES, Some(8), 8),
        Install { bytes: IMAGE_BYTES }
    );
    assert_eq!(placement(IMAGE_BYTES, Some(8), 12), Keep);
    assert_eq!(placement(IMAGE_BYTES, Some(0), 4), Keep);
    assert_eq!(placement(IMAGE_BYTES, None, 4), Fallback);
    assert_eq!(
        placement(IMAGE_BYTES - 4, None, 4),
        Install { bytes: IMAGE_BYTES }
    );
    assert_eq!(placement(8, Some(8), 4), Install { bytes: 4 });
}

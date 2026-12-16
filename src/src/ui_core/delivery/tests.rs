use super::*;

fn active() -> (Mailbox<u8>, Request) {
    let mut slot = Mailbox::default();
    assert!(slot.sync(Some(Rect::default())));
    let request = slot.request().unwrap();
    (slot, request)
}

fn no_wake() -> bool {
    panic!("unexpected wake")
}

#[test]
fn stale_frame_or_loss_cannot_cross_reauthorization() {
    let (mut slot, old) = active();
    let t = Instant::now();
    slot.publish(old, Some(1), t, || true);
    assert!(!slot.sync(Some(old.bounds)));
    assert!(slot.sync(None));
    assert!(slot.pending.is_none());
    assert!(slot.sync(Some(old.bounds)));
    let new = slot.request().unwrap();
    assert_ne!(old, new);
    assert!(slot.cancelled(old, t));
    slot.publish(old, Some(2), t, no_wake);
    assert!(slot.pending.is_none());
    // The old posted wake can still carry new data, without a second post.
    slot.publish(new, Some(3), t, no_wake);
    slot.publish(old, None, t, no_wake);
    assert_eq!(slot.take(true), Some(Some(3)));
    assert!(slot.sync(None));
    assert!(!slot.painting());
}

#[test]
fn failed_post_and_busy_consumer_retry_without_spinning() {
    let (mut slot, r) = active();
    let t = Instant::now();
    slot.publish(r, Some(1), t, || false);
    assert_eq!(slot.take(true), None);
    slot.retry(t, || true);
    assert_eq!(slot.take(false), None);
    assert_eq!(slot.take(true), None);
    slot.retry(t, || true);
    assert_eq!(slot.take(true), Some(Some(1)));
    slot.publish(r, Some(2), t, no_wake);
    slot.publish(r, Some(3), t, no_wake);
    slot.painted(|| true);
    slot.painted(no_wake);
    assert_eq!(slot.take(true), Some(Some(3)));
}

#[test]
fn motion_can_defer_textures_but_not_loss() {
    let (mut slot, r) = active();
    let t = Instant::now();
    slot.publish(r, Some(1), t, || true);
    assert!(slot.defer());
    slot.publish(r, Some(2), t, no_wake);
    slot.painted(no_wake);
    assert_eq!(slot.take(true), None);
    assert!(slot.resume());
    assert!(!slot.resume());
    assert_eq!(slot.take(true), Some(Some(2)));
    slot.painted(no_wake);
    slot.publish(r, Some(3), t, || true);
    assert!(slot.defer());
    slot.publish(r, None, t, || true);
    assert!(!slot.defer() && !slot.resume());
    assert_eq!(slot.take(true), Some(None));
    slot.painted(no_wake);
    slot.retry(t + STALLED, no_wake);
    assert_eq!(slot.request(), Some(r));
}

#[test]
fn stall_withdraws_once_after_paint_and_ignores_late_results() {
    let (mut slot, r) = active();
    let start = Instant::now();
    assert!(!slot.cancelled(r, start));
    let t = start + STALLED;
    slot.retry(t, no_wake); // discovery has no timeout
    assert_eq!(slot.request(), Some(r));
    slot.publish(r, Some(1), t, || true);
    assert_eq!(slot.take(true), Some(Some(1)));
    slot.publish(r, Some(2), t, no_wake);
    let paused = t + STALLED / 2;
    assert!(!slot.cancelled(r, paused));
    let deadline = paused + STALLED;
    slot.retry(deadline - Duration::from_nanos(1), no_wake);
    assert_eq!(slot.request(), Some(r));
    slot.retry(deadline, no_wake);
    let next = slot.request().unwrap();
    assert_ne!(next, r);
    assert!(slot.painting());
    slot.publish(r, Some(3), deadline, no_wake);
    slot.painted(|| true);
    assert_eq!(slot.take(true), Some(None));
    slot.painted(no_wake);
    slot.retry(deadline + STALLED, no_wake);
    assert_eq!(slot.request(), Some(next));
}

#[test]
fn discovery_delay_is_bounded_and_resets_on_stream_loss() {
    let mut backoff = Backoff::default();
    for seconds in [1, 2, 4, 8, 16, 30, 30] {
        assert_eq!(backoff.delay(false), Duration::from_secs(seconds));
    }
    assert_eq!(backoff.delay(true), Duration::from_secs(1));
    assert_eq!(backoff.delay(false), Duration::from_secs(2));
}

#[test]
fn lost_producer_withdraws_deferred_pixels_but_never_revives_consent() {
    let (mut slot, old) = active();
    let now = Instant::now();
    slot.publish(old, Some(1), now, || true);
    assert!(slot.defer());
    slot.disconnected(|| true);
    assert!(!slot.resume());
    let new = slot.request().unwrap();
    assert_ne!(new, old);
    slot.publish(old, Some(2), now, no_wake);
    assert_eq!(slot.take(true), Some(None));
    slot.painted(no_wake);
    slot.publish(new, Some(3), now, || true);
    assert_eq!(slot.take(true), Some(Some(3)));
    assert!(slot.sync(None));
    slot.disconnected(no_wake);
    assert!(slot.request().is_none());
}

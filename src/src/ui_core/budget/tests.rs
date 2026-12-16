use super::*;
use crate::{Cadence, delivery::Mailbox};
use std::time::Instant;

fn rect(right: i32, bottom: i32) -> Rect {
    Rect {
        right,
        bottom,
        ..Rect::default()
    }
}

fn tiny() -> Budget {
    let cache = Cache {
        entries: 2,
        bytes: 16,
    };
    Budget::reserve(
        80,
        Limits {
            images: cache,
            image_jobs: 1,
            labels: cache,
            glyphs: cache,
            foreground_bytes: 16,
            wallpaper_bytes: 16,
            animation_max_hz: 90,
            capture_min_interval: Duration::from_millis(100),
        },
    )
    .unwrap()
}

#[test]
fn reservations_compete_for_the_same_ceiling_before_admission() {
    let mut limits = *DESKTOP.limits();
    assert_eq!((limits.image_jobs, limits.images.entries), (256, 8192));
    assert_eq!((limits.labels.entries, limits.glyphs.entries), (8192, 4096));
    assert_eq!(
        [
            limits.images.bytes,
            limits.labels.bytes,
            limits.glyphs.bytes,
            limits.foreground_bytes,
            limits.wallpaper_bytes
        ],
        [64, 32, 12, 8, 8].map(|n| n * MIB)
    );
    let ceiling = 124 * MIB;
    assert!(Budget::reserve(ceiling - 1, limits).is_none());
    limits.labels.bytes += 4;
    assert!(Budget::reserve(ceiling, limits).is_none());
    limits.images.bytes -= 4;
    assert!(Budget::reserve(ceiling, limits).is_some());
    limits.images.bytes = usize::MAX;
    assert!(Budget::reserve(usize::MAX, limits).is_none());
    let limits = *tiny().limits();
    for capture_min_interval in [Duration::ZERO, Duration::MAX] {
        assert!(
            Budget::reserve(
                80,
                Limits {
                    capture_min_interval,
                    ..limits
                }
            )
            .is_none()
        );
    }
    for image_jobs in [0, 3, usize::MAX] {
        assert!(
            Budget::reserve(
                80,
                Limits {
                    image_jobs,
                    ..limits
                }
            )
            .is_none()
        );
    }
    for animation_max_hz in [0, 23, 481, u32::MAX] {
        assert!(
            Budget::reserve(
                80,
                Limits {
                    animation_max_hz,
                    ..limits
                }
            )
            .is_none()
        );
    }
}

#[test]
fn a_full_bank_does_not_borrow_the_next_banks_share() {
    let policy = tiny();
    let limits = policy.limits();
    assert_eq!(limits.images.replacing(16, 4, 4), Some(16));
    assert_eq!(limits.images.replacing(16, 4, 5), None);
    for bank in [limits.labels, limits.glyphs] {
        let admit = |used, entries, pixels| {
            bank.insert_mask(used, entries, pixels)
                .map(|slot| (slot.clear, slot.bytes))
        };
        assert_eq!(admit(8, 1, 2), Some((false, 16)));
        assert_eq!(admit(8, 2, 1), Some((true, 4)));
        assert_eq!(admit(12, 1, 2), Some((true, 8)));
        assert_eq!(admit(8, 1, 5), None);
        assert_eq!(admit(8, 1, usize::MAX), None);
    }
    assert_eq!(policy.retain_foreground(2, rect(2, 1)), Some(4));
    assert_eq!(policy.retain_foreground(4, rect(1, 1)), None);
    assert_eq!(policy.retain_foreground(usize::MAX, rect(1, 1)), None);
    assert_eq!(policy.capture_grid(rect(23, 17)), Some((2, 2)));
    assert_eq!(policy.capture_grid(rect(24, 17)), None);
    assert!(policy.accepts_plane(16, 16, 4, 1));
    assert!(!policy.accepts_plane(16, 16, 4, 2));
}

#[test]
fn crop_capture_and_texture_guards_reject_invalid_and_overflowing_extents() {
    let overflow = Rect {
        left: i32::MIN,
        ..rect(i32::MAX, 8)
    };
    assert_eq!(DESKTOP.capture_grid(rect(32768, 4096)), Some((4096, 512)));
    for bounds in [
        rect(7, 8),
        rect(32768, 4097),
        rect(32769, 8),
        rect(-8, 8),
        overflow,
    ] {
        assert_eq!(DESKTOP.capture_grid(bounds), None);
    }
    assert_eq!(DESKTOP.retain_foreground(0, overflow), None);
    assert!(!DESKTOP.accepts_plane(8192, 8192, usize::MAX, usize::MAX));
    assert!(!DESKTOP.accepts_plane(8192, 8192, 4096, 513));
    assert!(!DESKTOP.accepts_plane(8192, 8192, 4097, 1));
}

#[test]
fn motion_gets_the_next_turn_without_queuing_background_wakes() {
    let at = Instant::now();
    assert_eq!(
        [0, 2, 144, 600].map(|hz| DESKTOP.animation_hz(hz)),
        [60, 24, 144, 480]
    );
    let policy = tiny();
    let motion = Cadence::next(None, at, || policy.animation_hz(144));
    assert_eq!(motion.period, Duration::from_secs_f64(1. / 90.));
    assert_eq!(
        policy.capture_interval(Duration::ZERO, true),
        Duration::from_millis(100)
    );
    assert_eq!(policy.capture_interval(Duration::MAX, true), IDLE);
    let mut inbox = Mailbox::default();
    inbox.sync(Some(rect(16, 16)));
    let request = inbox.request().unwrap();
    inbox.publish(request, Some(0), at, || true);
    assert!(!admit_wallpaper(true, || inbox.defer()));
    for i in 1..=30 {
        inbox.publish(request, Some(i), at, || panic!("extra wake"));
    }
    assert!(inbox.resume());
    assert_eq!(inbox.take(true), Some(Some(30)));
    inbox.painted(|| panic!("empty mailbox"));
    inbox.publish(request, Some(31), motion.due, || true);
    assert!(!admit_wallpaper(true, || inbox.defer()));
    inbox.publish(request, None, motion.due, || true);
    assert!(admit_wallpaper(true, || inbox.defer()));
    assert_eq!(inbox.take(true), Some(None));
    assert!(!inbox.resume());
    assert!(admit_wallpaper(false, || panic!("idle lock")));
    assert_eq!(capture_rest(Duration::from_millis(2), ACTIVE), ACTIVE);
    assert_eq!(capture_rest(ACTIVE * 4, Duration::ZERO), ACTIVE * 2);
}

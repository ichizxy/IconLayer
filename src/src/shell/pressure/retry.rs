//! Drive the real cache with a controllable image STA and monotonic clock.
use super::*;
use std::time::Duration;

fn job(requests: &Requests) -> (u64, Key) {
    let (epoch, Request::Image(key, _)) = requests.try_recv().unwrap() else {
        panic!("expected an ordinary image request")
    };
    (epoch, key)
}

fn fail(requests: &Requests, replies: &Replies, expected: Key) {
    let (epoch, key) = job(requests);
    assert_eq!(key, expected);
    let missing = Loaded {
        key,
        image: None,
        badge: Default::default(),
        kind: Kind::Fallback,
    };
    replies.send((epoch, Reply::Image(missing))).unwrap();
}

#[test]
fn a_relisted_miss_retries_at_its_original_deadline_on_the_new_row_only() {
    let (mut images, requests, replies) = cache(1);
    let now = Instant::now();
    images.get(0, 48);
    fail(&requests, &replies, (0, 48));
    assert!(images.poll_at(now));
    let old = images.sources[0].clone();
    images.replace(
        vec![Bound::item("added".into(), None), old],
        &[None, Some(0)],
    );
    assert_eq!(images.kind(0, 48), None);
    assert_eq!(images.kind(1, 48), Some(Kind::Fallback));
    images.schedule.show([(1, 48)]);
    images.get(1, 48);
    assert!(!images.poll_at(now + Duration::from_millis(299)));
    assert!(requests.try_recv().is_err());
    assert!(!images.poll_at(now + Duration::from_millis(300)));
    assert_eq!(job(&requests).1, (1, 48));
    assert!(requests.try_recv().is_err());
}

#[test]
fn failed_refresh_batch_releases_capacity_even_without_a_pixel_change() {
    let (mut images, requests, replies) = cache(MAX_JOBS + 1);
    for id in 0..MAX_JOBS {
        images.get(id, 48);
        let (epoch, key) = job(&requests);
        replies.send((epoch, reply(key))).unwrap();
    }
    assert!(images.poll());
    let serial = images.serial;
    images.refresh(None);
    for id in 0..=MAX_JOBS {
        images.get(id, 48);
    }
    for id in 0..MAX_JOBS {
        fail(&requests, &replies, (id, 48));
    }
    assert!(requests.try_recv().is_err());
    assert!(images.poll());
    assert_eq!(images.serial, serial);
    assert_eq!(images.bytes, MAX_JOBS * 4);
    assert_eq!(images.schedule.next_retry(), None);
    assert!(!images.poll());
    for id in 0..=MAX_JOBS {
        images.get(id, 48);
    }
    assert_eq!(job(&requests).1, (MAX_JOBS, 48));
    assert!(requests.try_recv().is_err());
}

#[test]
fn a_failed_refresh_releases_the_last_cache_slot_for_the_next_visible_row() -> AppResult<()> {
    use desktop_core::image_schedule::MAX_IMAGES;

    let desktop = Desktop::new(vec![Screen {
        id: "cache".into(),
        work: Rect {
            right: 320,
            bottom: 240,
            ..Default::default()
        },
        physical_dpi: 96,
        dpi: 96,
        line_px: 16,
        labels: vec![vec!["A".into()], vec!["B".into()]],
        checkboxes: false,
    }])?;
    let frames = [desktop.icon_frame(0), desktop.icon_frame(1)];
    let px = frames[0].image_size;
    let (mut images, requests, replies) = cache(MAX_IMAGES);
    // Warm every slot except B. A already has good pixels to retain.
    for id in (0..MAX_IMAGES).filter(|&id| id != 1) {
        images.get(id, px);
        let (epoch, key) = job(&requests);
        replies.send((epoch, reply(key))).unwrap();
        if images.schedule.pending().len() == MAX_JOBS {
            assert!(images.poll());
        }
    }
    images.poll();
    assert_eq!(images.ready.len(), MAX_IMAGES - 1);
    let serial = images.serial(0, px);
    images.refresh(None);
    images.prepare(&frames);
    fail(&requests, &replies, (0, px));
    assert!(requests.try_recv().is_err());
    assert!(
        images.poll(),
        "B needs a refill after A retained its old pixels"
    );
    assert_eq!(images.serial(0, px), serial);
    assert_eq!(images.schedule.next_retry(), None);
    assert!(!images.poll());
    images.prepare(&frames);
    let (epoch, key) = job(&requests);
    assert_eq!(key, (1, px));
    replies.send((epoch, reply(key))).unwrap();
    assert!(images.poll());
    assert_eq!(images.kind(1, px), Some(Kind::Icon));
    assert_eq!(images.ready.len(), MAX_IMAGES);
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[test]
fn visible_first_miss_recovers_on_the_timer_and_repaints_new_pixels() -> AppResult<()> {
    let work = Rect {
        right: 320,
        bottom: 240,
        ..Default::default()
    };
    let desktop = Desktop::new(vec![Screen {
        id: "retry".into(),
        work,
        physical_dpi: 96,
        dpi: 96,
        line_px: 16,
        labels: vec![vec!["item".into()]],
        checkboxes: false,
    }])?;
    let mut canvas = Canvas::new(work, Background::Transparent)?;
    let frame = desktop.icon_frame(0);
    let key = (0, frame.image_size);
    let icon = frame.icon;
    let center =
        ((icon.top + icon.bottom) / 2 * canvas.dib.w + (icon.left + icon.right) / 2) as usize;
    let (mut images, requests, replies) = cache(1);
    let start = Instant::now();
    canvas.draw(&desktop, &mut images, false)?;
    fail(&requests, &replies, key);
    assert!(images.poll_at(start));
    for ms in [0, 60, 120, 299] {
        canvas.draw(&desktop, &mut images, false)?;
        assert_eq!(canvas.dib.pixels()[center], images.fallback.data[0]);
        assert!(!images.poll_at(start + Duration::from_millis(ms)));
        assert!(requests.try_recv().is_err());
    }
    let due = start + Duration::from_millis(300);
    assert!(!images.poll_at(due));
    let (epoch, retried) = job(&requests);
    assert_eq!(retried, key);
    assert!(!images.poll_at(due + Duration::from_secs(1)));
    assert!(requests.try_recv().is_err());
    replies.send((epoch, reply(key))).unwrap();
    assert!(images.poll_at(due + Duration::from_secs(1)));
    canvas.draw(&desktop, &mut images, false)?;
    assert_eq!(canvas.dib.pixels()[center], 0xffb32b68);
    assert_eq!(images.bytes, 4);
    assert!(!images.poll_at(due + Duration::from_secs(60)));
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[test]
fn hidden_miss_waits_and_permanent_failure_stops_until_refresh() {
    let (mut images, requests, replies) = cache(1);
    let key = (0, 48);
    let now = Instant::now();
    images.schedule.show([key]);
    images.get(0, 48);
    fail(&requests, &replies, key);
    images.poll_at(now);
    let serial = images.serial(0, 48);
    images.prepare(&[]);
    let later = now + Duration::from_secs(10);
    assert!(!images.poll_at(later));
    assert!(requests.try_recv().is_err());
    assert!(images.schedule.next_retry().is_none());
    images.schedule.show([key]);
    images.get(0, 48);
    assert!(!images.poll_at(later));
    fail(&requests, &replies, key);
    assert!(!images.poll_at(later));
    assert!(!images.poll_at(later + Duration::from_millis(1999)));
    assert!(requests.try_recv().is_err());
    let last = later + Duration::from_secs(2);
    assert!(!images.poll_at(last));
    fail(&requests, &replies, key);
    for seconds in [0, 1, 10, 3600] {
        assert!(!images.poll_at(last + Duration::from_secs(seconds)));
        images.get(0, 48);
        assert_eq!(images.serial(0, 48), serial);
        assert!(requests.try_recv().is_err());
        assert!(images.schedule.next_retry().is_none());
    }
    images.refresh(None);
    images.get(0, 48);
    let (epoch, requested) = job(&requests);
    assert_eq!(requested, key);
    replies.send((epoch, reply(key))).unwrap();
    assert!(images.poll_at(last + Duration::from_secs(3600)));
    assert_eq!(images.kind(0, 48), Some(Kind::Icon));
}

#[test]
fn retries_share_the_queue_limit_and_cannot_fill_a_new_file_version() -> AppResult<()> {
    let (mut images, requests, replies) = cache(MAX_JOBS + 1);
    let file = crate::fixture::fresh_dir("image-retry")?.join("item");
    std::fs::write(&file, b"first").map_err(|e| e.to_string())?;
    images.sources[0] = Bound::capture(&file)?;
    let key = (0, 48);
    images.schedule.show([key]);
    images.get(0, 48);
    fail(&requests, &replies, key);
    let now = Instant::now();
    images.poll_at(now);
    for id in 1..=MAX_JOBS {
        images.get(id, 48);
    }
    let due = now + Duration::from_secs(1);
    assert!(!images.poll_at(due));
    assert_eq!(images.schedule.pending().len(), MAX_JOBS);
    assert!(!images.schedule.pending().contains(&key));
    let (epoch, other) = job(&requests);
    replies.send((epoch, reply(other))).unwrap();
    images.poll_at(due);
    assert_eq!(images.schedule.pending().len(), MAX_JOBS);
    for id in 2..=MAX_JOBS {
        assert_eq!(job(&requests).1, (id, 48));
    }
    let (old, retry) = job(&requests);
    assert_eq!(retry, key);
    std::fs::write(&file, b"second version").map_err(|e| e.to_string())?;
    images.replace(vec![Bound::capture(&file)?], &[Some(0)]);
    assert_eq!(images.kind(0, 48), None);
    images.get(0, 48);
    let (new, fresh) = job(&requests);
    assert_ne!(old, new);
    replies.send((old, reply(retry))).unwrap();
    assert!(!images.poll_at(due));
    assert!(images.schedule.pending().contains(&fresh));
    assert_eq!(images.bytes, 0);
    replies.send((new, reply(fresh))).unwrap();
    assert!(images.poll_at(due));
    assert_eq!(images.bytes, 4);
    Ok(())
}

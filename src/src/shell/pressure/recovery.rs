//! Real STA lifecycle, synthetic reads. No item reaches a Shell provider.
use super::*;
use crate::check::menus::process::private_test;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_secs(1);

fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + LIMIT;
    while !ready() {
        assert!(Instant::now() < end);
        thread::yield_now();
    }
}

#[test]
fn lost_sta_releases_pending_keys_and_only_current_pixels_reset_backoff() -> AppResult<()> {
    private_test(|| {
        let (mut images, _, _) = cache(2);
        let (provide, reads) = mpsc::channel::<Option<u32>>();
        let (seen, starts) = mpsc::channel();
        images.start_images(move |request| {
            let Request::Image(key, _) = request else {
                unreachable!()
            };
            seen.send((key, thread::current().id())).unwrap();
            let color = reads
                .recv_timeout(LIMIT)
                .unwrap()
                .unwrap_or_else(|| std::panic::resume_unwind(Box::new("injected STA failure")));
            Reply::Image(Loaded {
                key,
                image: Some(image(color)),
                badge: Default::default(),
                kind: Kind::Icon,
            })
        })?;
        let read = |images: &mut Images, id| {
            images.get(id, 48);
            let (key, worker) = starts.recv_timeout(LIMIT).unwrap();
            assert_eq!(key, (id, 48));
            worker
        };
        let crash = |images: &Images| {
            provide.send(None).unwrap();
            until(|| images.worker.as_ref().unwrap().is_finished());
        };
        let first = read(&mut images, 0);
        provide.send(Some(1)).unwrap();
        until(|| images.poll());
        images.refresh(None);
        assert_eq!(read(&mut images, 0), first);
        images.get(1, 48); // lost in the dead worker's queue
        crash(&images);
        let now = Instant::now();
        assert!(!images.poll_at(now));
        assert!(images.tx.is_none() && images.schedule.pending().is_empty());
        assert_eq!(images.get(0, 48).data[0], 1);
        let fallback = images.fallback.data[0];
        assert_eq!(images.get(1, 48).data[0], fallback);
        assert!(!images.poll_at(now + TICK / 2));
        images.refresh(Some(false));
        assert!(!images.thumbnails.load(Ordering::Acquire));
        assert!(images.poll_at(now + TICK));
        assert_ne!(read(&mut images, 0), first);
        crash(&images);
        assert!(!images.poll_at(now + TICK));
        assert!(!images.poll_at(now + TICK * 2));
        assert!(images.poll_at(now + TICK * 3));
        read(&mut images, 0);
        images.refresh(None);
        images.get(0, 48);
        provide.send(Some(2)).unwrap();
        starts.recv_timeout(LIMIT).unwrap();
        assert!(!images.poll());
        assert!(images.schedule.pending().contains(&(0, 48)));
        assert_eq!(images.get(0, 48).data[0], 1);
        crash(&images);
        assert!(!images.poll_at(now + TICK * 3));
        assert!(!images.poll_at(now + TICK * 6));
        assert!(images.poll_at(now + TICK * 7));
        read(&mut images, 0);
        provide.send(Some(3)).unwrap();
        until(|| images.poll());
        assert_eq!(images.get(0, 48).data[0], 3);

        read(&mut images, 1);
        provide.send(Some(4)).unwrap();
        images.get(1, 72);
        assert_eq!(starts.recv_timeout(LIMIT).unwrap().0, (1, 72));
        // The first reply is queued, but a failed send discovers the
        // dead worker before the UI has polled it.
        crash(&images);
        images.get(1, 96);
        assert!(images.schedule.pending().is_empty());
        assert!(matches!(
            images.rx.try_recv(),
            Err(TryRecvError::Disconnected)
        ));
        assert!(images.poll_at(Instant::now() + TICK));
        finish_images(images.stop().unwrap())?;
        assert!(!images.poll_at(now + LIMIT * 10));
        assert!(images.worker.is_none() && images.tx.is_none());
        Ok(())
    })
}

#[test]
fn invalid_replies_before_a_crash_do_not_short_circuit_the_restart_delay() -> AppResult<()> {
    enum Read {
        State(Option<bool>),
        Missing,
        Crash,
    }
    private_test(|| {
        let (mut images, _, _) = cache(2);
        images.sources[0] = Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None);
        let (send, reads) = mpsc::channel();
        images.start_images(move |request| {
            match (request, reads.recv_timeout(LIMIT).unwrap()) {
                (Request::BinState, Read::State(value)) => Reply::BinState(value),
                (Request::Image(key, _), Read::Missing) => Reply::Image(Loaded {
                    key,
                    image: None,
                    badge: Default::default(),
                    kind: Kind::Fallback,
                }),
                (_, Read::Crash) => std::panic::resume_unwind(Box::new("injected read failure")),
                _ => unreachable!(),
            }
        })?;
        let now = Instant::now();
        let crash = |images: &mut Images, at| {
            send.send(Read::Crash).unwrap();
            until(|| images.worker.as_ref().unwrap().is_finished());
            images.poll_at(at);
            assert!(images.tx.is_none());
        };
        images.watch_bin(false);
        crash(&mut images, now);
        assert!(images.poll_at(now + TICK));
        // The automatic occupancy query failed, then an image read crashed.
        send.send(Read::State(None)).unwrap();
        images.get(1, 48);
        crash(&mut images, now + TICK);
        assert!(!images.poll_at(now + TICK * 2));
        let second = now + TICK * 3;
        assert!(images.poll_at(second));
        // F5 supersedes a positive answer. Neither it, its failed replacement
        // nor a missing image should count as a successful observation.
        images.rescan_bin(true);
        send.send(Read::State(Some(true))).unwrap();
        send.send(Read::State(None)).unwrap();
        until(|| {
            images.poll_at(second);
            !images.bin.as_ref().unwrap().pending
        });
        assert_eq!(images.bin.as_ref().unwrap().occupied, None);
        images.get(1, 48);
        send.send(Read::Missing).unwrap();
        images.get(1, 72);
        crash(&mut images, second);
        assert_eq!(images.kind(1, 48), Some(Kind::Fallback));
        assert!(!images.poll_at(now + TICK * 6));
        let third = now + TICK * 7;
        assert!(images.poll_at(third));
        send.send(Read::State(Some(false))).unwrap();
        images.get(1, 96);
        crash(&mut images, third);
        assert_eq!(images.bin.as_ref().unwrap().occupied, Some(false));
        send.send(Read::State(Some(false))).unwrap();
        assert!(images.poll_at(third + TICK));
        finish_images(images.stop().unwrap())
    })
}

#[test]
fn occupancy_recovers_with_the_original_non_sync_policy_and_stop_cancels_retry() -> AppResult<()> {
    private_test(|| {
        let (send, state) = mpsc::channel::<Option<bool>>();
        let bin = Bound::item(format!("::{{{CLSID_RecycleBin:?}}}").into(), None);
        let mut images = Images::with_previews(
            vec![bin],
            |_| unreachable!(),
            move || match state.recv_timeout(LIMIT).unwrap() {
                Some(full) => Some(full),
                None => std::panic::resume_unwind(Box::new("injected occupancy failure")),
            },
        )?;
        send.send(None).unwrap();
        images.watch_bin(false);
        images.get(0, 48);
        until(|| images.worker.as_ref().unwrap().is_finished());
        let now = Instant::now();
        assert!(!images.poll_at(now));
        assert!(!images.bin.as_ref().unwrap().pending);
        send.send(Some(true)).unwrap();
        assert!(images.poll_at(now + TICK));
        until(|| {
            images.poll();
            images.bin.as_ref().unwrap().occupied == Some(true)
        });
        send.send(None).unwrap();
        images.rescan_bin(true);
        until(|| images.worker.as_ref().unwrap().is_finished());
        images.poll();
        let stopped = images.stop().unwrap();
        assert_eq!(finish_images(stopped).unwrap_err(), "图像线程异常退出");
        images.poll_at(now + LIMIT * 10);
        assert!(images.tx.is_none() && images.worker.is_none());
        Ok(())
    })
}

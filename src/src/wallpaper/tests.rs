use super::*;
use crate::{AppResult, check};
use std::sync::mpsc::{channel, sync_channel};

const LIMIT: Duration = Duration::from_secs(3);

#[test]
fn blocked_stream_cannot_hold_close_or_revive_retired_requests() -> AppResult<()> {
    use windows::{Win32::UI::WindowsAndMessaging::*, core::w};

    check::menus::process::private_test(|| {
        let b = Rect {
            left: -36,
            top: 0,
            right: 29,
            bottom: 67,
        };
        assert!(!matches(
            b,
            RECT {
                left: -35,
                top: 0,
                right: 30,
                bottom: 67
            }
        ));
        let (tx, rx) = channel();
        let (release, wait) = channel();
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }
        .map_err(crate::shell::error)?;
        let feed = Feed::new(hwnd);
        assert!(!feed.sync(None));
        assert!(!feed.active());
        feed.configure(Some(b), move |link, request| {
            tx.send((request, thread::current().id())).unwrap();
            wait.recv_timeout(LIMIT).unwrap();
            assert!(link.cancelled(request));
            link.publish(request, None);
            false
        });
        let (old, worker) = rx.recv_timeout(LIMIT).unwrap();
        let pop = || unsafe {
            PeekMessageW(&mut MSG::default(), Some(hwnd), READY, READY, PM_REMOVE).as_bool()
        };
        let link = &feed.0;
        let frame = Arc::new(Wallpaper::new(b, 8, 8, vec![0xff263651; 64]).unwrap());
        link.publish(old, Some(frame.clone()));
        assert!(pop() && feed.take(true).unwrap().is_some());
        feed.painted();
        // A motion frame gets the next paint. During that frame only the
        // newest offered texture survives and the worker cannot post again.
        let next = Arc::new(Wallpaper::new(b, 8, 8, vec![0xff723819; 64]).unwrap());
        link.publish(old, Some(frame.clone()));
        assert!(pop() && feed.defer());
        link.publish(old, Some(next.clone()));
        feed.painted();
        assert!(!pop() && feed.resume() && !feed.resume());
        assert!(Arc::ptr_eq(&feed.take(true).unwrap().unwrap(), &next));
        feed.painted();
        // A withdrawn source preempts the deferral, even without a paint.
        link.publish(old, Some(frame.clone()));
        assert!(pop() && feed.defer());
        link.publish(old, None);
        assert!(pop() && !feed.defer() && !feed.resume());
        assert!(feed.take(true).unwrap().is_none());
        feed.painted();
        // No new frame, but a healthy paused producer keeps checking in.
        link.slot.lock().unwrap().heartbeat = Some(Instant::now() - STALLED);
        assert!(!link.cancelled(old));
        feed.retry();
        assert!(!pop());
        // A print hangs with a queued frame. The same wake now carries
        // only the withdrawal, never the retired image or a late result.
        link.publish(old, Some(frame.clone()));
        let deadline = link.slot.lock().unwrap().heartbeat.unwrap() + STALLED;
        feed.retry_at(deadline - Duration::from_millis(1));
        assert_eq!(
            link.slot.lock().unwrap().request.unwrap().generation,
            old.generation
        );
        feed.retry_at(deadline);
        assert!(link.cancelled(old));
        link.publish(old, Some(frame));
        assert!(pop() && feed.take(true).unwrap().is_none());
        feed.painted();
        feed.retry_at(deadline + STALLED);
        assert!(!pop());
        assert!(feed.active());
        let current = link.slot.lock().unwrap().request.unwrap();
        link.publish(current, Some(next.clone()));
        assert!(pop() && feed.defer());
        for _ in 0..40 {
            assert!(feed.sync(None));
            assert!(!feed.resume() && !pop());
            assert!(feed.configure(Some(b), |_, _| unreachable!()));
        }
        assert!(rx.try_recv().is_err());
        release.send(()).unwrap();
        let (new, resumed) = rx.recv_timeout(LIMIT).unwrap();
        assert_eq!(worker, resumed);
        assert_ne!(old.generation, new.generation);
        // Even if the viewport is identical, a late image from before
        // revocation must not be delivered under the new authorization.
        link.publish(current, Some(next));
        assert!(!pop());
        assert!(feed.0.slot.lock().unwrap().pending.is_none());
        let link = feed.0.clone();
        drop(feed);
        assert!(link.cancelled(new));
        release.send(()).unwrap();
        let end = std::time::Instant::now() + LIMIT;
        while link.slot.lock().unwrap().worker.is_some() {
            assert!(std::time::Instant::now() < end);
            thread::yield_now();
        }
        assert!(link.slot.lock().unwrap().pending.is_none());
        unsafe { DestroyWindow(hwnd) }.map_err(crate::shell::error)?;
        Ok(())
    })
}

impl Feed {
    pub(crate) fn test_painting(&self) -> bool {
        self.0.slot.lock().unwrap().delivery == Delivery::Painting
    }
}

// Private-desktop samples use an independent mailbox, never a device or
// source discovery. Return only after the offered value has been handled.
pub(crate) fn synthetic(hwnd: HWND, bounds: Rect) -> (Feed, impl Fn(usize, usize, Vec<u32>)) {
    let (send, frames) = channel();
    let (done, ack) = sync_channel(0);
    let feed = Feed::new(hwnd);
    feed.configure(Some(bounds), move |link, request| {
        let mut last = None;
        while let Ok(frame) = frames.recv() {
            if link.cancelled(request) {
                return false;
            }
            offer(link, request, &mut last, frame);
            if done.send(()).is_err() {
                return false;
            }
        }
        last.is_some()
    });
    (feed, move |width, height, pixels| {
        send.send(capture::Frame {
            width,
            height,
            pixels,
        })
        .unwrap();
        ack.recv_timeout(LIMIT).unwrap();
    })
}

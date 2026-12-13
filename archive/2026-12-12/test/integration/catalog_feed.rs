use desktop_organizer::{
    application::ports::FileCatalog,
    domain::catalog::{DirectorySnapshot, DirectoryState},
    infrastructure::{catalog::FsCatalog, watch::CatalogFeed},
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(5);

struct BlockedCatalog {
    started: mpsc::Sender<(PathBuf, thread::ThreadId)>,
    release: mpsc::Receiver<()>,
    destroyed: mpsc::Sender<thread::ThreadId>,
}
impl FileCatalog for BlockedCatalog {
    fn scan(&self, root: &Path) -> DirectorySnapshot {
        self.started
            .send((root.to_owned(), thread::current().id()))
            .unwrap();
        // Receiving end is owned by this backend; sender disconnection also
        // releases it if the test unwinds. No real slow disk/network is touched.
        let _ = self.release.recv();
        DirectorySnapshot {
            root: root.to_owned(),
            state: DirectoryState::Ready,
            items: Vec::new(),
        }
    }
}
impl Drop for BlockedCatalog {
    fn drop(&mut self) {
        let _ = self.destroyed.send(thread::current().id());
    }
}

struct Probe {
    started: mpsc::Receiver<(PathBuf, thread::ThreadId)>,
    release: mpsc::Sender<()>,
    destroyed: mpsc::Receiver<thread::ThreadId>,
    notified: mpsc::Receiver<()>,
}
fn start(roots: Vec<PathBuf>) -> (CatalogFeed, Probe) {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (destroyed_tx, destroyed) = mpsc::channel();
    let (notify, notified) = mpsc::channel();
    let feed = CatalogFeed::start_with_catalog(
        roots,
        BlockedCatalog {
            started: started_tx,
            release: release_rx,
            destroyed: destroyed_tx,
        },
        move || {
            let _ = notify.send(());
        },
    )
    .unwrap();
    (
        feed,
        Probe {
            started,
            release,
            destroyed,
            notified,
        },
    )
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop")
}
fn stop(feed: CatalogFeed, probe: &Probe, worker: thread::ThreadId) {
    drop(feed);
    // Release any scan already entered before shutdown. Pending scans must not run.
    let _ = probe.release.send(());
    assert_eq!(probe.destroyed.recv_timeout(TIMEOUT).unwrap(), worker);
    assert!(probe.notified.try_recv().is_err());
}

#[test]
fn shutdown_does_not_wait_for_blocked_scan_or_deliver_late_results() {
    let (feed, probe) = start(vec![root(), root().join("文件夹")]);
    let (_, worker) = probe.started.recv_timeout(TIMEOUT).unwrap();
    for _ in 0..1000 {
        feed.refresh();
    }
    let (finished, receive) = mpsc::channel();
    let dropper = thread::spawn(move || {
        drop(feed);
        let _ = finished.send(());
    });
    let dropped_while_blocked = receive.recv_timeout(Duration::from_secs(1)).is_ok();
    // Always unblock before asserting, so a regression fails rather than hangs.
    let _ = probe.release.send(());
    dropper.join().unwrap();
    assert!(
        dropped_while_blocked,
        "drop waited for the blocked filesystem"
    );
    assert_eq!(probe.destroyed.recv_timeout(TIMEOUT).unwrap(), worker);
    assert!(
        probe.started.try_recv().is_err(),
        "queued scan ran after exit"
    );
    assert!(probe.notified.try_recv().is_err(), "late result reached UI");
}

#[test]
fn replaced_roots_discard_in_flight_results_and_skip_remaining_old_roots() {
    let previous = root();
    let replacement = previous.join("文件夹");
    let (feed, probe) = start(vec![previous.clone(), previous]);
    let (_, worker) = probe.started.recv_timeout(TIMEOUT).unwrap();
    feed.set_roots(vec![replacement.clone()]);
    probe.release.send(()).unwrap();
    let (scanning, _) = probe.started.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(scanning, replacement);
    assert!(feed.take_latest().is_none());
    assert!(probe.notified.try_recv().is_err());
    probe.release.send(()).unwrap();
    probe.notified.recv_timeout(TIMEOUT).unwrap();
    let update = feed.take_latest().unwrap();
    assert_eq!(update.snapshots.len(), 1);
    assert_eq!(update.snapshots[0].root, replacement);
    stop(feed, &probe, worker);
}

#[test]
fn changing_roots_clears_pending_snapshot_even_when_returning_to_original_root() {
    let original = root();
    let (feed, probe) = start(vec![original.clone()]);
    let (_, worker) = probe.started.recv_timeout(TIMEOUT).unwrap();
    probe.release.send(()).unwrap();
    probe.notified.recv_timeout(TIMEOUT).unwrap();
    // Keep the published snapshot unread, then supersede it twice (A -> B -> A).
    feed.set_roots(vec![original.join("文件夹")]);
    feed.set_roots(vec![original]);
    assert!(feed.take_latest().is_none());
    stop(feed, &probe, worker);
}

#[test]
fn captured_snapshot_is_stale_after_a_root_roundtrip_while_ui_defers_delivery() {
    let original = root();
    let (feed, probe) = start(vec![original.clone()]);
    let (_, worker) = probe.started.recv_timeout(TIMEOUT).unwrap();
    probe.release.send(()).unwrap();
    probe.notified.recv_timeout(TIMEOUT).unwrap();
    let captured = feed.take_latest().unwrap();
    assert!(feed.is_current(&captured));
    feed.set_roots(vec![original.join("文件夹")]);
    feed.set_roots(vec![original]);
    assert!(!feed.is_current(&captured));
    stop(feed, &probe, worker);
}

#[test]
fn filesystem_scan_cancellation_never_returns_a_partial_or_empty_success() {
    let root = root();
    let expected = FsCatalog.scan(&root);
    assert!(expected.items.len() >= 2);
    assert!(FsCatalog.scan_cancellable(&root, &|| true).is_none());
    let checks = Cell::new(0);
    assert!(
        FsCatalog
            .scan_cancellable(&root, &|| {
                checks.set(checks.get() + 1);
                checks.get() >= 4
            })
            .is_none()
    );
    assert_eq!(checks.get(), 4);
    let complete = FsCatalog.scan_cancellable(&root, &|| false).unwrap();
    assert_eq!(complete.items.len(), expected.items.len());
    assert_eq!(complete.state, DirectoryState::Ready);
}

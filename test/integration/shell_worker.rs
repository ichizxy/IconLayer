use desktop_organizer::application::{
    AppResult,
    ports::{IconImage, ShellAccess},
    shell_worker::{IconRequest, ShellEvent, ShellWorker},
};
use desktop_organizer::domain::catalog::ItemTarget;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

struct SlowShell {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    calls: Arc<AtomicUsize>,
    destroyed: mpsc::Sender<thread::ThreadId>,
}

#[test]
fn opening_a_selection_admits_all_or_none_when_queue_is_full() {
    struct Recorder(mpsc::Sender<ItemTarget>);
    impl ShellAccess for Recorder {
        fn icon(&mut self, _: &ItemTarget, _: u32) -> AppResult<IconImage> {
            unreachable!()
        }
        fn open(&mut self, target: &ItemTarget) -> AppResult<()> {
            self.0.send(target.clone())?;
            Ok(())
        }
    }
    let (release, wait) = mpsc::channel();
    let (send, received) = mpsc::channel();
    let worker = ShellWorker::start(
        move || {
            wait.recv()?;
            Ok(Box::new(Recorder(send)))
        },
        || {},
    )
    .unwrap();
    let targets: Vec<ItemTarget> = (0..16)
        .map(|i| PathBuf::from(format!("item-{i}")).into())
        .collect();
    let first = worker.open_many(targets[..15].to_vec());
    let rejected = worker.open_many(vec![
        PathBuf::from("must-not-open").into(),
        targets[15].clone(),
    ]);
    let last = worker.open_many(vec![targets[15].clone()]);
    release.send(()).unwrap();
    assert!(first.is_ok() && last.is_ok());
    assert!(rejected.is_err());
    let opened: Vec<_> = (0..16)
        .map(|_| received.recv_timeout(Duration::from_secs(2)).unwrap())
        .collect();
    assert_eq!(opened, targets);
    assert!(received.recv_timeout(Duration::from_millis(50)).is_err());
}

#[test]
fn native_position_queue_is_bounded_nonblocking_and_shutdown_discards_pending_jobs() {
    struct Positioner {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        calls: Arc<AtomicUsize>,
    }
    impl ShellAccess for Positioner {
        fn icon(&mut self, _: &ItemTarget, _: u32) -> AppResult<IconImage> {
            unreachable!()
        }
        fn open(&mut self, _: &ItemTarget) -> AppResult<()> {
            unreachable!()
        }
        fn position_desktop(&mut self, _: &[ItemTarget], point: (i32, i32)) -> AppResult<()> {
            assert_eq!(point, (-1300, 600));
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.started.send(())?;
            self.release.recv()?;
            Ok(())
        }
    }
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (notified, notices) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let worker = ShellWorker::start(
        move || {
            Ok(Box::new(Positioner {
                started: started_tx,
                release: release_rx,
                calls: count,
            }))
        },
        move || {
            let _ = notified.send(());
        },
    )
    .unwrap();
    let targets = vec![ItemTarget::Shell("fixture-native-id".into())];
    worker
        .position_desktop(targets.clone(), (-1300, 600))
        .unwrap();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    let instant = Instant::now();
    for _ in 0..16 {
        worker
            .position_desktop(targets.clone(), (-1300, 600))
            .unwrap();
    }
    assert!(worker.position_desktop(targets, (-1300, 600)).is_err());
    drop(worker);
    assert!(instant.elapsed() < Duration::from_secs(1));
    release.send(()).unwrap();
    assert!(notices.recv_timeout(Duration::from_secs(2)).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
impl ShellAccess for SlowShell {
    fn icon(&mut self, _: &ItemTarget, size: u32) -> AppResult<IconImage> {
        self.started.send(())?;
        self.release.recv()?;
        Ok(IconImage {
            size,
            pixels: vec![0xff112233; (size * size) as usize],
        })
    }
    fn open(&mut self, _: &ItemTarget) -> AppResult<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
impl Drop for SlowShell {
    fn drop(&mut self) {
        let _ = self.destroyed.send(thread::current().id());
    }
}

#[test]
fn namespace_refresh_is_coalesced_and_keeps_system_targets_typed() {
    use desktop_organizer::domain::catalog::{Availability, Item, ItemKind};
    struct Namespace {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        calls: Arc<AtomicUsize>,
    }
    impl ShellAccess for Namespace {
        fn desktop_items(&mut self) -> AppResult<Vec<Item>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.started.send(())?;
            self.release.recv()?;
            Ok(vec![Item {
                target: ItemTarget::Shell("namespace-test".into()),
                name: "系统项目".into(),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            }])
        }
        fn icon(&mut self, target: &ItemTarget, size: u32) -> AppResult<IconImage> {
            assert!(matches!(target, ItemTarget::Shell(_)));
            Ok(IconImage {
                size,
                pixels: vec![0xffabcdef; (size * size) as usize],
            })
        }
        fn open(&mut self, target: &ItemTarget) -> AppResult<()> {
            assert_eq!(target, &ItemTarget::Shell("namespace-test".into()));
            Ok(())
        }
    }
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (notify, changed) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let backend_calls = calls.clone();
    let worker = ShellWorker::start(
        move || {
            Ok(Box::new(Namespace {
                started: started_tx,
                release: release_rx,
                calls: backend_calls,
            }))
        },
        move || {
            let _ = notify.send(());
        },
    )
    .unwrap();
    worker.refresh_desktop();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    for _ in 0..100 {
        worker.refresh_desktop();
    }
    release.send(()).unwrap();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(()).unwrap();
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    let events = worker.drain();
    assert_eq!(events.len(), 2);
    let target = match &events[1] {
        ShellEvent::DesktopItems(Ok(items)) => items[0].target.clone(),
        _ => panic!("expected namespace result"),
    };
    worker.open(target.clone()).unwrap();
    worker.request_icon(IconRequest {
        owner: 1,
        target: target.clone(),
        size: 32,
        generation: 0,
    });
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    let events = worker.drain();
    assert!(events.iter().any(|event| matches!(event, ShellEvent::Opened {target: value, result: Ok(())} if value == &target)));
    assert!(events.iter().any(|event| matches!(event, ShellEvent::Icon {request, result: Ok(_)} if request.target == target)));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn slow_icon_does_not_block_submission_and_explicit_open_has_priority() {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (destroyed_tx, destroyed) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let operation_count = calls.clone();
    let (changed_tx, changed) = mpsc::channel();
    let worker = ShellWorker::start(
        move || {
            Ok(Box::new(SlowShell {
                started: started_tx,
                release: release_rx,
                calls: operation_count,
                destroyed: destroyed_tx,
            }))
        },
        move || {
            let _ = changed_tx.send(());
        },
    )
    .unwrap();
    let request = |name: &str| IconRequest {
        owner: 0,
        target: PathBuf::from(name).into(),
        size: 32,
        generation: 1,
    };
    assert!(worker.request_icon(request("first")));
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    let start = Instant::now();
    assert!(worker.request_icon(request("second")));
    worker.open(PathBuf::from("explicit").into()).unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    release.send(()).unwrap();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "open must run before the second icon"
    );
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    let events = worker.drain();
    assert!(matches!(events.first(), Some(ShellEvent::Icon { .. })));
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ShellEvent::Opened { result: Ok(()), .. }))
    );
    release.send(()).unwrap();
    drop(worker);
    assert_ne!(
        destroyed.recv_timeout(Duration::from_secs(2)).unwrap(),
        thread::current().id()
    );
}

#[test]
fn shutdown_cancels_queued_open_without_waiting_on_slow_extension() {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (destroyed_tx, destroyed) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let operation_count = calls.clone();
    let worker = ShellWorker::start(
        move || {
            Ok(Box::new(SlowShell {
                started: started_tx,
                release: release_rx,
                calls: operation_count,
                destroyed: destroyed_tx,
            }))
        },
        || {},
    )
    .unwrap();
    worker.request_icon(IconRequest {
        owner: 0,
        target: PathBuf::from("slow").into(),
        size: 32,
        generation: 0,
    });
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.open(PathBuf::from("cancel-me").into()).unwrap();
    let start = Instant::now();
    drop(worker);
    assert!(start.elapsed() < Duration::from_secs(1));
    release.send(()).unwrap();
    destroyed.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn cancelling_one_box_preserves_other_boxes_icon_requests() {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let (destroyed_tx, destroyed) = mpsc::channel();
    let (changed_tx, changed) = mpsc::channel();
    let worker = ShellWorker::start(
        move || {
            Ok(Box::new(SlowShell {
                started: started_tx,
                release: release_rx,
                calls: Arc::new(AtomicUsize::new(0)),
                destroyed: destroyed_tx,
            }))
        },
        move || {
            let _ = changed_tx.send(());
        },
    )
    .unwrap();
    let request = |owner, path: &str| IconRequest {
        owner,
        target: PathBuf::from(path).into(),
        size: 32,
        generation: 0,
    };
    worker.request_icon(request(1, "running"));
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.request_icon(request(1, "cancelled"));
    worker.request_icon(request(2, "other-box"));
    worker.discard_pending_icons(1);
    release.send(()).unwrap();
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    release.send(()).unwrap();
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    changed.recv_timeout(Duration::from_secs(2)).unwrap();
    let owners: Vec<_> = worker
        .drain()
        .into_iter()
        .filter_map(|e| match e {
            ShellEvent::Icon { request, .. } => Some((request.owner, request.target)),
            _ => None,
        })
        .collect();
    assert_eq!(
        owners,
        vec![
            (1, ItemTarget::FileSystem(PathBuf::from("running"))),
            (2, ItemTarget::FileSystem(PathBuf::from("other-box")))
        ]
    );
    drop(worker);
    destroyed.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn desktop_layout_is_read_only_explicit_worker_request() {
    struct LayoutShell(Arc<AtomicUsize>);
    impl ShellAccess for LayoutShell {
        fn icon(&mut self, _: &ItemTarget, _: u32) -> AppResult<IconImage> {
            unreachable!()
        }
        fn open(&mut self, _: &ItemTarget) -> AppResult<()> {
            unreachable!()
        }
        fn desktop_layout(
            &mut self,
        ) -> AppResult<Vec<desktop_organizer::domain::desktop_surface::NativeDesktopPosition>>
        {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(vec![
                desktop_organizer::domain::desktop_surface::NativeDesktopPosition {
                    target: ItemTarget::Shell("fixture".into()),
                    x: -300,
                    y: 120,
                },
            ])
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let backend_calls = calls.clone();
    let (notify, receive) = mpsc::channel();
    let worker = ShellWorker::start(
        move || Ok(Box::new(LayoutShell(backend_calls))),
        move || {
            let _ = notify.send(());
        },
    )
    .unwrap();
    worker.request_desktop_layout();
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    let events = worker.drain();
    assert!(
        matches!(events.as_slice(), [ShellEvent::DesktopLayout(Ok(points))] if points.len() == 1 && points[0].x == -300)
    );
    worker.refresh_desktop();
    receive.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(
        worker.drain().as_slice(),
        [ShellEvent::DesktopItems(Ok(_))]
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

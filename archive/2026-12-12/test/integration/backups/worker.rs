use desktop_organizer::{
    application::{
        AppResult,
        backup_worker::{BackupCompletion, BackupRequest, BackupWorker},
        ports::BackupRepository,
    },
    domain::organizer::Config,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};

struct Blocked {
    entered: Sender<()>,
    release: Receiver<()>,
    dropped: Sender<()>,
}
impl BackupRepository for Blocked {
    fn create(&self, _: &Config) -> AppResult<PathBuf> {
        self.entered.send(())?;
        self.release.recv()?;
        Ok(PathBuf::from("owned-backup.json"))
    }
    fn read(&self, _: &Path) -> AppResult<Config> {
        Ok(Config::default())
    }
}
impl Drop for Blocked {
    fn drop(&mut self) {
        let _ = self.dropped.send(());
    }
}
fn blocked() -> (Blocked, Receiver<()>, Sender<()>, Receiver<()>) {
    let (entered, seen) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (dropped, gone) = mpsc::channel();
    (
        Blocked {
            entered,
            release: wait,
            dropped,
        },
        seen,
        release,
        gone,
    )
}

#[test]
fn slow_backup_never_blocks_submission_and_unconsumed_results_cannot_be_overwritten() {
    let (store, entered, release, dropped) = blocked();
    let (notify, ready) = mpsc::channel();
    let worker = BackupWorker::start(store, move || {
        let _ = notify.send(());
    })
    .unwrap();
    worker.submit(BackupRequest::Save(Box::default())).unwrap();
    entered.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(worker.busy());
    assert!(
        worker
            .submit(BackupRequest::Read(PathBuf::from("other")))
            .is_err()
    );
    release.send(()).unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(
        worker
            .submit(BackupRequest::Read(PathBuf::from("other")))
            .is_err()
    );
    assert!(matches!(
        worker.take_result().unwrap().unwrap(),
        BackupCompletion::Saved(_)
    ));
    assert!(!worker.busy());
    worker
        .submit(BackupRequest::Read(PathBuf::from("other")))
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(
        worker.take_result().unwrap().unwrap(),
        BackupCompletion::Loaded { .. }
    ));
    drop(worker);
    dropped.recv_timeout(Duration::from_secs(3)).unwrap();
}

#[test]
fn shutdown_during_slow_backup_discards_late_notification_without_waiting_for_storage() {
    let (store, entered, release, dropped) = blocked();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let worker = BackupWorker::start(store, move || {
        count.fetch_add(1, Ordering::SeqCst);
    })
    .unwrap();
    worker.submit(BackupRequest::Save(Box::default())).unwrap();
    entered.recv_timeout(Duration::from_secs(3)).unwrap();
    let (closed, done) = mpsc::channel();
    std::thread::spawn(move || {
        drop(worker);
        closed.send(()).unwrap();
    });
    done.recv_timeout(Duration::from_secs(3)).unwrap();
    release.send(()).unwrap();
    dropped.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

struct Failed;
impl BackupRepository for Failed {
    fn create(&self, _: &Config) -> AppResult<PathBuf> {
        Err("simulated storage failure".into())
    }
    fn read(&self, _: &Path) -> AppResult<Config> {
        Ok(Config::default())
    }
}
#[test]
fn failed_safety_backup_cannot_produce_a_restore_ready_event() {
    let (notify, ready) = mpsc::channel();
    let worker = BackupWorker::start(Failed, move || {
        let _ = notify.send(());
    })
    .unwrap();
    worker
        .submit(BackupRequest::PrepareRestore {
            incoming: Box::default(),
            expected: Box::default(),
        })
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    let result = worker.take_result().unwrap();
    assert!(matches!(result,Err(error) if error.contains("恢复前备份失败")));
    worker
        .submit(BackupRequest::Read("example.json".into()))
        .unwrap();
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(matches!(
        worker.take_result().unwrap().unwrap(),
        BackupCompletion::Loaded { .. }
    ));
}

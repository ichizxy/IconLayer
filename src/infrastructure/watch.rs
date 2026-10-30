mod dependencies;
mod worker;

use super::catalog::FsCatalog;
use crate::{
    application::{AppResult, ports::FileCatalog},
    domain::catalog::DirectorySnapshot,
};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
};

pub struct CatalogUpdate {
    revision: u64,
    pub snapshots: Vec<DirectorySnapshot>,
    pub watch_errors: Vec<String>,
}

struct State {
    roots: Vec<PathBuf>,
    dependencies: std::collections::BTreeSet<PathBuf>,
    revision: u64,
    stopped: bool,
    latest: Option<CatalogUpdate>,
}

/// Nonrecursive observation with one pending refresh and one latest snapshot.
/// Dropping the feed invalidates delivery without waiting for filesystem calls;
/// the worker owns and releases its scanner/watcher after the current call returns.
pub struct CatalogFeed {
    state: Arc<Mutex<State>>,
    refresh: SyncSender<()>,
    worker: Option<JoinHandle<()>>,
}
impl CatalogFeed {
    /// The notification must be short, nonblocking and must not reenter this feed.
    /// It is serialized with shutdown and root changes so no callback can start
    /// after drop returns. UI callers post a message instead of running UI code.
    pub fn start(roots: Vec<PathBuf>, notify_ui: impl Fn() + Send + 'static) -> AppResult<Self> {
        Self::start_with_catalog(roots, FsCatalog, notify_ui)
    }

    /// Uses the same observation/delivery lifecycle with an injected catalog.
    /// The same nonblocking, non-reentrant notification contract as `start` applies.
    pub fn start_with_catalog(
        roots: Vec<PathBuf>,
        catalog: impl FileCatalog,
        notify_ui: impl Fn() + Send + 'static,
    ) -> AppResult<Self> {
        let state = Arc::new(Mutex::new(State {
            roots,
            dependencies: Default::default(),
            revision: 0,
            stopped: false,
            latest: None,
        }));
        let (refresh, receive) = mpsc::sync_channel(1);
        let worker_state = state.clone();
        let events = refresh.clone();
        let worker = thread::Builder::new()
            .name("directory-catalog".into())
            .spawn(move || worker::run(worker_state, events, receive, catalog, notify_ui))?;
        Ok(Self {
            state,
            refresh,
            worker: Some(worker),
        })
    }
    pub fn take_latest(&self) -> Option<CatalogUpdate> {
        self.state.lock().ok()?.latest.take()
    }
    /// A UI may defer a snapshot during OLE. Root replacement invalidates even
    /// snapshots already taken out of the feed (including A -> B -> A).
    pub fn is_current(&self, update: &CatalogUpdate) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| !state.stopped && state.revision == update.revision)
    }
    pub fn refresh(&self) {
        let _ = self.refresh.try_send(());
    }
    pub fn set_roots(&self, roots: Vec<PathBuf>) {
        if let Ok(mut state) = self.state.lock() {
            if state.roots == roots {
                return;
            }
            state.roots = roots;
            state.dependencies.clear();
            state.revision = state.revision.wrapping_add(1);
            // An already queued notification must not expose a superseded catalog.
            state.latest = None;
        }
        self.refresh();
    }
}
impl Drop for CatalogFeed {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.stopped = true;
            state.latest = None;
        }
        let _ = self.refresh.try_send(());
        if let Some(worker) = self.worker.take() {
            // Never join an outstanding network/driver/filesystem call on the UI
            // thread. All captured data remains owned; no forced thread termination.
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

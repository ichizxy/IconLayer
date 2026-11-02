use super::config::JsonConfig;
use crate::{
    application::{AppResult, ports::ConfigRepository},
    domain::organizer::Config,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
};

struct PersistedConfig {
    revision: u64,
    bytes: Vec<u8>,
}

/// A bounded latest-value mailbox. UI layout updates never wait for disk IO.
pub struct ConfigSaver {
    latest: Arc<Mutex<Option<(u64, Config)>>>,
    outcome: Arc<Mutex<Option<Result<(), String>>>>,
    persisted: Arc<Mutex<Option<PersistedConfig>>>,
    submitted: AtomicU64,
    wake: SyncSender<()>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl ConfigSaver {
    pub fn start(repository: JsonConfig, notify_ui: impl Fn() + Send + 'static) -> AppResult<Self> {
        let latest: Arc<Mutex<Option<(u64, Config)>>> = Arc::new(Mutex::new(None));
        let outcome = Arc::new(Mutex::new(None));
        let persisted = Arc::new(Mutex::new(None));
        let saved = persisted.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let (wake, receive) = mpsc::sync_channel(1);
        let pending = latest.clone();
        let results = outcome.clone();
        let stopping = stop.clone();
        let worker = thread::Builder::new()
            .name("config-writer".into())
            .spawn(move || {
                while receive.recv().is_ok() {
                    let config = pending.lock().ok().and_then(|mut latest| latest.take());
                    if let Some((revision, config)) = config {
                        let result = repository.save(&config).map_err(|error| error.to_string());
                        if let Ok(mut saved) = saved.lock() {
                            *saved = result
                                .is_ok()
                                .then(|| {
                                    serde_json::to_vec(&config)
                                        .ok()
                                        .map(|bytes| PersistedConfig { revision, bytes })
                                })
                                .flatten();
                        }
                        if let Ok(mut outcome) = results.lock() {
                            *outcome = Some(result);
                        }
                        notify_ui();
                    }
                    if stopping.load(Ordering::Acquire) {
                        // A final submit may have arrived while save() was in progress.
                        let final_config = pending.lock().ok().and_then(|mut latest| latest.take());
                        if let Some((revision, config)) = final_config {
                            let result =
                                repository.save(&config).map_err(|error| error.to_string());
                            if let Ok(mut saved) = saved.lock() {
                                *saved = result
                                    .is_ok()
                                    .then(|| {
                                        serde_json::to_vec(&config)
                                            .ok()
                                            .map(|bytes| PersistedConfig { revision, bytes })
                                    })
                                    .flatten();
                            }
                            if let Ok(mut outcome) = results.lock() {
                                *outcome = Some(result);
                            }
                        }
                        break;
                    }
                }
            })?;
        Ok(Self {
            latest,
            outcome,
            persisted,
            submitted: AtomicU64::new(0),
            wake,
            stop,
            worker: Some(worker),
        })
    }
    pub fn submit(&self, config: Config) {
        if let Ok(mut latest) = self.latest.lock() {
            let revision = self.submitted.fetch_add(1, Ordering::AcqRel) + 1;
            *latest = Some((revision, config));
        }
        let _ = self.wake.try_send(());
    }
    /// True only after this exact configuration was successfully persisted.
    /// A queued or failed write cannot authorize desktop takeover.
    pub fn is_saved(&self, config: &Config) -> bool {
        let Ok(bytes) = serde_json::to_vec(config) else {
            return false;
        };
        self.persisted.lock().is_ok_and(|saved| {
            saved.as_ref().is_some_and(|persisted| {
                persisted.revision == self.submitted.load(Ordering::Acquire)
                    && persisted.bytes == bytes
            })
        })
    }
    pub fn take_outcome(&self) -> Option<Result<(), String>> {
        self.outcome.lock().ok()?.take()
    }
    pub fn finish(mut self) -> AppResult<()> {
        self.join();
        if let Some(Err(error)) = self.take_outcome() {
            return Err(error.into());
        }
        Ok(())
    }
    fn join(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.wake.try_send(());
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                if let Ok(mut outcome) = self.outcome.lock() {
                    *outcome = Some(Err("配置工作线程异常退出".into()));
                }
            }
        }
    }
}
impl Drop for ConfigSaver {
    fn drop(&mut self) {
        self.join();
    }
}

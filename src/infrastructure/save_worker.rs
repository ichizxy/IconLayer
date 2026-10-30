use super::config::JsonConfig;
use crate::{
    application::{AppResult, ports::ConfigRepository},
    domain::organizer::Config,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
};

/// A bounded latest-value mailbox. UI layout updates never wait for disk IO.
pub struct ConfigSaver {
    latest: Arc<Mutex<Option<Config>>>,
    outcome: Arc<Mutex<Option<Result<(), String>>>>,
    wake: SyncSender<()>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl ConfigSaver {
    pub fn start(repository: JsonConfig, notify_ui: impl Fn() + Send + 'static) -> AppResult<Self> {
        let latest: Arc<Mutex<Option<Config>>> = Arc::new(Mutex::new(None));
        let outcome = Arc::new(Mutex::new(None));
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
                    if let Some(config) = config {
                        let result = repository.save(&config).map_err(|error| error.to_string());
                        if let Ok(mut outcome) = results.lock() {
                            *outcome = Some(result);
                        }
                        notify_ui();
                    }
                    if stopping.load(Ordering::Acquire) {
                        // A final submit may have arrived while save() was in progress.
                        let final_config = pending.lock().ok().and_then(|mut latest| latest.take());
                        if let Some(config) = final_config {
                            let result =
                                repository.save(&config).map_err(|error| error.to_string());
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
            wake,
            stop,
            worker: Some(worker),
        })
    }
    pub fn submit(&self, config: Config) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(config);
        }
        let _ = self.wake.try_send(());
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

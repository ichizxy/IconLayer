use super::{AppResult, ports::BackupRepository};
use crate::domain::organizer::Config;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
    thread,
};

pub enum BackupRequest {
    Save(Box<Config>),
    Read(PathBuf),
    PrepareRestore {
        incoming: Box<Config>,
        expected: Box<Config>,
    },
}
pub enum BackupCompletion {
    Saved(PathBuf),
    Loaded {
        config: Box<Config>,
        source: PathBuf,
    },
    RestoreReady {
        incoming: Box<Config>,
        expected: Box<Config>,
        safety_backup: PathBuf,
    },
}
struct State {
    stopped: bool,
    busy: bool,
    result: Option<Result<BackupCompletion, String>>,
}

/// One user operation at a time. Slow local/removable storage never blocks the
/// UI, nor can a later request overwrite an unconsumed restore/backup result.
pub struct BackupWorker {
    send: SyncSender<BackupRequest>,
    state: Arc<Mutex<State>>,
}
impl BackupWorker {
    pub fn start(
        repository: impl BackupRepository,
        notify: impl Fn() + Send + 'static,
    ) -> AppResult<Self> {
        let (send, receive) = mpsc::sync_channel(1);
        let state = Arc::new(Mutex::new(State {
            stopped: false,
            busy: false,
            result: None,
        }));
        let shared = state.clone();
        thread::Builder::new()
            .name("local-backups".into())
            .spawn(move || {
                while let Ok(request) = receive.recv() {
                    if shared.lock().map_or(true, |s| s.stopped) {
                        break;
                    }
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        process(&repository, request)
                    }))
                    .unwrap_or_else(|_| Err("备份工作线程异常，当前工作区未恢复".into()));
                    // The notification callback must be nonblocking. Serialize its
                    // final call with Drop so a stopped worker cannot notify the UI.
                    let Ok(mut state) = shared.lock() else {
                        break;
                    };
                    if state.stopped {
                        break;
                    }
                    state.result = Some(result);
                    notify();
                }
            })?;
        Ok(Self { send, state })
    }
    pub fn submit(&self, request: BackupRequest) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "备份状态不可用")?;
        if state.stopped {
            return Err("备份服务已停止".into());
        }
        if state.busy {
            return Err("备份任务尚未结束，请稍后重试".into());
        }
        state.busy = true;
        if self.send.try_send(request).is_err() {
            state.busy = false;
            return Err("备份任务提交失败".into());
        }
        Ok(())
    }
    pub fn take_result(&self) -> Option<Result<BackupCompletion, String>> {
        let mut state = self.state.lock().ok()?;
        let result = state.result.take()?;
        state.busy = false;
        Some(result)
    }
    pub fn busy(&self) -> bool {
        self.state.lock().map_or(true, |s| s.busy)
    }
}
impl Drop for BackupWorker {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.stopped = true;
            state.result = None;
        }
        // Detach a currently blocked OS call. It owns its repository and releases
        // resources on return; queued work is rejected and late results discarded.
    }
}
fn process(
    repository: &impl BackupRepository,
    request: BackupRequest,
) -> Result<BackupCompletion, String> {
    match request {
        BackupRequest::Save(config) => repository
            .create(&config)
            .map(BackupCompletion::Saved)
            .map_err(|e| e.to_string()),
        BackupRequest::Read(source) => repository
            .read(&source)
            .map(|config| BackupCompletion::Loaded {
                config: Box::new(config),
                source,
            })
            .map_err(|e| e.to_string()),
        BackupRequest::PrepareRestore { incoming, expected } => {
            incoming.validate()?;
            let safety_backup = repository
                .create(&expected)
                .map_err(|e| format!("恢复前备份失败，已取消恢复：{e}"))?;
            Ok(BackupCompletion::RestoreReady {
                incoming,
                expected,
                safety_backup,
            })
        }
    }
}

use super::{
    AppResult,
    ports::{IconImage, ShellAccess},
};
use crate::domain::catalog::{Item, ItemTarget};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct IconRequest {
    pub owner: u64,
    pub target: ItemTarget,
    pub size: u32,
    pub generation: u64,
}
pub enum ShellEvent {
    Renamed {
        target: ItemTarget,
        result: Result<ItemTarget, String>,
    },
    Icon {
        request: IconRequest,
        result: Result<IconImage, String>,
    },
    Opened {
        target: ItemTarget,
        result: Result<(), String>,
    },
    Failed(String),
    DesktopItems(Result<Vec<Item>, String>),
    DesktopPositioned(Result<(), String>),
    DesktopLayout(Result<Vec<crate::domain::desktop_surface::NativeDesktopPosition>, String>),
}
#[derive(Default)]
struct Pending {
    renames: VecDeque<(ItemTarget, String)>,
    icons: VecDeque<IconRequest>,
    opens: VecDeque<ItemTarget>,
    stop: bool,
    desktop_refresh: bool,
    layout_refresh: bool,
    positions: VecDeque<(Vec<ItemTarget>, (i32, i32))>,
}
struct Shared {
    pending: Mutex<Pending>,
    wake: Condvar,
}
enum Job {
    Rename(ItemTarget, String),
    Icon(IconRequest),
    Open(ItemTarget),
    DesktopItems,
    DesktopLayout,
    Position(Vec<ItemTarget>, (i32, i32)),
}

/// Prioritizes explicit opens over queued icon work. A slow shell extension can
/// block this worker, but never the UI thread. Queues have fixed upper bounds.
pub struct ShellWorker {
    shared: Arc<Shared>,
    results: Receiver<ShellEvent>,
    worker: Option<JoinHandle<()>>,
}
impl ShellWorker {
    pub fn start(
        factory: impl FnOnce() -> AppResult<Box<dyn ShellAccess>> + Send + 'static,
        notify_ui: impl Fn() + Send + 'static,
    ) -> AppResult<Self> {
        let shared = Arc::new(Shared {
            pending: Mutex::new(Pending::default()),
            wake: Condvar::new(),
        });
        let state = shared.clone();
        let (send, results) = mpsc::sync_channel(64);
        let worker = thread::Builder::new()
            .name("shell-services".into())
            .spawn(move || {
                let mut backend = match factory() {
                    Ok(backend) => backend,
                    Err(error) => {
                        let _ = send.send(ShellEvent::Failed(error.to_string()));
                        notify_ui();
                        return;
                    }
                };
                loop {
                    let job = {
                        let Ok(mut pending) = state.pending.lock() else {
                            return;
                        };
                        while !pending.stop
                            && pending.icons.is_empty()
                            && pending.opens.is_empty()
                            && pending.renames.is_empty()
                            && !pending.layout_refresh
                            && !pending.desktop_refresh
                            && pending.positions.is_empty()
                        {
                            pending = match state.wake.wait(pending) {
                                Ok(pending) => pending,
                                Err(_) => return,
                            };
                        }
                        if pending.stop {
                            return;
                        }
                        pending
                            .renames
                            .pop_front()
                            .map(|(target, name)| Job::Rename(target, name))
                            .or_else(|| pending.opens.pop_front().map(Job::Open))
                            .or_else(|| {
                                pending
                                    .positions
                                    .pop_front()
                                    .map(|(targets, point)| Job::Position(targets, point))
                            })
                            .or_else(|| {
                                std::mem::take(&mut pending.desktop_refresh)
                                    .then_some(Job::DesktopItems)
                            })
                            .or_else(|| {
                                std::mem::take(&mut pending.layout_refresh)
                                    .then_some(Job::DesktopLayout)
                            })
                            .or_else(|| pending.icons.pop_front().map(Job::Icon))
                    };
                    let Some(job) = job else {
                        continue;
                    };
                    let event = match job {
                        Job::Rename(target, name) => ShellEvent::Renamed {
                            result: backend.rename(&target, &name).map_err(|e| e.to_string()),
                            target,
                        },
                        Job::Position(targets, point) => ShellEvent::DesktopPositioned(
                            backend
                                .position_desktop(&targets, point)
                                .map_err(|e| e.to_string()),
                        ),
                        Job::DesktopLayout => ShellEvent::DesktopLayout(
                            backend.desktop_layout().map_err(|e| e.to_string()),
                        ),
                        Job::DesktopItems => ShellEvent::DesktopItems(
                            backend.desktop_items().map_err(|e| e.to_string()),
                        ),
                        Job::Icon(request) => ShellEvent::Icon {
                            result: backend
                                .icon(&request.target, request.size)
                                .map_err(|e| e.to_string()),
                            request,
                        },
                        Job::Open(target) => ShellEvent::Opened {
                            result: backend.open(&target).map_err(|e| e.to_string()),
                            target,
                        },
                    };
                    if state.pending.lock().map_or(true, |pending| pending.stop) {
                        return;
                    }
                    if send.send(event).is_err() {
                        return;
                    }
                    notify_ui();
                }
            })?;
        Ok(Self {
            shared,
            results,
            worker: Some(worker),
        })
    }
    pub fn request_icon(&self, request: IconRequest) -> bool {
        if let Ok(mut pending) = self.shared.pending.lock() {
            if pending.stop || pending.icons.len() >= 128 {
                return false;
            }
            if !pending.icons.contains(&request) {
                pending.icons.push_back(request);
            }
            self.shared.wake.notify_one();
            return true;
        }
        false
    }
    pub fn request_desktop_layout(&self) {
        if let Ok(mut pending) = self.shared.pending.lock() {
            if !pending.stop {
                pending.layout_refresh = true;
                self.shared.wake.notify_one();
            }
        }
    }
    pub fn refresh_desktop(&self) {
        if let Ok(mut pending) = self.shared.pending.lock() {
            if !pending.stop {
                pending.desktop_refresh = true;
                self.shared.wake.notify_one();
            }
        }
    }
    pub fn position_desktop(
        &self,
        targets: Vec<ItemTarget>,
        point: (i32, i32),
    ) -> Result<(), String> {
        if targets.is_empty() || targets.len() > 8192 {
            return Err("桌面定位项目数量无效".into());
        }
        let mut pending = self.shared.pending.lock().map_err(|_| "Shell 服务不可用")?;
        if pending.stop || pending.positions.len() >= 16 {
            return Err("桌面定位繁忙，请稍后重试".into());
        }
        pending.positions.push_back((targets, point));
        self.shared.wake.notify_one();
        Ok(())
    }
    pub fn open(&self, target: ItemTarget) -> Result<(), String> {
        self.open_many(vec![target])
    }
    pub fn rename(&self, target: ItemTarget, name: String) -> Result<(), String> {
        crate::domain::filename::validate(&name)?;
        let mut pending = self.shared.pending.lock().map_err(|_| "Shell 服务不可用")?;
        if pending.stop || pending.renames.len() >= 16 {
            return Err("重命名操作繁忙，请稍后重试".into());
        }
        pending.renames.push_back((target, name));
        self.shared.wake.notify_one();
        Ok(())
    }
    pub fn open_many(&self, targets: Vec<ItemTarget>) -> Result<(), String> {
        if targets.is_empty() {
            return Ok(());
        }
        let mut pending = self.shared.pending.lock().map_err(|_| "Shell 服务不可用")?;
        if pending.stop || targets.len() > 16usize.saturating_sub(pending.opens.len()) {
            return Err("打开操作繁忙，请稍后重试".into());
        }
        // Admit the entire selection or none of it when the queue is full.
        pending.opens.extend(targets);
        self.shared.wake.notify_one();
        Ok(())
    }
    pub fn discard_pending_icons(&self, owner: u64) {
        if let Ok(mut pending) = self.shared.pending.lock() {
            pending.icons.retain(|request| request.owner != owner);
        }
    }
    pub fn drain(&self) -> Vec<ShellEvent> {
        self.results.try_iter().collect()
    }
}
impl Drop for ShellWorker {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.shared.pending.lock() {
            pending.stop = true;
            pending.icons.clear();
            pending.opens.clear();
            pending.renames.clear();
            pending.positions.clear();
        }
        self.shared.wake.notify_one();
        // Do not wait on untrusted shell extensions during shutdown. Receiver drop
        // releases a blocked result sender. The UI must invalidate its notification
        // target before destroying native windows. Backend resources are
        // released on its own thread when its current OS call returns.
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

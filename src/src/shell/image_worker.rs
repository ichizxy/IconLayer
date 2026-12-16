//! One read-only image STA at a time. A dead transport owns no pending
//! keys; its replacement is refilled by normal paint, never by replaying
//! a saved job queue or reconstructing the preview policy.
use super::*;
use desktop_core::supervision::Recovery;
use std::{io, sync::Mutex};

type Renderer = Arc<Mutex<dyn Fn(Request) -> Reply + Send>>;

pub(super) struct Service {
    // Exclusive to the worker. The UI only clones the handle, never waits
    // on this lock. Callbacks may own a non-Clone, non-Sync receiver.
    render: Renderer,
    recovery: Recovery,
}

impl Images {
    // Only accepted pixels or a current occupancy observation demonstrate
    // recovery. Transport activity alone includes failed reads and stale jobs.
    pub(super) fn accepted_read(&mut self) {
        if let Some(service) = &mut self.service {
            service.recovery.healthy();
        }
    }

    pub(super) fn start_images(
        &mut self,
        render: impl Fn(Request) -> Reply + Send + 'static,
    ) -> AppResult<()> {
        self.service = Some(Service {
            render: Arc::new(Mutex::new(render)),
            recovery: Recovery::default(),
        });
        // Preserve construction errors. Subsequent attempts are entirely
        // asynchronous: a heartbeat runs inside a model borrow.
        let (started, init) = mpsc::channel();
        self.spawn_images(Some(started))
            .map_err(|e| e.to_string())?;
        init.recv().map_err(|e| e.to_string())?
    }

    fn spawn_images(&mut self, started: Option<mpsc::Sender<AppResult<()>>>) -> io::Result<()> {
        let render = self.service.as_ref().unwrap().render.clone();
        let current = self.generation.clone();
        let (tx, jobs) = mpsc::sync_channel::<(u64, Request)>(MAX_JOBS);
        let (send, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("shell-images".into())
            .spawn(move || {
                let apartment = Apartment::enter();
                if let Some(started) = started {
                    let _ = started.send(apartment.as_ref().map(|_| ()).map_err(Clone::clone));
                } else if let Err(error) = &apartment {
                    eprintln!("service=images error=apartment cause={error}");
                }
                let Ok(com) = apartment else { return };
                let render = render.lock().unwrap_or_else(|err| err.into_inner());
                for (epoch, request) in jobs {
                    if epoch != current.load(Ordering::Acquire) {
                        continue;
                    }
                    if send.send((epoch, render(request))).is_err() {
                        break;
                    }
                }
                crate::check::sync_stage("image_jobs_closed");
                drop(com);
                crate::check::sync_stage("image_apartment_left");
            })?;
        self.worker = Some(worker);
        self.tx = Some(tx);
        self.rx = rx;
        Ok(())
    }

    pub(super) fn disconnected(&mut self, now: Instant) {
        if self.tx.take().is_none() {
            return;
        }
        // A failed send can beat the next poll. Release queued decoded
        // pixels now, even if spawning another worker keeps failing.
        self.rx = mpsc::channel().1;
        self.cancel_requests(Invalidation::Refresh);
        if let Some(bin) = &mut self.bin {
            bin.pending = false;
            bin.retry = bin.row.is_some();
        }
        if let Some(service) = &mut self.service {
            let delay = service.recovery.failed(now);
            eprintln!("service=images error=worker-exit retry={delay:?}");
        }
    }

    pub(super) fn restart_images(&mut self, now: Instant) -> bool {
        if self.tx.is_some()
            || self.service.as_ref().is_none_or(|s| !s.recovery.ready(now))
            || self.worker.as_ref().is_some_and(|w| !w.is_finished())
        {
            return false;
        }
        // is_finished implies the STA guard has already been dropped.
        // Never join here; stop() owns the COM-aware wait at teardown.
        self.worker = None;
        if let Err(error) = self.spawn_images(None) {
            let delay = self.service.as_mut().unwrap().recovery.failed(now);
            eprintln!("service=images error=spawn retry={delay:?} cause={error}");
            return false;
        }
        self.rescan_bin(true);
        true
    }
}

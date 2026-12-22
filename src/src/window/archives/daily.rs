//! The interactive slow timer owns the decision. Only detached, encoded
//! sections cross to the writer; it cannot access a window or the model.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(in crate::window) struct Daily {
    next: Cell<Option<Instant>>,
    completed: Cell<Option<u32>>,
    writer: RefCell<Option<Receiver<AppResult<u32>>>>,
    #[cfg(test)]
    fixture: Option<(PathBuf, Cell<SYSTEMTIME>)>,
}

impl Daily {
    pub(in crate::window) fn tick(&self, app: &Surface) {
        if !app.activity.ready() || self.next.get().is_some_and(|t| Instant::now() < t) {
            return;
        }
        // Reserve before calling Windows, which may pump another timer.
        self.next.set(Some(Instant::now() + Duration::from_secs(1)));
        if self.poll(app).is_err() {
            self.next
                .set(Some(Instant::now() + Duration::from_secs(60)));
            eprintln!(r#"{{"daily_archive":"retry"}}"#);
        }
    }

    fn time(&self) -> SYSTEMTIME {
        #[cfg(test)]
        if let Some((_, time)) = &self.fixture {
            return time.get();
        }
        store::now()
    }

    fn host<'a>(&self, app: &'a Surface) -> Option<Host<'a>> {
        #[cfg(test)]
        if let Some((root, _)) = &self.fixture {
            return Some(Host::fixture(app, root));
        }
        let revision = app.state.borrow().revision;
        Host::daily(app, revision)
    }

    fn ready(app: &Surface) -> bool {
        let s = app.state.borrow();
        app.controls == Controls::Interactive
            && app.trial.is_none()
            && app.activity.ready()
            && !app.activity.display_pending()
            && !app.controller.active()
            && app.pending_rename.borrow().is_none()
            && !s.settings_open
            && !s.suspended
            && !s.mouse().held()
            && s.external_result.is_none()
            && s.drop_result.is_none()
            && !s.rescan_pending()
            && !s.source().incomplete()
            && matches!(s.shelf, Some(Ok(_)))
            && s.stable_display()
            && app.settings.storage_ready()
    }

    fn poll(&self, app: &Surface) -> AppResult<()> {
        let result = self.writer.borrow().as_ref().map(Receiver::try_recv);
        if let Some(result) = result {
            if matches!(result, Err(TryRecvError::Empty)) {
                return Ok(());
            }
            self.writer.take();
            self.completed
                .set(Some(result.map_err(|_| "每日存档写入中断")??));
        }

        let time = self.time();
        let today = store::day(time)?;
        if self.completed.get() == Some(today) || !Self::ready(app) {
            return Ok(());
        }
        let Some(host) = self.host(app) else {
            return Ok(());
        };
        let root = host.root.as_ref().map_err(Clone::clone)?;
        let Some(plan) = store::due(root, today)? else {
            self.completed.set(Some(today));
            return Ok(());
        };
        let layout = app.state.borrow().layout.clone();
        let Some(bounds) = layout.matched_display_bounds() else {
            return Ok(());
        };
        let data = host.capture_on(&layout, &bounds)?;
        if !Self::ready(app) || store::day(self.time())? != today {
            return Ok(());
        }
        let root = root.clone();
        let isolated = crate::session::isolated();
        let (sender, result) = mpsc::channel();
        std::thread::Builder::new()
            .name("daily-archive".into())
            .spawn(move || {
                if isolated {
                    crate::session::isolate();
                }
                let _ = sender.send(store::save_daily(&root, &data, time, plan).map(|()| today));
            })
            .map_err(|_| "无法启动存档写入线程")?;
        self.writer.replace(Some(result));
        Ok(())
    }
}

impl Drop for Daily {
    fn drop(&mut self) {
        // After revocation and native recovery, never from a window callback.
        if let Some(writer) = self.writer.take() {
            let _ = writer.recv_timeout(Duration::from_secs(3));
        }
    }
}

#[cfg(test)]
impl Daily {
    pub(in crate::window) fn fixture(root: &std::path::Path, time: SYSTEMTIME) -> Self {
        assert!(crate::session::isolated());
        assert_eq!(
            root.parent(),
            Some(crate::fixture::target().unwrap().as_path())
        );
        let mut daily = Self::default();
        daily.fixture = Some((root.to_owned(), Cell::new(time)));
        daily
    }

    pub(in crate::window) fn advance(&self, time: SYSTEMTIME) {
        self.fixture.as_ref().unwrap().1.set(time);
        self.next.set(None);
    }

    pub(in crate::window) fn finish(&self) -> AppResult<bool> {
        let Some(writer) = self.writer.take() else {
            return Ok(false);
        };
        self.completed.set(Some(
            writer
                .recv_timeout(Duration::from_secs(5))
                .map_err(|e| e.to_string())??,
        ));
        Ok(true)
    }
}

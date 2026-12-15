//! The window timer also runs inside OLE and menu loops, unlike GetMessage.
use super::*;
use icon_kernel::session::heartbeat::{Scope, Service};

pub(super) const TIMER: usize = 1;
pub(super) const PERIOD_MS: u32 = 60;

impl Surface {
    pub(super) fn heartbeat(&self) -> AppResult<()> {
        let scope = match self.controls {
            Controls::Interactive => Scope::Interactive,
            Controls::Review => Scope::ObserveAndImages,
            Controls::Samples => Scope::ObserveOnly,
            Controls::CopyFixture => return Ok(()),
        };
        self.activity
            .heartbeat(scope, self.heartbeat_epoch.elapsed(), |service| {
                match service {
                    Service::Observe => self.observe()?,
                    Service::ReviewImages => {
                        // A cross-DPI drag can request a different Shell icon size.
                        if self.state.borrow_mut().images.poll() {
                            self.redraw();
                        }
                    }
                    Service::RetryFrames => {
                        self.wallpaper.retry();
                        if self.shelf_pulse.missed() {
                            self.resume_wallpaper();
                            self.schedule_shelf();
                        }
                    }
                    Service::FinishPending => {
                        self.finish_external_drop();
                        self.save_layout()?;
                        self.confirm_pending_rename();
                    }
                    Service::Clipboard => {
                        if self.state.borrow().source.layer {
                            self.files.ownership_changed();
                            self.refresh_cut();
                        }
                    }
                    Service::PollSources => self.poll_sources(),
                }
                Ok(())
            })
    }

    // Child windows do not always see WM_DISPLAYCHANGE.
    fn observe(&self) -> AppResult<()> {
        if let Some(trial) = &self.trial {
            trial.verify()?;
            if trial.layered() && self.state.borrow().layout != Layout::physical()? {
                return Err("屏幕变化，已停止试验".into());
            }
        }
        self.observe_session()
    }

    fn poll_sources(&self) {
        if self.watch.borrow_mut().as_mut().is_some_and(Watch::changed) {
            self.state.borrow_mut().schedule();
        }
        let (images, due) = {
            let mut state = self.state.borrow_mut();
            (
                state.images.poll(),
                state.rescan_due(self.healthy(&state.source)),
            )
        };
        if images {
            self.redraw();
        }
        if due && !self.controller.active() {
            self.perform(Mode::Rescan, || self.rescan(false));
        }
    }
}

#[test]
fn only_the_service_timer_observes_expired_sessions_in_enabled_views() -> AppResult<()> {
    crate::check::menus::private(|| {
        let items = vec![Item {
            name: "fixture".into(),
            source: std::env::current_exe().unwrap().into(),
        }];
        let source = Source::new(&items, false)?;
        let mut app = Window::build(items, source, None, false, false, None, true)?;
        // An expired binding makes observation visible without a real session.
        // Bypass proc's fatal shutdown so we can check the other routes too.
        app.state.borrow_mut().session = Some(Weak::new());
        let expired = app.state.borrow().session().err().unwrap();
        let timer = |app: &Window, id| app.message(WM_TIMER, WPARAM(id), LPARAM(0));
        app.0.heartbeat_epoch -= Duration::from_secs(1);
        assert!(!trial::fixture_message(WM_TIMER));
        timer(&app, TIMER)?;
        for controls in [Controls::Review, Controls::Samples] {
            app.0.controls = controls;
            app.0.heartbeat_epoch -= Duration::from_secs(1);
            assert_eq!(timer(&app, containers::FRAME_TIMER)?, Some(LRESULT(0)));
            assert_eq!(timer(&app, TIMER).unwrap_err(), expired);
        }
        app.0.controls = Controls::Interactive;
        app.0.heartbeat_epoch -= Duration::from_secs(1);
        app.activity
            .quiet(Quiet::Display, || timer(&app, TIMER))
            .unwrap()?;
        let nested = app
            .activity
            .quiet(Quiet::Editor, || timer(&app, TIMER))
            .unwrap();
        assert_eq!(nested.unwrap_err(), expired);
        app.state.borrow_mut().session = None;
        app.check_error()
    })
}

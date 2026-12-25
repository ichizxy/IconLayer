//! The window timer also runs inside OLE and menu loops, unlike GetMessage.
use super::*;
pub(super) use icon_kernel::session::heartbeat::Policy;
use icon_kernel::session::{
    heartbeat::{Ports, Scope},
    lifecycle::Host,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};

pub(super) const TIMER: usize = 1;

// Keep acquisition local until both registrations succeed. In particular
// a failed listener must release the timer without removing a listener
// that was never acquired.
pub(super) struct Registration {
    hwnd: HWND,
    listening: bool,
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            // The owner may already have cancelled the timer.
            let _ = KillTimer(Some(self.hwnd), TIMER);
            if self.listening {
                let _ = RemoveClipboardFormatListener(self.hwnd);
            }
        }
    }
}

impl Host for Surface {
    type Error = String;

    fn initialize(&self) -> AppResult<()> {
        let hwnd = self.hwnd;
        let clipboard =
            self.controls == Controls::Interactive && self.state.borrow().source().layer;
        if unsafe { SetTimer(Some(hwnd), TIMER, self.service_policy.period_ms.get(), None) } == 0 {
            return Err("无法启动窗口计时器".into());
        }
        let mut registration = Registration {
            hwnd,
            listening: false,
        };
        if clipboard {
            unsafe { AddClipboardFormatListener(hwnd) }.map_err(error)?;
            registration.listening = true;
        }
        if !self.activity.closed() {
            self.registration.set(Some(registration));
        }
        Ok(())
    }

    fn pause(&self) {
        self.state.borrow_mut().suspended = true;
        self.stop_wallpaper();
        self.stop_shelf();
    }

    fn resume(&self) {
        self.state.borrow_mut().suspended = false;
        self.sync_wallpaper();
        self.schedule_shelf();
    }

    fn destroy(&self) {
        drop(self.registration.take());
        self.access.close();
        self.preview_view.close();
        self.controller.revoke();
        drop(self.watch.take());
        // Joining the readers can pump COM; Window::drop owns that final
        // step outside the native destruction callback and model borrow.
    }
}

impl Surface {
    pub(super) fn heartbeat(&self) -> HostResult<()> {
        let scope = match self.controls {
            Controls::Interactive => Scope::Interactive,
            Controls::Review => Scope::ObserveAndImages,
            Controls::Samples => Scope::ObserveOnly,
            Controls::CopyFixture => return Ok(()),
        };
        self.activity.heartbeat_with(
            self.service_policy,
            scope,
            self.heartbeat_epoch.elapsed(),
            |service| service.dispatch(self),
        )
    }
}

impl Ports for Surface {
    type Error = HostError;

    // Child windows do not always see WM_DISPLAYCHANGE.
    fn observe(&self) -> HostResult<()> {
        if let Some(trial) = &self.trial {
            trial.verify()?;
            if trial.layered() && self.state.borrow().layout != Layout::physical()? {
                return Err("屏幕变化，已停止试验".into());
            }
        }
        self.observe_session()
    }

    fn review_images(&self) -> HostResult<()> {
        // A cross-DPI drag can request a different Shell icon size.
        if self.state.borrow_mut().images.poll() {
            self.redraw();
        }
        Ok(())
    }

    fn retry_frames(&self) -> HostResult<()> {
        self.wallpaper.retry();
        if self.shelf_pulse.missed() {
            self.resume_wallpaper();
            self.schedule_shelf();
        }
        Ok(())
    }

    fn finish_pending(&self) -> HostResult<()> {
        self.finish_external_drop();
        self.save_layout()?;
        self.confirm_pending_rename();
        self.collect_arrivals();
        self.refresh_directories();
        self.refresh_folder_sizes();
        Ok(())
    }

    fn clipboard(&self) -> HostResult<()> {
        if self.state.borrow().source().layer {
            self.files.ownership_changed();
            self.refresh_cut();
        }
        Ok(())
    }

    fn poll_sources(&self) -> HostResult<()> {
        if self.watch.borrow_mut().as_mut().is_some_and(Watch::changed) {
            self.publish(Event::DirectoryChanged)?;
        }
        let (images, due) = {
            let mut state = self.state.borrow_mut();
            (
                state.images.poll(),
                state.rescan_due(self.healthy(state.source())),
            )
        };
        if images {
            self.redraw();
        }
        if due && !self.controller.active() {
            self.perform(Mode::Rescan, || self.rescan(false));
        }
        // Observe directory changes first, including the first tick after a
        // resume. PollSources also runs during menus, editors and shutdown.
        if let Some(daily) = &self.daily_archive {
            daily.tick(self);
        }
        Ok(())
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
            assert_eq!(timer(&app, TIMER).unwrap_err().message(), expired);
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
        assert_eq!(nested.unwrap_err().message(), expired);
        app.state.borrow_mut().session = None;
        app.check_error()
    })
}

#[test]
fn private_window_keeps_observing_during_pauses_and_revokes_once() -> AppResult<()> {
    crate::check::menus::private(|| {
        let items = vec![Item {
            name: "fixture".into(),
            source: std::env::current_exe().unwrap().into(),
        }];
        let source = Source::new(&items, false)?;
        let mut app = Window::build(items, source, None, false, false, None, false)?;
        let visibility = |shown| app.message(WM_SHOWWINDOW, WPARAM(shown), LPARAM(0));
        assert!(app.watch.borrow().is_some());
        assert!(!app.activity.initialize(&*app)?);
        assert!(!app.state.borrow().was_shown && !app.state.borrow().suspended);
        let layout = app.state.borrow().layout.clone();
        app.submit_display(Some(layout))?;
        visibility(1)?;
        assert!(app.state.borrow().suspended); // not a frame confirmation
        visibility(0)?;
        app.activity.resume(&*app, Pause::Display);
        assert!(app.state.borrow().suspended); // still hidden

        // Exercise a real timer on the private desktop; the expired binding
        // makes even a hidden window's observation failure visible.
        let mut msg = MSG::default();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !unsafe { PeekMessageW(&mut msg, Some(app.hwnd), WM_TIMER, WM_TIMER, PM_REMOVE) }
            .as_bool()
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((msg.message, msg.wParam.0), (WM_TIMER, TIMER));
        app.state.borrow_mut().session = Some(Weak::new());
        app.0.heartbeat_epoch -= Duration::from_secs(1);
        let expired = app.state.borrow().session().err().unwrap();
        assert_eq!(
            app.message(msg.message, msg.wParam, msg.lParam)
                .unwrap_err()
                .message(),
            expired
        );
        app.state.borrow_mut().session = None;
        app.message(WM_SHOWWINDOW, WPARAM(1), LPARAM(0))?;
        assert!(!app.state.borrow().suspended);
        app.begin_close();
        app.begin_close();
        app.message(WM_SHOWWINDOW, WPARAM(1), LPARAM(0))?;
        assert!(app.state.borrow().suspended && app.activity.closed());
        assert!(app.watch.borrow().is_some());
        app.revoke();
        app.revoke();
        assert!(app.watch.borrow().is_none());
        assert!(!app.activity.initialize(&*app)?);
        assert!(unsafe { KillTimer(Some(app.hwnd), TIMER) }.is_err());
        // An already queued timer may arrive after KillTimer. No callbacks
        // (including the normal closing drain) may touch the model then.
        let _model = app.state.borrow_mut();
        app.heartbeat()?;
        app.check_error()
    })
}

//! Native consumers. Each borrow ends before the next delivery, including
//! nested catalog installation during a synchronous file completion.
use super::*;
use icon_kernel::event::Effect;

impl Surface {
    pub(super) fn publish(&self, event: Event<'_>) -> HostResult<()> {
        event.dispatch(&self.activity, |effect| {
            match effect {
                Effect::Schedule(hint) => self.state.borrow_mut().notify(hint),
                Effect::RefreshContrast => {
                    crate::settings::theme::refresh_system_theme();
                    let contrast = crate::render::Contrast::detect();
                    let mut state = self.state.borrow_mut();
                    state.canvas.contrast = contrast;
                    // A native theme change can leave frame geometry identical.
                    state.canvas.refresh_labels();
                }
                Effect::RecheckBackground => self.revoke_wallpaper_if_needed(),
                Effect::ApplySettings => {
                    let layer = self.state.borrow().layered;
                    if !crate::session::isolated() {
                        let single_click = shell::single_click();
                        self.state.borrow_mut().single_click = single_click;
                        self.update_shelf_motion();
                    }
                    self.reframe(layer)?;
                }
                Effect::ClearLayoutHistory => self.state.borrow_mut().desktop.clear_history(),
                Effect::RefreshCut => self.refresh_cut(),
                Effect::CheckCatalog(receipt) => self.rescan_after(receipt)?,
                Effect::RemapAccess {
                    generation,
                    mapping,
                } => self.access.remap(generation, mapping),
                Effect::ResetTyping => {
                    self.typing.take();
                }
                Effect::RedrawCatalog => {
                    self.sync_cut();
                    self.redraw();
                }
                Effect::SyncAccess => self.sync_access(),
            }
            Ok(())
        })
    }
}

#[test]
fn message_filters_precede_delivery_and_clipboard_never_borrows_the_model() -> AppResult<()> {
    use icon_kernel::session::heartbeat::{Scope, Service};
    crate::check::menus::private(|| {
        let items = vec![Item {
            name: "fixture".into(),
            source: std::env::current_exe().unwrap().into(),
        }];
        let source = Source::new(&items, false)?;
        let mut app = Window::build(items, source, None, false, false, None, true)?;
        // Probe service admission only; never inspect the system clipboard.
        let clipboard_due = |app: &Window| {
            let mut due = false;
            app.activity
                .heartbeat::<()>(Scope::Interactive, Duration::ZERO, |service| {
                    due |= service == Service::Clipboard;
                    Ok(())
                })
                .unwrap();
            due
        };
        for controls in [Controls::CopyFixture, Controls::Review, Controls::Samples] {
            app.0.controls = controls;
            app.message(WM_CLIPBOARDUPDATE, WPARAM(0), LPARAM(0))?;
            app.message(WM_THEMECHANGED, WPARAM(0), LPARAM(0))?;
            assert!(!app.state.borrow().rescan_pending());
            assert!(!clipboard_due(&app));
        }
        app.0.controls = Controls::Interactive;
        let model = app.state.borrow_mut();
        app.activity
            .quiet(Quiet::Editor, || -> AppResult<()> {
                app.message(WM_CLIPBOARDUPDATE, WPARAM(0), LPARAM(0))?;
                assert!(!clipboard_due(&app));
                Ok(())
            })
            .unwrap()?;
        assert!(clipboard_due(&app));
        assert!(!clipboard_due(&app));
        drop(model);
        app.begin_close();
        let _model = app.state.borrow_mut();
        app.message(WM_THEMECHANGED, WPARAM(0), LPARAM(0))?;
        app.message(WM_CLIPBOARDUPDATE, WPARAM(0), LPARAM(0))?;
        app.check_error()
    })
}

#[test]
fn modal_broadcasts_wait_for_idle_then_update_cut_marks_and_access_together() -> AppResult<()> {
    use icon_kernel::refresh::Limits;
    use std::fs;
    crate::check::menus::process::private_test(|| {
        let dir = crate::fixture::fresh_dir("sync")?;
        let primary = dir.join("primary");
        let public = dir.join("public");
        fs::create_dir(&primary).unwrap();
        fs::create_dir(&public).unwrap();
        fs::write(primary.join("old.txt"), b"old").unwrap();
        let app = Window::isolated_roots(&primary, &public, vec![])?;
        let count = app.check_access_lifetime();
        assert_eq!(count(), Some(1));
        app.state.borrow_mut().canvas.cut.push(0);
        fs::write(primary.join("new.txt"), b"new").unwrap();
        app.activity
            .quiet(Quiet::Editor, || -> AppResult<()> {
                app.message(WM_THEMECHANGED, WPARAM(0), LPARAM(0))?;
                assert!(app.state.borrow().rescan_pending());
                app.message(tray::SYSTEM_CHANGE, WPARAM(0), LPARAM(0))?;
                app.state.borrow_mut().refresh_epoch -= Limits::default().coalesce;
                app.heartbeat()?;
                assert_eq!(count(), Some(1));
                assert_eq!(app.state.borrow().canvas.cut, [0]);
                Ok(())
            })
            .unwrap()?;
        app.heartbeat()?;
        assert_eq!(count(), Some(2));
        assert!(app.state.borrow().canvas.cut.is_empty());
        assert!(!app.state.borrow().rescan_pending());
        app.check_error()
    })
}

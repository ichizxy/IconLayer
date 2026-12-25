//! Window/model adapter. Shell calls, capture, menus and OLE all pump messages.
//! Take a snapshot of the intent, release the model borrow, then call Windows.
mod access;
mod appearance;
mod archives;
mod browser;
mod commands;
mod containers;
mod event;
mod folders;
mod heartbeat;
mod native;
mod preferences;
mod profiles;
use preferences::Preferences;
mod input;
pub(crate) mod metrics;
mod refresh;
mod rename;
mod state;
pub use state::State;
mod submission;
mod transfer;
mod trial;
mod typing;
mod wallpaper;

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

#[cfg(test)]
use crate::model::{Key, ReflowError};
use crate::{
    AppResult, Item,
    failure::{HostError, HostResult, Stop},
    live::trial::{Permit, tray},
    menu,
    model::{Desktop, LayoutAction, LayoutRecord, Mods, Point},
    ole,
    render::{Background, Canvas},
    screens::Layout,
    shell::{self, Images, error},
    snapshot::{self, Bound, Entry, Listing, Source, Watch},
};
use icon_kernel::event::Event;
use icon_kernel::session::{Activity, Finish, Mode, Quiet, lifecycle::Pause};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, w},
};

pub(crate) const SHELF_WAKE: u32 = WM_APP + 0x5a6;

// Console callers already receive ordinary errors on stderr. The standalone
// Windows application has no console; a refusal must not look like a no-op.
pub(crate) fn report_stop(reason: &Stop, graphical: bool) {
    let Some(message) = reason.dialog(graphical) else {
        return;
    };
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(message),
            if graphical {
                w!("IconLayer")
            } else {
                w!("图标层已停止")
            },
            MB_ICONWARNING | MB_OK,
        );
    }
}

#[test]
fn stop_messages_preserve_recovery_and_console_behavior() {
    let capacity = || {
        HostError::from(ReflowError::Capacity {
            needed: 2,
            available: 1,
        })
    };
    let refused = "图标空间不足（2 项，1 格）";
    assert_eq!(capacity().message(), refused);
    assert_eq!(Stop::from("故障").dialog(false), None);
    assert_eq!(Stop::from("故障").dialog(true).as_deref(), Some("故障"));
    let restored = Stop::after_shutdown(Err(capacity()), Ok(())).unwrap_err();
    assert_eq!(restored.to_string(), format!("{refused}；原图标层已恢复"));
    let failed = Stop::after_shutdown(Err(capacity()), Err("超时".into())).unwrap_err();
    assert_eq!(
        failed.to_string(),
        format!("未能确认原图标层恢复：超时。{refused}")
    );
    for graphical in [true, false] {
        for reason in [&Stop::from(capacity()), &restored] {
            assert_eq!(
                reason.dialog(graphical),
                Some(format!("{reason}。请扩大工作区或减少项目后重新启动。"))
            );
        }
        assert_eq!(
            failed.dialog(graphical),
            Some(format!("{failed}。请先核实系统图标状态。"))
        );
    }
    for result in [Err("原错误".into()), Ok(())] {
        let failed = Stop::after_shutdown(result, Err("超时".into())).unwrap_err();
        assert_eq!(failed.to_string(), "超时");
    }
    assert_eq!(Stop::after_shutdown(Ok(()), Ok(())), Ok(()));
}

#[test]
fn shell_error_logs_only_status_codes() {
    use std::path::Path;
    use windows::core::HRESULT;
    let failure = HostError::unavailable_link(
        Path::new(r"C:\fixture\name.lnk"),
        HRESULT(0x80070002u32 as i32),
    );
    assert_eq!(
        failure.message(),
        r"快捷方式目标不可用：C:\fixture\name.lnk (HRESULT(0x80070002))"
    );
    assert_eq!(failure.diagnostic_code(), "0x80070002");
    for message in [
        r"C:\fixture\name.lnk (0xprivate!)",
        r"系统消息 (0x12345678) secret",
        r"(HRESULT(0x1234567Z))",
    ] {
        assert_eq!(
            HostError::from(message).diagnostic_code(),
            "operation_failed"
        );
    }
    assert_eq!(
        HostError::from("系统消息 (0x80004005)").diagnostic_code(),
        "0x80004005"
    );
    assert_eq!(
        HostError::from("系统消息 (HRESULT(0x80004005))").diagnostic_code(),
        "0x80004005"
    );
    let stale = HostError::StaleItem("项目已改变或不可访问，请重新选择");
    assert_eq!(stale.diagnostic_code(), "stale_item");
}

// Resolve input authority once; a supervised review has local layout
// gestures, but only an ordinary interactive window may start Shell drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Controls {
    Interactive,
    Review,
    Samples,
    CopyFixture,
}

impl Controls {
    fn resolve(trial_real_icons: Option<bool>, copy_fixture: bool) -> Self {
        match trial_real_icons {
            Some(true) => Self::Review,
            Some(false) => Self::Samples,
            None if copy_fixture => Self::CopyFixture,
            None => Self::Interactive,
        }
    }
}

#[cfg(test)]
use crate::command::input::pointer::Click;

#[derive(Clone, Copy)]
struct Presentation {
    layered: bool,
    restricted: bool,
    dialog_owner: HWND,
}

pub struct Surface {
    pub hwnd: HWND,
    tray: Option<tray::Tray>,
    pub(crate) trial: Option<Permit>,
    controls: Controls,
    pub(crate) access: crate::accessibility::Bridge,
    typing: RefCell<typing::Prefix>,
    composition: typing::Composition,
    pending_rename: RefCell<Option<commands::PendingRename>>,
    settings: crate::settings::Session,
    daily_archive: Option<archives::Daily>,
    preview_view: shell::view::Preview,
    pub state: Rc<RefCell<State>>,
    pub controller: ole::Controller,
    pub(crate) files: Rc<crate::operations::Operations>,
    watch: RefCell<Option<Watch>>,
    activity: Activity,
    service_policy: heartbeat::Policy,
    registration: Cell<Option<heartbeat::Registration>>,
    heartbeat_epoch: Instant,
    wheel: Cell<i32>,
    shelf_frame: Cell<Option<Instant>>,
    shelf_pulse: containers::Pulse,
    wallpaper: crate::wallpaper::Feed,
    preferences: RefCell<Option<Preferences>>,
    fatal: RefCell<Option<HostError>>,
    pub last_error: RefCell<Option<HostError>>,
}

impl Surface {
    pub(crate) fn theme(&self) -> menu::Mode {
        self.settings.mode()
    }

    /// Isolated probes emulate explicit --menu-mode, not a theme edit.
    pub(crate) fn start_theme(&self, mode: menu::Mode) {
        self.state.borrow_mut().start_theme(&self.settings, mode);
        self.settings
            .start_menu(Some(desktop_settings::MenuRenderer::legacy(mode)), None);
    }

    fn dialog_owner(&self) -> HWND {
        self.tray.as_ref().map_or(self.hwnd, tray::Tray::owner)
    }

    fn paint(&self, target: Option<HDC>) -> AppResult<()> {
        // The initial popup, a freshly mounted child and a display reframe
        // all need a complete surface, even if the model did not change.
        self.paint_frame(target, false)
    }

    fn paint_frame(&self, target: Option<HDC>, incremental: bool) -> AppResult<()> {
        let (layer, frame, sample) = {
            let mut state = self.state.borrow_mut();
            // Only WM_PAINT consumes the invalidation, not WM_PRINTCLIENT.
            if incremental {
                state.mouse().painted();
            }
            let sample = (state.layered && !state.source().layer && target.is_none())
                .then(|| (Instant::now(), state.generation()));
            state.project_directories();
            let State {
                canvas,
                desktop,
                grid_preview,
                images,
                focused,
                layered,
                ..
            } = &mut *state;
            images.poll();
            if let Some(preview) = grid_preview {
                canvas.draw(preview, images, *focused)?;
            } else {
                canvas.draw(desktop, images, *focused)?;
                desktop.painted_caption = canvas.caption().map(|c| (c.id, c.rect));
            }
            (*layered, canvas.layer_frame(), sample)
        };
        // OLE feedback can invalidate the HWND directly, bypassing redraw().
        self.schedule_shelf();
        if let Some(dest) = target {
            let r = frame.bounds;
            unsafe {
                BitBlt(
                    dest,
                    0,
                    0,
                    r.right - r.left,
                    r.bottom - r.top,
                    Some(frame.dc),
                    0,
                    0,
                    SRCCOPY,
                )
                .map_err(error)?;
            }
        } else if layer {
            self.submit_layer(frame, incremental, sample)?;
        }
        if layer {
            self.sync_wallpaper();
        }
        Ok(())
    }

    fn redraw(&self) {
        self.revoke_wallpaper_if_needed();
        self.schedule_shelf();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn resize(&self, layout: Layout) -> HostResult<()> {
        if self.state.borrow().layout == layout {
            return Ok(());
        }
        self.invalidate_operation();
        self.state.borrow_mut().resize(layout)?;
        self.refresh_cut();
        self.redraw();
        Ok(())
    }

    pub(crate) fn check_redirect(&self, target: Option<&std::path::Path>) -> AppResult<()> {
        self.state.borrow().source().check_redirect(false, target)
    }

    pub(crate) fn check_public_redirect(&self, target: Option<&std::path::Path>) -> AppResult<()> {
        self.state.borrow().source().check_redirect(true, target)
    }

    pub(crate) fn check_drop_watch(&self) -> AppResult<()> {
        if !crate::session::isolated() || self.state.borrow().source().layer {
            return Err("仅限隔离窗口测试".into());
        }
        drop(self.watch.take());
        Ok(())
    }

    pub(crate) fn check_watch_ready(&self) -> bool {
        self.watch
            .borrow()
            .as_ref()
            .is_some_and(|watch| !watch.incomplete(self.state.borrow().source()))
    }

    fn perform(&self, mode: Mode, operation: impl FnOnce() -> HostResult<()>) {
        let finish = self.activity.perform(
            mode,
            || {
                self.last_error.take();
                operation()
            },
            |message, warn| self.operation_error(mode, message, warn),
        );
        if finish == Finish::ScheduleAndRedraw {
            self.state.borrow_mut().schedule();
        }
        if finish != Finish::None {
            self.redraw();
        }
    }

    fn operation_error(&self, mode: Mode, failure: HostError, warn: bool) {
        if crate::session::isolated() {
            eprintln!("Shell: isolated operation refused");
        } else {
            eprintln!("operation={mode:?} code={}", failure.diagnostic_code());
            unsafe {
                if warn && IsWindowVisible(self.hwnd).as_bool() {
                    MessageBoxW(
                        Some(self.dialog_owner()),
                        &HSTRING::from(failure.message()),
                        w!("无法完成操作"),
                        MB_ICONWARNING | MB_OK,
                    );
                }
            }
        }
        self.last_error.replace(Some(failure));
    }

    fn release(&self) {
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
    }

    fn cancel(&self) {
        let held = {
            let mut state = self.state.borrow_mut();
            let held = state.cancel_press();
            state.desktop.sync_board();
            held
        };
        if held {
            self.release();
        }
        if self.controller.active() {
            self.controller.cancel();
        }
    }

    // Disarm before callbacks can re-enter. The outer pump, never an OLE or
    // Shell callback, owns shutdown and verifies the original layer first.
    fn fail(&self, reason: HostError) {
        if self.fatal.borrow().is_some() {
            return;
        }
        self.fatal.replace(Some(reason));
        self.begin_close();
        unsafe { PostQuitMessage(1) };
    }

    fn invalidate_operation(&self) {
        self.cancel_operation(self.activity.tracks_popup());
    }

    fn cancel_operation(&self, popup: bool) {
        self.pending_rename.take();
        let repaint = {
            let mut s = self.state.borrow_mut();
            s.revision = s.revision.wrapping_add(1);
            let preview = s.grid_preview.take();
            let motion = s.canvas.grid_motion.take();
            !s.suspended && (preview.is_some() || motion.is_some())
        };
        self.cancel();
        if repaint && !self.activity.closed() {
            self.redraw();
        }
        if popup || tray::tracking(self.hwnd) {
            unsafe {
                let _ = EndMenu();
            }
        }
    }

    fn check_operation(&self, revision: u64) -> AppResult<()> {
        use ole::Host;
        if self.trial.is_some()
            || self.activity.closed()
            || self.state.borrow().revision != revision
            || !self.state.can_commit()
        {
            return Err("窗口、图标宿主或屏幕已改变，已取消操作".into());
        }
        Ok(())
    }

    fn observe_session(&self) -> HostResult<()> {
        use crate::live::display::Frame;
        let session = self.state.borrow().session()?;
        if let Some(guard) = session {
            let daily = self.trial.is_none() && self.state.borrow().layered;
            if daily {
                let frame = |submitted| guard.display_frame(&self.state.borrow().layout, submitted);
                match frame(false)? {
                    Frame::Current => {}
                    Frame::Wait => {
                        self.submit_display(None)?;
                        return Ok(());
                    }
                    Frame::Submit(layout) => {
                        if !self.submit_display(Some(layout))?
                            || self.activity.closed()
                            || !matches!(frame(true)?, Frame::Current)
                        {
                            return Ok(());
                        }
                    }
                }
            }
            // Only the post-submit, strictly covered frame can resume input.
            if guard.exit_requested()? {
                self.begin_close();
                unsafe { PostQuitMessage(0) };
                return Ok(());
            }
            if let Some(trial) = &self.trial {
                trial.observe(self.hwnd)?;
            } else if daily && !self.activity.closed() {
                self.state.borrow_mut().confirm_profile();
                if self.activity.display_pending() {
                    self.activity.resume(self, Pause::Display);
                    self.sync_access();
                }
            }
        }
        Ok(())
    }

    // Invalidating the client alone leaves the old HWND size until WM_PAINT.
    // Block OLE, UIA and re-entrant input while cancelling the old gesture
    // and synchronously submitting the new layered bitmap. The caller must
    // confirm the binding again before clearing suspended. False means no
    // bitmap was submitted; keep the pause for the next observation.
    pub(crate) fn submit_display(&self, layout: Option<Layout>) -> HostResult<bool> {
        // ReleaseCapture and EndMenu can re-enter before upload. Remember
        // the original owner, then close the gate before cancelling once.
        let popup = self.activity.tracks_popup();
        self.activity
            .quiet(Quiet::Display, || {
                if !self.activity.display_pending() {
                    self.activity.pause(self, Pause::Display);
                    self.cancel_operation(popup);
                }
                let Some(layout) = layout.filter(|_| !self.activity.closed()) else {
                    return Ok(false);
                };
                self.state.borrow_mut().resize(layout)?;
                self.refresh_cut();
                if let Err(error) = self.paint(None) {
                    if self
                        .state
                        .borrow()
                        .session()?
                        .is_some_and(|s| s.can_retry_upload())
                    {
                        return Ok(false);
                    }
                    return Err(error.into());
                }
                Ok(true)
            })
            .unwrap_or(Ok(false))
    }

    fn begin_close(&self) {
        if !self.activity.closed() {
            self.activity.drain(self);
            self.access.close();
            self.invalidate_operation();
        }
    }

    fn revoke(&self) {
        self.activity.destroy(self);
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> HostResult<Option<LRESULT>> {
        if msg == crate::wallpaper::READY {
            self.wallpaper_ready();
            return Ok(Some(LRESULT(0)));
        }
        if self.controls == Controls::CopyFixture && !trial::fixture_message(msg) {
            return Ok(Some(LRESULT(0)));
        }
        if matches!(self.controls, Controls::Review | Controls::Samples)
            && let Some(result) = self.trial_filter(msg, w, l)?
        {
            return Ok(Some(result));
        }
        if matches!(
            msg,
            WM_KEYFIRST..=WM_KEYLAST
                | WM_MOUSEFIRST..=WM_MOUSELAST
                | WM_MOUSELEAVE
                | WM_CONTEXTMENU
                | crate::accessibility::ACTION
        ) {
            self.account_shelf_wait();
            // A new gesture targets the real layout, not an in-flight pose.
            if matches!(
                msg,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_KEYDOWN | WM_CONTEXTMENU
            ) && let Ok(mut s) = self.state.try_borrow_mut()
                && !s.settings_open
                && s.canvas.grid_motion.take().is_some()
            {
                drop(s);
                self.redraw();
            }
        }
        if msg == WM_GETOBJECT
            && let Some(result) = self.access.object(self, w, l)
        {
            return Ok(Some(result));
        }
        if msg == crate::accessibility::ACTION {
            return Ok(Some(self.access.dispatch(self, w)));
        }
        if self.trial.is_none()
            && let Some(result) = menu::forward(self.hwnd, msg, w, l)
        {
            return Ok(Some(result));
        }
        unsafe {
            match msg {
                tray::OPEN_SETTINGS
                    if self.controls == Controls::Interactive && self.tray.is_some() =>
                {
                    self.tray_settings();
                }
                WM_CLOSE | WM_DESTROY => {
                    self.begin_close();
                    if msg == WM_DESTROY {
                        self.revoke();
                    }
                    PostQuitMessage(0);
                }
                WM_NCDESTROY => {
                    self.revoke();
                    SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                    return Ok(None);
                }
                WM_SHOWWINDOW => {
                    if w.0 == 0 {
                        self.activity.pause(self, Pause::Hidden);
                        self.invalidate_operation();
                    } else {
                        // Before the first show, offscreen checks and initial
                        // synchronization run normally. Showing is not a
                        // confirmation of a pending display submission.
                        let first = {
                            let mut s = self.state.borrow_mut();
                            !std::mem::replace(&mut s.was_shown, true) && !s.suspended
                        };
                        if first {
                            self.sync_wallpaper();
                            self.schedule_shelf();
                        } else {
                            self.activity.resume(self, Pause::Hidden);
                        }
                    }
                    return Ok(None);
                }
                WM_ERASEBKGND => return Ok(Some(LRESULT(1))),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(self.hwnd, &mut ps);
                    let layer = self.state.borrow().layered;
                    let result = if layer && self.activity.display_pending() {
                        // Only the explicit full-frame upload may resize a
                        // suspended layer, never an old queued invalidation.
                        Ok(())
                    } else {
                        self.paint_frame((!layer).then_some(dc), true)
                    };
                    let _ = EndPaint(self.hwnd, &ps);
                    result?;
                    self.wallpaper.painted();
                    // Offer the gap *after* the motion upload, never reset
                    // the clock to accommodate a background update.
                    self.resume_wallpaper();
                }
                WM_PRINTCLIENT => self.paint(Some(HDC(w.0 as _)))?,
                snapshot::CHANGED => {
                    snapshot::acknowledge(w, l);
                    self.publish(Event::ShellChanged)?;
                }
                WM_CLIPBOARDUPDATE => self.publish(Event::ClipboardChanged)?,
                SHELF_WAKE if w.0 == containers::FRAME_TIMER => {
                    if self.shelf_pulse.take() {
                        self.advance_shelf();
                    }
                }
                WM_TIMER if w.0 == containers::FRAME_TIMER => self.advance_shelf(),
                WM_TIMER if w.0 == heartbeat::TIMER => self.heartbeat()?,
                WM_SYSCOLORCHANGE | WM_FONTCHANGE | WM_THEMECHANGED => {
                    self.publish(Event::AppearanceChanged)?;
                }
                WM_SETTINGCHANGE | tray::SYSTEM_CHANGE => {
                    self.publish(Event::SettingsChanged)?;
                }
                WM_SIZE | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_DPICHANGED_AFTERPARENT => {
                    self.geometry_changed(msg, l)?;
                }
                _ => return Ok(self.input(msg, w, l)?),
            }
        }
        Ok(Some(LRESULT(0)))
    }

    fn geometry_changed(&self, msg: u32, l: LPARAM) -> HostResult<()> {
        unsafe {
            // A monitor can disappear while the preview keeps the
            // same client rectangle. Never reuse its menu session.
            if matches!(
                msg,
                WM_DISPLAYCHANGE | WM_DPICHANGED | WM_DPICHANGED_AFTERPARENT
            ) && !self.activity.displaying()
                && (self.activity.cancel_on_screen_change()
                    || self.state.borrow().mouse().panel().is_some())
            {
                self.invalidate_operation();
            }
            let layer = self.state.borrow().layered;
            if msg == WM_DPICHANGED && !layer && l.0 != 0 {
                let r = *(l.0 as *const RECT);
                SetWindowPos(
                    self.hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .map_err(error)?;
            }
            self.reframe(layer)
        }
    }

    fn reframe(&self, layer: bool) -> HostResult<()> {
        if layer {
            // UpdateLayeredWindow itself can synchronously send WM_SIZE.
            if !self.activity.closed() && !self.activity.displaying() {
                let mounted = {
                    let s = self.state.borrow();
                    self.trial.is_none() && s.session.is_some()
                };
                if mounted {
                    self.observe_session()?;
                } else {
                    self.resize(Layout::physical()?)?;
                }
            }
        } else if !unsafe { IsIconic(self.hwnd) }.as_bool() {
            let layout = Layout::preview(self.hwnd)?;
            if layout.bounds.right > 0 && layout.bounds.bottom > 0 {
                self.resize(layout)?;
            }
        }
        Ok(())
    }
}

fn background(layer: bool) -> Background {
    if layer {
        Background::Transparent
    } else {
        Background::Preview
    }
}

// GWLP_USERDATA points into this stable box, never into a temporary borrow.
pub struct Window(Box<Surface>);
impl std::ops::Deref for Window {
    type Target = Surface;
    fn deref(&self) -> &Surface {
        &self.0
    }
}

struct Startup {
    layout: Option<(Preferences, Option<LayoutRecord>)>,
    theme: menu::Mode,
}

impl State {
    fn start_theme(&mut self, settings: &crate::settings::Session, mode: menu::Mode) {
        settings.start_view(mode, settings.current().size);
        self.set_design(mode.design());
    }
}

impl Window {
    pub fn new(items: Vec<Item>, layer: bool) -> AppResult<Self> {
        let source = Source::new(&items, layer)?;
        Self::create(items, source, None, !layer && !crate::session::isolated()).map_err(Into::into)
    }

    pub(crate) fn isolated_roots(
        primary: &std::path::Path,
        public: &std::path::Path,
        namespace: Vec<Item>,
    ) -> AppResult<Self> {
        Self::create(
            Vec::new(),
            Source::isolated(primary, public, namespace)?,
            None,
            false,
        )
        .map_err(Into::into)
    }

    fn create(
        items: Vec<Item>,
        source: Source,
        start: Option<Startup>,
        samples: bool,
    ) -> HostResult<Self> {
        let layered = source.layer;
        Self::build(items, source, start, samples, layered, None, false)
    }

    pub(crate) fn check_layer(
        primary: &std::path::Path,
        public: &std::path::Path,
    ) -> AppResult<Self> {
        let source = Source::isolated(primary, public, Vec::new())?;
        Self::build(Vec::new(), source, None, false, true, None, false).map_err(Into::into)
    }

    pub(crate) fn trial(permit: Permit) -> AppResult<Self> {
        permit.verify()?;
        let items = permit.items();
        let source = Source::new(&items, permit.real_icons())?;
        Self::build(
            items,
            source,
            None,
            false,
            permit.layered(),
            Some(permit),
            false,
        )
        .map_err(Into::into)
    }

    fn build(
        items: Vec<Item>,
        source: Source,
        start: Option<Startup>,
        samples: bool,
        layered: bool,
        mut trial: Option<Permit>,
        copy_fixture: bool,
    ) -> HostResult<Self> {
        let layer = source.layer;
        let restricted = trial.is_some() || copy_fixture;
        if copy_fixture && (trial.is_some() || !crate::session::isolated()) {
            return Err("投放夹具仅允许独立检查".into());
        }
        let controls = Controls::resolve(trial.as_ref().map(Permit::real_icons), copy_fixture);
        let review = controls == Controls::Review;
        if restricted && (layer != review || start.is_some() || samples)
            || review && (!layered || !items.is_empty() || crate::session::isolated())
        {
            return Err("受限试验与图标来源或布局不符".into());
        }
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?.into();
            let class = WNDCLASSW {
                hInstance: instance,
                style: CS_DBLCLKS,
                lpszClassName: if layered {
                    crate::LAYER_CLASS
                } else {
                    w!("RustIconLayer.Preview")
                },
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(|e| e.to_string())?,
                lpfnWndProc: Some(proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(windows::core::Error::from_thread().to_string().into());
            }
            let dpi = GetDpiForSystem() as i32;
            let (ex, style, x, y, w, h, layout) = if layered {
                let layout = Layout::physical()?;
                let r = layout.bounds;
                (
                    WS_EX_LAYERED | WS_EX_TOOLWINDOW,
                    WS_POPUP,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    Some(layout),
                )
            } else {
                let w = (900 * dpi / 96).min(GetSystemMetrics(SM_CXSCREEN) * 4 / 5);
                let h = (610 * dpi / 96).min(GetSystemMetrics(SM_CYSCREEN) * 4 / 5);
                (
                    WINDOW_EX_STYLE::default(),
                    WS_OVERLAPPEDWINDOW,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    w,
                    h,
                    None,
                )
            };
            let ex = if layered && (restricted || layer) {
                ex | WS_EX_NOPARENTNOTIFY
            } else {
                ex
            };
            let hwnd = CreateWindowExW(
                ex,
                class.lpszClassName,
                if review {
                    w!("桌面审阅")
                } else if restricted {
                    w!("图标层 · 只读样本")
                } else if layer {
                    w!("桌面图标")
                } else {
                    w!("桌面预览")
                },
                style,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )
            .map_err(|e| e.to_string())?;
            let layout = layout.map(Ok).unwrap_or_else(|| Layout::preview(hwnd));
            let app = match layout.map_err(HostError::from).and_then(|l| {
                let tray = (layer && !restricted)
                    .then(|| tray::Tray::new(hwnd, tray::Purpose::Daily))
                    .transpose()?;
                let dialog_owner = tray.as_ref().map_or(hwnd, tray::Tray::owner);
                let theme = start.as_ref().map(|start| start.theme);
                let (preferences, record) = match start.and_then(|start| start.layout) {
                    Some((prefs, record)) => (Some(prefs), record),
                    None => (None, None),
                };
                crate::settings::theme::refresh_system_theme();
                let mut state = State::new(
                    hwnd,
                    items,
                    source,
                    l,
                    record,
                    samples,
                    Presentation {
                        layered,
                        restricted,
                        dialog_owner,
                    },
                )?;
                if let Some(permit) = &mut trial {
                    permit.place(&mut state)?;
                }
                let settings = state.start_settings(layer && !restricted)?;
                if let Some(mode) = theme {
                    state.start_theme(&settings, mode);
                }
                if controls == Controls::Interactive && layer && !restricted && state.files.live() {
                    state.start_shelf();
                    state.start_profiles();
                    if let Some(shelf) = &state.shelf {
                        use std::io::Write;
                        let event = if shelf.is_ok() { "ready" } else { "unavailable" };
                        let frames = state.desktop.board.frames();
                        let docks = frames
                            .iter()
                            .filter(|f| f.style.layout == crate::shelf::Layout::Dock)
                            .count();
                        let boxes = frames.len() - docks;
                        let collapsed = frames.iter().filter(|f| f.collapsed).count();
                        let _ = writeln!(
                            std::io::stdout(),
                            r#"{{"desktop":"shelf","event":"{event}","boxes":{boxes},"docks":{docks},"collapsed":{collapsed}}}"#
                        );
                    }
                }
                let daily_archive = state.profiles.is_some().then(archives::Daily::default);
                let state = Rc::new(RefCell::new(state));
                let source = state.borrow().source().clone();
                let watch = (!restricted).then(|| Watch::new(hwnd, &source));
                let files = state.borrow().files.clone();
                let controller = if restricted {
                    // The private copy pair registers its destination after
                    // showing both top-level windows and locating the points.
                    // Neither window ever exposes the general handler.
                    ole::Controller::restricted(hwnd, state.clone(), layered && !copy_fixture)?
                } else {
                    ole::Controller::with_owner(hwnd, state.clone(), dialog_owner)?
                };
                Ok(Self(Box::new(Surface {
                    hwnd,
                    tray,
                    trial,
                    controls,
                    access: crate::accessibility::Bridge::new(hwnd),
                    typing: Default::default(),
                    composition: Default::default(),
                    pending_rename: Default::default(),
                    settings,
                    daily_archive,
                    preview_view: Default::default(),
                    state,
                    controller,
                    files,
                    watch: RefCell::new(watch),
                    activity: Activity::uninitialized(),
                    service_policy: heartbeat::Policy::default(),
                    registration: Cell::default(),
                    preferences: RefCell::new(preferences),
                    wheel: Cell::new(0),
                    shelf_frame: Cell::new(None),
                    shelf_pulse: containers::Pulse::new(hwnd),
                    wallpaper: crate::wallpaper::Feed::new(hwnd),
                    fatal: RefCell::new(None),
                    heartbeat_epoch: Instant::now(),
                    last_error: RefCell::new(None),
                })))
            }) {
                Ok(app) => app,
                Err(e) => {
                    let _ = DestroyWindow(hwnd);
                    return Err(e);
                }
            };
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*app.0 as *const Surface) as isize);
            if !app.activity.initialize(&*app)? {
                app.take_fatal()?;
                return Err("窗口已关闭".into());
            }
            if layered {
                app.paint(None)?;
                if let Some(permit) = &app.trial {
                    permit.verify_frame(&mut app.state.borrow_mut(), "popup")?;
                }
            }
            Ok(app)
        }
    }

    pub(crate) fn run_interactive(
        items: Vec<Item>,
        source: menu::Source,
        mode: menu::Mode,
        overrides: menu::mode::Overrides,
    ) -> Result<(), Stop> {
        let window = Self::interactive(items, source, mode)?;
        window
            .settings
            .start_menu(overrides.renderer, overrides.organize);
        window.run()
    }

    pub fn run(&self) -> Result<(), Stop> {
        // The guard is acquired only after the first layered frame is ready.
        // Report recovery failures before destroying the window, including
        // message-loop failures. Session::drop is the unwind fallback.
        let layer = self.state.borrow().source().layer;
        let session = if layer {
            Some(crate::live::Session::attach(self)?)
        } else {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            }
            None
        };
        self.run_session_with(session, || match &self.tray {
            Some(tray) => tray.publish(),
            None => Ok(()),
        })
    }

    // SetParent may change the child origin, clipping and DPI context. A
    // successful top-level submission alone isn't a frame in this host.
    pub(crate) fn prepare_mounted_frame(&self, parent: HWND) -> AppResult<()> {
        self.paint(None)?;
        if let Some(permit) = &self.trial {
            permit.verify_frame(&mut self.state.borrow_mut(), "mounted")?;
        }
        let expected = Layout::physical()?;
        let bounds = expected.bounds;
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let mut actual = RECT::default();
        unsafe {
            GetClientRect(parent, &mut client).map_err(error)?;
            ClientToScreen(parent, &mut origin).ok().map_err(error)?;
            GetWindowRect(self.hwnd, &mut actual).map_err(error)?;
        }
        if self.activity.closed()
            || self.state.borrow().layout != expected
            || (actual.left, actual.top, actual.right, actual.bottom)
                != (bounds.left, bounds.top, bounds.right, bounds.bottom)
            || expected.monitors.iter().any(|m| {
                m.work.left < origin.x
                    || m.work.top < origin.y
                    || m.work.right > origin.x + client.right
                    || m.work.bottom > origin.y + client.bottom
            })
        {
            return Err("挂靠首帧未覆盖工作区，未接管".into());
        }
        Ok(())
    }

    pub(crate) fn run_session(&self, session: Option<crate::live::Session>) -> Result<(), Stop> {
        self.run_session_with(session, || Ok(()))
    }

    pub(crate) fn run_session_with(
        &self,
        session: Option<crate::live::Session>,
        ready: impl FnOnce() -> AppResult<()>,
    ) -> Result<(), Stop> {
        if (self.state.borrow().source().layer || self.trial.as_ref().is_some_and(Permit::layered))
            && session.is_none()
        {
            return Err("缺少桌面恢复会话".into());
        }
        let session = session.map(Rc::new);
        self.state.borrow_mut().session = session.as_ref().map(Rc::downgrade);
        let result = ready().map_err(HostError::from).and_then(|()| unsafe {
            self.sync_wallpaper();
            let mut msg = MSG::default();
            loop {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => break Err(windows::core::Error::from_thread().to_string().into()),
                    0 => {
                        if crate::session::isolated() && self.fatal.borrow().is_some() {
                            println!(r#"{{"window":"fatal_quit","code":{}}}"#, msg.wParam.0);
                            if msg.wParam.0 != 1 {
                                break Err("异常退出码不正确".into());
                            }
                        }
                        self.take_fatal()?;
                        if msg.wParam.0 != 0 {
                            break Err(format!("窗口消息循环异常退出：{}", msg.wParam.0).into());
                        }
                        if let Some(session) = &session
                            && !session.exit_requested()?
                            && let Some(permit) = &self.trial
                        {
                            permit.observe(self.hwnd)?;
                        }
                        break Ok(());
                    }
                    _ => {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        });
        if self.trial.is_some() {
            self.trial_observation("exit");
        }
        if let Some(session) = session {
            self.begin_close();
            self.revoke();
            let shield = self.trial.as_ref().filter(|t| t.check_shield()).map(|_| {
                let input = self.state.borrow().items()[0].source.clone();
                self.controller.verify_shield(&input)
            });
            let recovery = session.shutdown();
            if self.trial.is_some() {
                self.controller.revoke();
            }
            if let Some(check) = shield {
                check?;
                if unsafe { IsWindowVisible(self.hwnd) }.as_bool()
                    || !unsafe { windows::Win32::System::Ole::RevokeDragDrop(self.hwnd) }
                        .is_err_and(|e| e.code() == DRAGDROP_E_NOTREGISTERED)
                {
                    return Err("隐藏后仍保留投放注册".into());
                }
                println!(
                    r#"{{"case":"closed_shield","visible":false,"registered":false,"status":"pass"}}"#
                );
            }
            Stop::after_shutdown(result, recovery)?;
        } else {
            result?;
        }
        self.save_layout()?;
        Ok(())
    }

    pub fn check_error(&self) -> AppResult<()> {
        self.take_fatal().map_err(Into::into)
    }

    fn take_fatal(&self) -> HostResult<()> {
        self.fatal.take().map_or(Ok(()), Err)
    }
}

// The last Window may be destroyed after a successful check returned.
// Carry shutdown errors back to the owner of this STA.
thread_local! {
    static TEARDOWN_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub(crate) fn record_teardown(result: AppResult<()>) {
    if let Err(error) = result {
        TEARDOWN_ERROR.set(Some(error));
    }
}

pub(crate) fn outcome(result: AppResult<()>) -> AppResult<()> {
    result.and(teardown())
}

pub(crate) fn teardown() -> AppResult<()> {
    TEARDOWN_ERROR.take().map_or(Ok(()), Err)
}

impl Drop for Window {
    fn drop(&mut self) {
        shell::shutdown::stage("window_drop");
        self.revoke();
        shell::shutdown::stage("window_revoked");
        let worker = self.state.borrow_mut().images.stop();
        let refresh = std::mem::take(&mut self.state.borrow_mut().refresh);
        record_teardown(refresh.finish());
        if let Some(worker) = worker {
            record_teardown(shell::finish_images(worker));
        }
        shell::shutdown::stage("before_window_destroy");
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (&*self.0 as *const Surface) as isize
            {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                record_teardown(DestroyWindow(self.hwnd).map_err(error));
            }
        }
        shell::shutdown::stage("window_destroyed");
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_GETMINMAXINFO {
            let limits = &mut *(l.0 as *mut MINMAXINFO);
            limits.ptMinTrackSize = POINT { x: 320, y: 270 };
            return LRESULT(0);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Surface;
        if let Some(app) = ptr.as_ref() {
            let result = app.message(msg, w, l);
            if result.is_ok()
                && !app.activity.closed()
                && matches!(
                    msg,
                    WM_PAINT
                        | WM_ENABLE
                        | WM_SETFOCUS
                        | WM_KILLFOCUS
                        | WM_MOVE
                        | WM_WINDOWPOSCHANGED
                        | WM_SHOWWINDOW
                        | WM_SIZE
                        | WM_KEYDOWN
                        | WM_SYSKEYDOWN
                        | WM_CHAR
                        | WM_IME_CHAR
                        | WM_UNICHAR
                        | WM_MOUSEWHEEL
                        | WM_MOUSEHWHEEL
                        | WM_LBUTTONDOWN
                        | WM_LBUTTONDBLCLK
                        | WM_LBUTTONUP
                        | WM_RBUTTONDOWN
                        | WM_RBUTTONDBLCLK
                        | WM_RBUTTONUP
                        | WM_CAPTURECHANGED
                        | WM_CANCELMODE
                        | WM_CONTEXTMENU
                        | crate::accessibility::ACTION
                )
            {
                app.sync_access();
            }
            match result {
                Ok(Some(result)) => return result,
                Err(e) => {
                    app.fail(e);
                    return LRESULT(0);
                }
                Ok(None) => {}
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

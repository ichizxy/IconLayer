//! Window/model adapter. Shell calls, capture, menus and OLE all pump messages.
//! Take a snapshot of the intent, release the model borrow, then call Windows.
mod access;
mod appearance;
mod commands;
mod containers;
mod native;
mod preferences;
use preferences::Preferences;
mod input;
mod rename;
mod transfer;
mod trial;
mod typing;

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use crate::{
    AppResult, Item,
    live::trial::{Permit, tray},
    menu,
    model::{Desktop, Key, LayoutAction, LayoutRecord, Mods, Point, ReflowError, Sort},
    ole,
    render::{Background, Canvas},
    screens::Layout,
    shell::{self, Images, error},
    snapshot::{self, Bound, Entry, Source, Stamp, Watch},
};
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

// Path-bearing Shell details belong in the local dialog, not logs.
const RECOVERY_UNCONFIRMED: &str = "未能确认原图标层恢复";
pub(crate) const SHELF_WAKE: u32 = WM_APP + 0x5a6;

fn diagnostic_code(message: &str) -> &str {
    if message.starts_with(ReflowError::CAPACITY_MESSAGE) {
        return "capacity_exhausted";
    }
    for (prefix, suffix) in [(" (HRESULT(", "))"), (" (", ")")] {
        if let Some((_, tail)) = message.rsplit_once(prefix)
            && let Some(code) = tail.strip_suffix(suffix)
            && code.len() == 10
            && code.starts_with("0x")
            && code.as_bytes()[2..].iter().all(u8::is_ascii_hexdigit)
        {
            return code;
        }
    }
    if message.starts_with("项目已改变") {
        "stale_item"
    } else if message.starts_with("快捷方式目标不可用") {
        "unavailable_link"
    } else {
        "operation_failed"
    }
}

#[test]
fn shell_error_logs_only_status_codes() {
    assert_eq!(
        diagnostic_code(r"快捷方式目标不可用：C:\fixture\name.lnk (HRESULT(0x80070002))"),
        "0x80070002"
    );
    assert_eq!(
        diagnostic_code(r"C:\fixture\name.lnk (0xprivate!)"),
        "operation_failed"
    );
    assert_eq!(
        diagnostic_code("项目已改变或不可访问，请重新选择"),
        "stale_item"
    );
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Idle,
    Drag,
    Menu,
    Shelf,
    Settings,
    Open,
    File,
    Rescan,
    Display,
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

struct Press {
    right: bool,
    click: Option<Click>,
    panel: Option<crate::shelf::PanelId>,
}

enum Click {
    Open(Bound),
    Rename(Bound),
}

#[derive(Clone, Copy)]
struct Presentation {
    layered: bool,
    restricted: bool,
    dialog_owner: HWND,
}

pub struct State {
    pub items: Vec<Item>,
    pub desktop: Desktop,
    pub canvas: Canvas,
    pub images: Images,
    hwnd: HWND,
    layout: Layout,
    source: Source,
    // The pressure fixture uses the production compositor but never the
    // personal source, live session, clipboard, or incoming file operations.
    layered: bool,
    stamps: Vec<Option<Stamp>>,
    parsing: Vec<OsString>,
    generation: u64,
    last_scan: Instant,
    checkboxes: bool,
    settings_open: bool,
    shelf: Option<AppResult<containers::Session>>,
    pub single_click: bool,
    focused: bool,
    press: Option<Press>,
    rescan_at: Option<Instant>,
    refresh_requested: bool,
    pub session: Option<Weak<crate::live::Session>>,
    inbound_fixture: Option<OsString>,
    files: Rc<crate::operations::Operations>,
    samples: bool,
    drop_result: Option<transfer::DropResult>,
    external_result: Option<AppResult<crate::operations::Outcome>>,
    drop_focus: transfer::DropFocus,
    was_shown: bool,
    suspended: bool,
    revision: u64,
}

struct Listing {
    items: Vec<Item>,
    stamps: Vec<Option<Stamp>>,
    parsing: Vec<OsString>,
}

impl Listing {
    fn collect(rows: Vec<Entry>) -> Self {
        let mut result = Self {
            items: Vec::with_capacity(rows.len()),
            stamps: Vec::with_capacity(rows.len()),
            parsing: Vec::with_capacity(rows.len()),
        };
        for row in rows {
            result.items.push(row.item);
            result.stamps.push(row.version);
            result.parsing.push(row.parsing);
        }
        result
    }
    fn bindings(&self, source: &Source) -> Vec<Bound> {
        self.items
            .iter()
            .zip(&self.stamps)
            .map(|(i, v)| source.bind(i, *v))
            .collect()
    }
}

impl State {
    fn new(
        hwnd: HWND,
        initial: Vec<Item>,
        mut source: Source,
        layout: Layout,
        record: Option<LayoutRecord>,
        samples: bool,
        presentation: Presentation,
    ) -> AppResult<Self> {
        let Presentation {
            layered,
            restricted,
            dialog_owner,
        } = presentation;
        let layer = source.layer;
        let mut rows = source.initial(initial)?;
        if layered && !layer {
            rows.sort_by_cached_key(|r| (r.item.name.to_lowercase(), r.item.source.clone()));
        }
        let (checkboxes, thumbnails) = if layer {
            shell::live_preferences()
        } else {
            (true, true)
        };
        let (list, desktop) = if layer {
            Listing::native_desktop(
                rows,
                &mut source,
                &shell::native::read()?,
                &layout,
                checkboxes,
                restricted,
            )?
        } else {
            let list = Listing::collect(rows);
            let view = record.as_ref().map(LayoutRecord::view).unwrap_or_default();
            let mut desktop = Desktop::listed(list.rows(&source, samples, true), view);
            layout.reflow(&list.items, checkboxes, &mut desktop)?;
            if let Some(record) = record {
                desktop.restore(&record)?;
            }
            (list, desktop)
        };
        let mut canvas = Canvas::new(layout.bounds, background(layered))?;
        canvas.contrast = crate::render::Contrast::detect();
        let mut images = match (restricted, layer) {
            (true, false) => Images::stock()?,
            (true, true) => Images::review(list.bindings(&source), thumbnails)?,
            (false, _) => Images::bound(list.bindings(&source), thumbnails)?,
        };
        if layer {
            images.watch_bin(restricted);
        }
        Ok(Self {
            source,
            layered,
            stamps: list.stamps,
            parsing: list.parsing,
            generation: 1,
            last_scan: Instant::now(),
            hwnd,
            items: list.items,
            desktop,
            canvas,
            images,
            layout,
            checkboxes,
            settings_open: false,
            shelf: None,
            single_click: !restricted && shell::single_click(),
            focused: false,
            press: None,
            rescan_at: None,
            refresh_requested: false,
            session: None,
            inbound_fixture: None,
            files: Rc::new(crate::operations::Operations::new(
                dialog_owner,
                layer && !restricted,
            )?),
            samples,
            drop_result: None,
            external_result: None,
            drop_focus: Default::default(),
            was_shown: false,
            suspended: false,
            revision: 0,
        })
    }

    fn point(&self, client: Point) -> Point {
        Point {
            x: client.x + self.layout.bounds.left,
            y: client.y + self.layout.bounds.top,
        }
    }

    fn selection(&self) -> Vec<OsString> {
        self.desktop
            .selection()
            .map(|id| self.items[id].source.clone())
            .collect()
    }

    pub fn placeholder(&self, id: usize) -> bool {
        self.source
            .placeholder(&self.items[id].source, self.stamps[id])
    }

    pub(crate) fn bind(&self, id: usize) -> Bound {
        self.source.bind(&self.items[id], self.stamps[id])
    }

    pub(crate) fn root(&self) -> Bound {
        self.source.root.clone()
    }

    pub(crate) fn sync_status(&self) -> (u64, bool) {
        (self.generation, self.source.incomplete())
    }

    fn targets(&self) -> Vec<Bound> {
        self.desktop.selection().map(|id| self.bind(id)).collect()
    }

    fn session(&self) -> AppResult<Option<Rc<crate::live::Session>>> {
        self.session
            .as_ref()
            .map(|weak| weak.upgrade().ok_or_else(|| "图标会话已结束".to_string()))
            .transpose()
    }

    fn schedule(&mut self) {
        self.rescan_at
            .get_or_insert_with(|| Instant::now() + Duration::from_millis(150));
    }

    pub fn rescan_pending(&self) -> bool {
        self.rescan_at.is_some()
    }

    fn refresh_visuals(&mut self, same_rows: bool, thumbnails: Option<bool>) -> AppResult<()> {
        // A relist already measured all rows. With an unchanged catalog the
        // configured font can be identical while its Windows defaults changed.
        if same_rows {
            self.layout.refresh_labels(&self.items, &mut self.desktop)?;
        }
        self.canvas.refresh_labels();
        self.images.refresh(thumbnails);
        Ok(())
    }

    pub fn resize(&mut self, layout: Layout) -> AppResult<()> {
        if self.layout == layout {
            return Ok(());
        }
        let mut replacement = Canvas::new(layout.bounds, background(self.layered))?;
        replacement.contrast = self.canvas.contrast;
        replacement.label_style = self.canvas.label_style;
        self.desktop.cancel();
        self.press = None;
        layout.reflow(&self.items, self.checkboxes, &mut self.desktop)?;
        self.canvas = replacement;
        self.layout = layout;
        Ok(())
    }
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
    pub menu_mode: Cell<menu::Mode>,
    settings: crate::settings::Session,
    preview_view: shell::view::Preview,
    pub state: Rc<RefCell<State>>,
    pub controller: ole::Controller,
    pub(crate) files: Rc<crate::operations::Operations>,
    watch: RefCell<Option<Watch>>,
    mode: Cell<Mode>,
    closed: Cell<bool>,
    clipboard_dirty: Cell<bool>,
    wheel: Cell<i32>,
    shelf_frame: Cell<Option<Instant>>,
    shelf_pulse: containers::Pulse,
    preferences: RefCell<Option<Preferences>>,
    fatal: RefCell<Option<String>>,
    observed: Cell<Instant>,
    pub last_error: RefCell<Option<String>>,
}

impl Surface {
    fn dialog_owner(&self) -> HWND {
        self.tray.as_ref().map_or(self.hwnd, tray::Tray::owner)
    }

    fn paint(&self, target: Option<HDC>) -> AppResult<()> {
        let (layer, r, dc, width, height, sample) = {
            let mut state = self.state.borrow_mut();
            let sample = (state.layered && !state.source.layer && target.is_none())
                .then(|| (Instant::now(), state.generation));
            let State {
                canvas,
                desktop,
                images,
                focused,
                layered,
                ..
            } = &mut *state;
            images.poll();
            canvas.draw(desktop, images, *focused)?;
            desktop.painted_caption = canvas.caption().map(|c| (c.id, c.rect));
            let buf = &canvas.dib;
            (*layered, canvas.bounds, buf.dc, buf.w, buf.h, sample)
        };
        // OLE feedback can invalidate the HWND directly, bypassing redraw().
        self.schedule_shelf();
        unsafe {
            if layer && target.is_none() {
                let dest = crate::live::layer_destination(
                    self.hwnd,
                    POINT {
                        x: r.left,
                        y: r.top,
                    },
                )?;
                let blend = BLENDFUNCTION {
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                    ..Default::default()
                };
                let submit = sample.map(|_| Instant::now());
                UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&dest),
                    Some(&SIZE {
                        cx: width,
                        cy: height,
                    }),
                    Some(dc),
                    Some(&POINT::default()),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .map_err(error)?;
                if let (Some((started, generation)), Some(submit)) = (sample, submit) {
                    crate::check::perf::submitted(started, submit, generation, dc);
                }
            } else if let Some(dest) = target {
                BitBlt(dest, 0, 0, width, height, Some(dc), 0, 0, SRCCOPY).map_err(error)?;
            }
        }
        Ok(())
    }

    fn redraw(&self) {
        self.schedule_shelf();
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn resize(&self, layout: Layout) -> AppResult<()> {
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
        self.state.borrow().source.check_redirect(false, target)
    }

    pub(crate) fn check_public_redirect(&self, target: Option<&std::path::Path>) -> AppResult<()> {
        self.state.borrow().source.check_redirect(true, target)
    }

    pub(crate) fn check_drop_watch(&self) -> AppResult<()> {
        if !crate::check::isolated() || self.state.borrow().source.layer {
            return Err("仅限隔离窗口测试".into());
        }
        drop(self.watch.take());
        Ok(())
    }

    pub(crate) fn check_watch_ready(&self) -> bool {
        self.watch
            .borrow()
            .as_ref()
            .is_some_and(|watch| !watch.incomplete(&self.state.borrow().source))
    }

    fn rescan(&self, force: bool) -> AppResult<()> {
        if force {
            self.state.borrow_mut().refresh_requested = true;
        }
        self.rescan_after(force, None)
    }

    fn rescan_after(
        &self,
        force: bool,
        outcome: Option<&crate::operations::Outcome>,
    ) -> AppResult<()> {
        let (mut source, revision, previous, timing, refresh) = {
            let mut s = self.state.borrow_mut();
            if s.press.is_some() || self.controller.active() {
                s.schedule();
                return Ok(());
            }
            let refresh = std::mem::take(&mut s.refresh_requested);
            let previous = (!force
                && !refresh
                && !s.source.incomplete()
                && self
                    .watch
                    .borrow()
                    .as_ref()
                    .is_some_and(|watch| !watch.incomplete(&s.source)))
            .then(|| {
                s.items
                    .iter()
                    .zip(&s.stamps)
                    .filter_map(|(item, stamp)| stamp.map(|v| (item.source.clone(), v)))
                    .collect()
            });
            let timing =
                (s.layered && !s.source.layer).then(|| (s.rescan_at.is_some(), Instant::now()));
            s.rescan_at = None;
            (s.source.clone(), s.revision, previous, timing, refresh)
        };
        let force = force || refresh;
        let thumbnails = (refresh && source.layer && !crate::check::isolated())
            .then(|| shell::live_preferences().1);
        // Shell enumeration and registration may pump messages. Do not
        // borrow the model while making either call.
        let mut rows = match previous {
            Some(previous) => source.reconcile(&previous),
            None => source.read(),
        };
        if let Some((event, start)) = timing {
            crate::check::perf::scanned(event, start.elapsed());
        }
        // Retire invalid history before merging offline rows, even when
        // the rendered model is unchanged. A later namesake cannot revive it.
        self.files.observe_history(&rows);
        let changed = source.origin_changed(&self.state.borrow().source);
        if changed || !self.check_watch_ready() || force && source.incomplete() {
            let replacement = Watch::new(self.hwnd, &source);
            if !self.closed.get() {
                drop(self.watch.replace(Some(replacement)));
            }
        }
        let mut s = self.state.borrow_mut();
        if self.closed.get()
            || s.revision != revision
            || s.press.is_some()
            || self.controller.active()
        {
            s.refresh_requested |= refresh;
            s.schedule();
            return Ok(());
        }
        s.last_scan = Instant::now();
        let order: std::collections::HashMap<_, _> = s
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| (&item.source, i))
            .collect();
        if source.incomplete() {
            // A disconnected provider says nothing about deletion. Keep
            // only its own last trusted rows and block their actions.
            rows.retain(|r| {
                !source.disconnected(&r.item.source) || !order.contains_key(&r.item.source)
            });
            for (id, item) in s
                .items
                .iter()
                .enumerate()
                .filter(|(_, i)| source.disconnected(&i.source))
            {
                rows.push(Entry {
                    item: item.clone(),
                    version: s.stamps[id],
                    parsing: s.parsing[id].clone(),
                });
            }
            source.unique(&mut rows);
        }
        rows.sort_by_key(|r| order.get(&r.item.source).copied().unwrap_or(usize::MAX));
        let list = Listing::collect(rows);
        if !changed && list.items == s.items && list.stamps == s.stamps && list.parsing == s.parsing
        {
            if refresh {
                s.refresh_visuals(true, thumbnails)?;
            }
            s.images.rescan_bin(force);
            drop(s);
            if refresh {
                self.redraw();
            }
            return Ok(());
        }
        let mut mapping = snapshot::mapping(&s.items, &s.stamps, &list.items, &list.stamps);
        if changed {
            for (id, prior) in mapping.iter_mut().enumerate() {
                let Some(prev) = *prior else { continue };
                let before = std::path::Path::new(&s.items[prev].source).parent();
                let after = std::path::Path::new(&list.items[id].source).parent();
                // Redirection is not a rename, even when two roots
                // happen to expose a hard link to the same leaf.
                if before != after {
                    *prior = None;
                }
            }
        }
        let mut next = s
            .desktop
            .relisted(list.rows(&source, s.samples, false), &mapping)?;
        if let Err(error) = s.layout.reflow(&list.items, s.checkboxes, &mut next) {
            drop(s);
            // A stale generation must not stay interactive. This one path
            // covers background scans, F5 and rescans after a disk commit.
            if let ReflowError::Capacity { .. } = error {
                let mut reason = String::from(error);
                if let Some(outcome) = outcome {
                    reason.push('；');
                    reason.push_str(&Self::file_summary(outcome));
                } else if self.mode.get() != Mode::Rescan {
                    reason.push_str("，请先核对文件变动");
                }
                self.fail(reason.clone());
                return Err(reason);
            }
            return Err(error.into());
        }
        s.desktop.replace(next, &mapping)?;
        let images = mapping
            .iter()
            .enumerate()
            .map(|(id, old)| old.filter(|&prev| s.parsing[prev] == list.parsing[id]))
            .collect::<Vec<_>>();
        s.images.replace(list.bindings(&source), &images);
        if refresh {
            s.refresh_visuals(false, thumbnails)?;
        }
        s.images.rescan_bin(force);
        s.items = list.items;
        s.stamps = list.stamps;
        s.parsing = list.parsing;
        s.source = source;
        s.generation = s.generation.wrapping_add(1);
        let generation = s.generation;
        drop(s);
        self.access.remap(generation, &mapping);
        self.typing.take();
        self.refresh_cut();
        self.redraw();
        self.sync_access();
        Ok(())
    }

    fn perform(&self, mode: Mode, operation: impl FnOnce() -> AppResult<()>) {
        if self.mode.get() != Mode::Idle || self.closed.get() {
            return;
        }
        self.mode.set(mode);
        self.last_error.take();
        let result = operation();
        if let Err(message) = result {
            if crate::check::isolated() {
                eprintln!("Shell: isolated operation refused");
            } else {
                eprintln!("operation={mode:?} code={}", diagnostic_code(&message));
            }
            unsafe {
                if mode != Mode::Rescan
                    && !self.closed.get()
                    && !crate::check::isolated()
                    && IsWindowVisible(self.hwnd).as_bool()
                {
                    MessageBoxW(
                        Some(self.dialog_owner()),
                        &HSTRING::from(&message),
                        w!("无法完成操作"),
                        MB_ICONWARNING | MB_OK,
                    );
                }
            }
            self.last_error.replace(Some(message));
        }
        self.mode.set(Mode::Idle);
        if self.closed.get() {
            return;
        }
        if matches!(mode, Mode::Menu | Mode::Drag | Mode::Open) {
            self.state.borrow_mut().schedule();
        }
        // rescan() invalidates on a committed generation. A periodic scan
        // that found no changes must not schedule an entire layered frame.
        if mode != Mode::Rescan {
            self.redraw();
        }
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
            state.desktop.cancel();
            state.desktop.sync_board();
            state.press.take().is_some()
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
    fn fail(&self, reason: String) {
        if self.fatal.borrow().is_some() {
            return;
        }
        self.fatal.replace(Some(reason));
        self.closed.set(true);
        self.stop_shelf();
        self.state.borrow_mut().suspended = true;
        self.access.close();
        self.invalidate_operation();
        unsafe { PostQuitMessage(1) };
    }

    fn invalidate_operation(&self) {
        self.pending_rename.take();
        {
            let mut s = self.state.borrow_mut();
            s.revision = s.revision.wrapping_add(1);
        }
        self.cancel();
        if matches!(self.mode.get(), Mode::Menu | Mode::Drag) || tray::tracking(self.hwnd) {
            unsafe {
                let _ = EndMenu();
            }
        }
    }

    fn check_operation(&self, revision: u64) -> AppResult<()> {
        use ole::Host;
        if self.trial.is_some()
            || self.closed.get()
            || self.state.borrow().revision != revision
            || !self.state.can_commit()
        {
            return Err("窗口、图标宿主或屏幕已改变，已取消操作".into());
        }
        Ok(())
    }

    // Child windows do not always see WM_DISPLAYCHANGE. This timer also runs
    // in the OLE/menu modal loops, unlike the outer GetMessage.
    fn observe(&self) -> AppResult<()> {
        if self.observed.get().elapsed() < Duration::from_millis(250) || self.closed.get() {
            return Ok(());
        }
        self.observed.set(Instant::now());
        if let Some(trial) = &self.trial {
            trial.verify()?;
            if trial.layered() && self.state.borrow().layout != Layout::physical()? {
                return Err("屏幕变化，已停止试验".into());
            }
        }
        self.observe_session()
    }

    fn observe_session(&self) -> AppResult<()> {
        let session = self.state.borrow().session()?;
        if let Some(guard) = session {
            let mut submitted = false;
            if self.trial.is_none() && self.state.borrow().source.layer {
                let layout = Layout::physical()?;
                let previous = {
                    let s = self.state.borrow();
                    (s.layout != layout).then_some(s.layout.bounds)
                };
                if let Some(before) = previous
                    && guard.can_reframe(before, layout.bounds)
                {
                    self.submit_display(layout)?;
                    submitted = true;
                }
            }
            // Only the post-submit, strictly covered frame can resume input.
            if guard.exit_requested()? {
                self.closed.set(true);
                self.stop_shelf();
                self.state.borrow_mut().suspended = true;
                self.invalidate_operation();
                unsafe { PostQuitMessage(0) };
                return Ok(());
            }
            if let Some(trial) = &self.trial {
                trial.observe(self.hwnd)?;
            } else if submitted && !self.closed.get() {
                self.state.borrow_mut().suspended = false;
                self.schedule_shelf();
                self.sync_access();
            }
        }
        Ok(())
    }

    // Invalidating the client alone leaves the old HWND size until WM_PAINT.
    // Block OLE, UIA and re-entrant input while cancelling the old gesture
    // and synchronously submitting the new layered bitmap. The caller must
    // confirm the binding again before clearing suspended.
    pub(crate) fn submit_display(&self, layout: Layout) -> AppResult<()> {
        self.state.borrow_mut().suspended = true;
        self.stop_shelf();
        self.invalidate_operation();
        let prior = self.mode.replace(Mode::Display);
        let result = (|| {
            self.state.borrow_mut().resize(layout)?;
            self.refresh_cut();
            self.paint(None)
        })();
        self.mode.set(prior);
        result
    }

    fn revoke(&self) {
        self.stop_shelf();
        self.state.borrow_mut().suspended = true;
        self.closed.set(true);
        self.access.close();
        if self.trial.is_none() && self.state.borrow().source.layer {
            let _ = unsafe {
                windows::Win32::System::DataExchange::RemoveClipboardFormatListener(self.hwnd)
            };
        }
        self.preview_view.close();
        self.controller.revoke();
        drop(self.watch.take());
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<Option<LRESULT>> {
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
                    self.closed.set(true);
                    self.stop_shelf();
                    self.state.borrow_mut().suspended = true;
                    self.access.close();
                    self.invalidate_operation();
                    if msg == WM_DESTROY {
                        self.revoke();
                    }
                    PostQuitMessage(0);
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                    return Ok(None);
                }
                WM_SHOWWINDOW => {
                    {
                        let mut s = self.state.borrow_mut();
                        s.was_shown |= w.0 != 0;
                        s.suspended =
                            self.closed.get() || w.0 == 0 || self.mode.get() == Mode::Display;
                    }
                    if w.0 == 0 {
                        self.invalidate_operation();
                    }
                    self.schedule_shelf();
                    return Ok(None);
                }
                WM_ERASEBKGND => return Ok(Some(LRESULT(1))),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(self.hwnd, &mut ps);
                    let layer = self.state.borrow().layered;
                    let result = self.paint((!layer).then_some(dc));
                    let _ = EndPaint(self.hwnd, &ps);
                    result?;
                }
                WM_PRINTCLIENT => self.paint(Some(HDC(w.0 as _)))?,
                snapshot::CHANGED => {
                    snapshot::acknowledge(w, l);
                    self.state.borrow_mut().schedule();
                }
                WM_CLIPBOARDUPDATE if !self.closed.get() => {
                    // Clipboard notifications can re-enter a Shell modal loop.
                    // Do not inspect ownership or borrow the model in that stack.
                    self.clipboard_dirty.set(true);
                }
                SHELF_WAKE if w.0 == containers::FRAME_TIMER => {
                    if self.shelf_pulse.take() {
                        self.advance_shelf();
                    }
                }
                WM_TIMER if w.0 == containers::FRAME_TIMER => self.advance_shelf(),
                WM_TIMER if w.0 == 1 => {
                    if self.mode.get() == Mode::Display {
                        return Ok(Some(LRESULT(0)));
                    }
                    self.observe()?;
                    if self.shelf_pulse.missed() {
                        self.schedule_shelf();
                    }
                    if self.mode.get() == Mode::Idle && !self.closed.get() {
                        self.finish_external_drop();
                        self.save_layout()?;
                        self.confirm_pending_rename();
                    }
                    if self.mode.get() == Mode::Idle
                        && self.clipboard_dirty.replace(false)
                        && !self.closed.get()
                        && self.state.borrow().source.layer
                    {
                        self.mode.set(Mode::File);
                        self.files.ownership_changed();
                        self.refresh_cut();
                        self.mode.set(Mode::Idle);
                    }
                    if self.watch.borrow_mut().as_mut().is_some_and(Watch::changed) {
                        self.state.borrow_mut().schedule();
                    }
                    let (images, due) = {
                        let mut state = self.state.borrow_mut();
                        (
                            state.images.poll(),
                            state.press.is_none()
                                && (state.rescan_at.is_some_and(|t| Instant::now() >= t)
                                    || state.last_scan.elapsed()
                                        >= Duration::from_millis(
                                            if state.source.incomplete()
                                                || self.watch.borrow().is_none()
                                            {
                                                900
                                            } else {
                                                2500
                                            },
                                        )),
                        )
                    };
                    if images {
                        self.redraw();
                    }
                    if due && !self.controller.active() {
                        self.perform(Mode::Rescan, || self.rescan(false));
                    }
                }
                WM_SYSCOLORCHANGE
                | WM_SETTINGCHANGE
                | WM_FONTCHANGE
                | WM_THEMECHANGED
                | tray::SYSTEM_CHANGE => {
                    let contrast = crate::render::Contrast::detect();
                    {
                        // Broadcasts can arrive in a Shell modal loop. Coalesce
                        // them and apply the new metrics once input is idle.
                        let mut s = self.state.borrow_mut();
                        s.canvas.contrast = contrast;
                        s.refresh_requested = true;
                        s.schedule();
                    }
                    if matches!(msg, WM_SETTINGCHANGE | tray::SYSTEM_CHANGE) {
                        return self.settings_changed(WM_SETTINGCHANGE, LPARAM(0));
                    }
                }
                WM_SIZE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                    return self.settings_changed(msg, l);
                }
                _ => return self.input(msg, w, l),
            }
        }
        Ok(Some(LRESULT(0)))
    }

    fn settings_changed(&self, msg: u32, l: LPARAM) -> AppResult<Option<LRESULT>> {
        unsafe {
            // A monitor can disappear while the preview keeps the
            // same client rectangle. Never reuse its menu session.
            if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED)
                && (matches!(self.mode.get(), Mode::Menu | Mode::Settings | Mode::Shelf)
                    || self
                        .state
                        .borrow()
                        .press
                        .as_ref()
                        .is_some_and(|p| p.panel.is_some()))
            {
                self.invalidate_operation();
            }
            let layer = self.state.borrow().layered;
            if msg == WM_SETTINGCHANGE && !crate::check::isolated() {
                let single_click = shell::single_click();
                self.state.borrow_mut().single_click = single_click;
                self.update_shelf_motion();
            }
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
            if layer {
                // UpdateLayeredWindow itself can synchronously send WM_SIZE.
                if !self.closed.get() && self.mode.get() != Mode::Display {
                    let mounted = {
                        let s = self.state.borrow();
                        self.trial.is_none() && s.source.layer && s.session.is_some()
                    };
                    if mounted {
                        self.observe_session()?;
                    } else {
                        self.resize(Layout::physical()?)?;
                    }
                }
            } else if !IsIconic(self.hwnd).as_bool() {
                let layout = Layout::preview(self.hwnd)?;
                if layout.bounds.right > 0 && layout.bounds.bottom > 0 {
                    self.resize(layout)?;
                }
            }
        }
        Ok(Some(LRESULT(0)))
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

impl Window {
    pub fn new(items: Vec<Item>, layer: bool) -> AppResult<Self> {
        let source = Source::new(&items, layer)?;
        Self::create(items, source, None, !layer && !crate::check::isolated())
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
    }

    fn create(
        items: Vec<Item>,
        source: Source,
        start: Option<(Preferences, Option<LayoutRecord>)>,
        samples: bool,
    ) -> AppResult<Self> {
        let layered = source.layer;
        Self::build(items, source, start, samples, layered, None, false)
    }

    pub(crate) fn check_layer(
        primary: &std::path::Path,
        public: &std::path::Path,
    ) -> AppResult<Self> {
        let source = Source::isolated(primary, public, Vec::new())?;
        Self::build(Vec::new(), source, None, false, true, None, false)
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
    }

    fn build(
        items: Vec<Item>,
        source: Source,
        start: Option<(Preferences, Option<LayoutRecord>)>,
        samples: bool,
        layered: bool,
        mut trial: Option<Permit>,
        copy_fixture: bool,
    ) -> AppResult<Self> {
        let layer = source.layer;
        let restricted = trial.is_some() || copy_fixture;
        if copy_fixture && (trial.is_some() || !crate::check::isolated()) {
            return Err("投放夹具仅允许独立检查".into());
        }
        let controls = Controls::resolve(trial.as_ref().map(Permit::real_icons), copy_fixture);
        let review = controls == Controls::Review;
        if restricted && (layer != review || start.is_some() || samples)
            || review && (!layered || !items.is_empty() || crate::check::isolated())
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
                return Err(windows::core::Error::from_thread().to_string());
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
            let app = match layout.and_then(|l| {
                let tray = (layer && !restricted)
                    .then(|| tray::Tray::new(hwnd, tray::Purpose::Daily))
                    .transpose()?;
                let dialog_owner = tray.as_ref().map_or(hwnd, tray::Tray::owner);
                let (preferences, record) = match start {
                    Some((prefs, record)) => (Some(prefs), record),
                    None => (None, None),
                };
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
                if controls == Controls::Interactive && layer && !restricted && state.files.live() {
                    state.start_shelf();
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
                let mode = settings.current().mode;
                let state = Rc::new(RefCell::new(state));
                let source = state.borrow().source.clone();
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
                    menu_mode: Cell::new(mode),
                    settings,
                    preview_view: Default::default(),
                    state,
                    controller,
                    files,
                    watch: RefCell::new(watch),
                    mode: Cell::new(Mode::Idle),
                    closed: Cell::new(false),
                    clipboard_dirty: Cell::new(false),
                    preferences: RefCell::new(preferences),
                    wheel: Cell::new(0),
                    shelf_frame: Cell::new(None),
                    shelf_pulse: containers::Pulse::new(hwnd),
                    fatal: RefCell::new(None),
                    observed: Cell::new(Instant::now()),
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
            if SetTimer(Some(hwnd), 1, 60, None) == 0 {
                return Err("无法启动窗口计时器".into());
            }
            if layer && !restricted {
                windows::Win32::System::DataExchange::AddClipboardFormatListener(hwnd)
                    .map_err(error)?;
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
    ) -> AppResult<()> {
        let result = Self::interactive(items, source).and_then(|app| {
            app.menu_mode.set(mode);
            app.settings.start_view(mode, app.settings.current().size);
            app.run()
        });
        // Report once, after any recovery and window teardown. Never imply
        // that a file action was rolled back or should be repeated.
        if let Err(reason) = &result {
            let message = if reason.starts_with(ReflowError::CAPACITY_MESSAGE) {
                format!("{reason}。请扩大工作区或减少项目后重新启动。")
            } else if reason.starts_with(RECOVERY_UNCONFIRMED) {
                format!("{reason}。请先核实系统图标状态。")
            } else {
                return result;
            };
            unsafe {
                MessageBoxW(
                    None,
                    &HSTRING::from(message),
                    w!("图标层已停止"),
                    MB_ICONWARNING | MB_OK,
                );
            }
        }
        result
    }

    pub fn run(&self) -> AppResult<()> {
        // The guard is acquired only after the first layered frame is ready.
        // Report recovery failures before destroying the window, including
        // message-loop failures. Session::drop is the unwind fallback.
        let layer = self.state.borrow().source.layer;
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
        if self.closed.get()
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

    pub(crate) fn run_session(&self, session: Option<crate::live::Session>) -> AppResult<()> {
        self.run_session_with(session, || Ok(()))
    }

    pub(crate) fn run_session_with(
        &self,
        session: Option<crate::live::Session>,
        ready: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        if (self.state.borrow().source.layer || self.trial.as_ref().is_some_and(Permit::layered))
            && session.is_none()
        {
            return Err("缺少桌面恢复会话".into());
        }
        let session = session.map(Rc::new);
        self.state.borrow_mut().session = session.as_ref().map(Rc::downgrade);
        let result = ready().and_then(|()| unsafe {
            let mut msg = MSG::default();
            loop {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => break Err(windows::core::Error::from_thread().to_string()),
                    0 => {
                        if crate::check::isolated() && self.fatal.borrow().is_some() {
                            println!(r#"{{"window":"fatal_quit","code":{}}}"#, msg.wParam.0);
                            if msg.wParam.0 != 1 {
                                break Err("异常退出码不正确".into());
                            }
                        }
                        self.check_error()?;
                        if msg.wParam.0 != 0 {
                            break Err(format!("窗口消息循环异常退出：{}", msg.wParam.0));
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
            self.closed.set(true);
            self.invalidate_operation();
            self.revoke();
            let shield = self.trial.as_ref().filter(|t| t.check_shield()).map(|_| {
                let input = self.state.borrow().items[0].source.clone();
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
            if let Err(reason) = &result
                && reason.starts_with(ReflowError::CAPACITY_MESSAGE)
            {
                return Err(match recovery {
                    Ok(()) => format!("{reason}；原图标层已恢复"),
                    Err(error) => format!("{RECOVERY_UNCONFIRMED}：{error}。{reason}"),
                });
            }
            recovery?;
        }
        result?;
        self.save_layout().map(|_| ())
    }

    pub fn check_error(&self) -> AppResult<()> {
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
    result.and(TEARDOWN_ERROR.take().map_or(Ok(()), Err))
}

impl Drop for Window {
    fn drop(&mut self) {
        crate::check::sync_stage("window_drop");
        self.revoke();
        crate::check::sync_stage("window_revoked");
        let worker = self.state.borrow_mut().images.stop();
        if let Some(worker) = worker {
            record_teardown(shell::finish_images(worker));
        }
        crate::check::sync_stage("before_window_destroy");
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (&*self.0 as *const Surface) as isize
            {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                record_teardown(DestroyWindow(self.hwnd).map_err(error));
            }
        }
        crate::check::sync_stage("window_destroyed");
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
                && !app.closed.get()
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

use super::*;
use crate::{
    operations::{Command, Outcome},
    pixels::Image,
};
use file_policy::{
    completion::{Completion, DropProgress},
    drag::{Focus, Recipient},
};
use ole::{Hit, Host};
use windows::Win32::System::{
    Ole::MK_ALT,
    SystemServices::{MK_CONTROL, MK_SHIFT, MODIFIERKEYS_FLAGS},
};

pub(super) enum DropResult {
    ShelfError(String),
    Erase(HostResult<Outcome>),
    Create(HostResult<Outcome>, Option<Vec<Point>>),
}

#[derive(Default)]
pub(super) struct DropFocus {
    phase: Focus,
}

impl DropFocus {
    pub(super) fn regained(&mut self) {
        self.phase.regained();
    }

    pub(super) fn own_modal(&mut self, msg: u32, next: HWND, owner: HWND) -> bool {
        if self.phase == Focus::Inactive {
            return false;
        }
        if msg == WM_CANCELMODE {
            return self.phase.disabling();
        }
        if msg != WM_KILLFOCUS {
            return false;
        }
        let recipient = if next.is_invalid() {
            Recipient::None
        } else {
            let dialog = unsafe { GetAncestor(next, GA_ROOT) };
            if !dialog.is_invalid()
                && unsafe { GetWindow(dialog, GW_OWNER) }.is_ok_and(|hwnd| hwnd == owner)
            {
                Recipient::Owned
            } else {
                Recipient::Foreign
            }
        };
        self.phase.lost_to(recipient)
    }
}

enum FileDrop<'a> {
    Erase {
        external: Option<&'a [Bound]>,
        permanent: bool,
    },
    Create {
        client: Point,
        link: bool,
    },
}
impl State {
    pub(super) fn session_valid(&self) -> bool {
        match self.session() {
            Ok(Some(session)) => session.check().is_ok(),
            Ok(None) => !self.source().layer,
            Err(_) => false,
        }
    }

    pub(super) fn layout_up(&mut self, point: Point) {
        let previous = self.desktop.revision();
        self.desktop.up(point);
        if self.desktop.revision() != previous {
            self.files.clear_history();
        }
    }
}
impl Host for RefCell<State> {
    fn available(&self) -> bool {
        let Ok(s) = self.try_borrow() else {
            return false;
        };
        !s.suspended
            && !s.settings_open
            && (!s.was_shown || unsafe { IsWindowVisible(s.hwnd) }.as_bool())
            && s.session_valid()
    }

    fn can_commit(&self) -> bool {
        if !self.available() {
            return false;
        }
        let (lease, layout, sources) = {
            let s = self.borrow();
            let sources = s.browser.outgoing.clone().or_else(|| {
                s.desktop.dragging().then(|| {
                    s.desktop
                        .selection()
                        .filter(|&id| !s.placeholder(id))
                        .map(|id| s.bind(id))
                        .collect::<Vec<_>>()
                })
            });
            let Ok(lease) = s.session() else { return false };
            (lease, s.source().layer.then(|| s.layout.clone()), sources)
        };
        if sources.is_some_and(|items| items.iter().any(|i| !i.valid())) {
            return false;
        }
        if let Some(expected) = layout
            && (lease.is_none() || !Layout::physical().is_ok_and(|now| now == expected))
        {
            return false;
        }
        lease.is_none_or(|guard| guard.check().is_ok())
    }

    fn hit(&self, client: Point, internal: bool) -> Hit {
        let Ok(s) = self.try_borrow() else {
            return Hit::Reject;
        };
        let point = s.point(client);
        if !s.desktop.in_work_area(point)
            || (internal && !s.desktop.dragging() && s.browser.outgoing.is_none())
        {
            return Hit::Reject;
        }
        let board = &s.desktop.board;
        if board.enabled() && s.desktop.view().visible {
            if let Some(hit) = s.directory_drop(point) {
                return if s.source().layer && s.files.live() {
                    hit
                } else {
                    Hit::Reject
                };
            }
            if s.browser.outgoing.is_some() && board.hit(point).is_some() {
                return Hit::Reject;
            }
            // The entire panel is a logical target, including occupied slots.
            // Never fall through to a folder, the bin or the desktop root.
            if internal && s.desktop.shelf_drag(point) {
                if s.desktop.selection().any(|id| s.placeholder(id)) {
                    return Hit::Reject;
                }
                return Hit::Shelf {
                    revision: board.revision(),
                    target: board.drop_target(point),
                };
            }
            if board.hit(point).is_some() {
                return Hit::Reject;
            }
        }
        // Never accept an external file in the disposable preview: a native
        // move there could otherwise consume an unrelated user's original.
        let hit = s.desktop.hit(point);
        if !internal && !s.source().layer {
            let target = hit.map_or(&s.source().dir, |id| &s.items()[id].source);
            if !crate::session::isolated()
                || s.was_shown
                || s.inbound_fixture.as_ref() != Some(target)
            {
                return Hit::Reject;
            }
        }
        match hit {
            Some(id)
                if internal
                    && s.browser.outgoing.is_none()
                    && s.desktop.selection().any(|i| i == id) =>
            {
                Hit::Layout
            }
            Some(id) => {
                let item = s.bind(id);
                drop(s);
                if item.valid() {
                    Hit::Shell(item.source)
                } else {
                    Hit::Reject
                }
            }
            None if internal && s.browser.outgoing.is_none() => Hit::Layout,
            None => {
                let root = s.root();
                let matches =
                    root.source == s.source().dir && root.version.is_some_and(|v| v.is_directory());
                drop(s);
                if matches && root.valid() {
                    Hit::Root(root)
                } else {
                    Hit::Reject
                }
            }
        }
    }

    fn edge_drop_origin(&self, client: Point) -> Option<crate::model::board::Insertion> {
        let s = self.try_borrow().ok()?;
        s.desktop.board.edge_drop_origin(s.point(client))
    }

    fn feedback(&self, client: Option<Point>, internal: bool) {
        if let Ok(mut s) = self.try_borrow_mut() {
            let point = client.map(|p| s.point(p));
            s.desktop.drop_feedback(point, internal);
            let hwnd = s.hwnd;
            drop(s);
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
    }

    fn commit(&self, client: Point, expected: &Hit, names: &[OsString]) -> bool {
        // Source validation can pump. Re-hit the pinned destination and
        // compare the actual drag selection after the last such call.
        if !self.can_commit() || &self.hit(client, true) != expected {
            return false;
        }
        let mut s = self.borrow_mut();
        if s.drop_result.is_some()
            || !s
                .desktop
                .selection()
                .map(|i| &s.items()[i].source)
                .eq(names)
        {
            return false;
        }
        let point = s.point(client);
        match expected {
            Hit::Shelf { .. } => {
                if let Err(error) = s.commit_shelf_drop(point) {
                    s.drop_result = Some(DropResult::ShelfError(error));
                    return false;
                }
            }
            Hit::Layout if !s.desktop.view().auto => s.layout_up(point),
            _ => return false,
        }
        true
    }

    fn can_arrange(&self) -> bool {
        self.try_borrow()
            .is_ok_and(|s| s.desktop.dragging() && !s.desktop.view().auto)
    }

    fn can_create(&self) -> bool {
        self.try_borrow().is_ok_and(|s| {
            s.desktop.dragging()
                && (s.files.live()
                    || !s.source().layer && (s.samples || crate::session::isolated()))
                && s.root()
                    .version
                    .is_some_and(|v| v.is_directory() && v.local())
                && s.desktop
                    .selection()
                    .all(|id| s.listing().version(id).is_some_and(|v| v.local()))
        })
    }

    fn create(
        &self,
        names: &[OsString],
        client: Point,
        link: bool,
        alive: &dyn Fn() -> bool,
    ) -> bool {
        self.can_create()
            && self.hit(client, true) == Hit::Layout
            && controlled_drop(self, names, FileDrop::Create { client, link }, alive)
    }

    fn can_recycle(&self, external: Option<&[Bound]>, permanent: bool) -> bool {
        if !self.available() {
            return false;
        }
        let (files, items, dir) = {
            let s = self.borrow();
            let items = match external {
                Some(items)
                    if !permanent
                        && s.source().layer
                        && s.files.live()
                        && !s.mouse().held()
                        && !s.desktop.dragging()
                        && s.external_result.is_none() =>
                {
                    items.to_vec()
                }
                None if s.browser.outgoing.is_some() => s.browser.outgoing.clone().unwrap(),
                None if s.desktop.dragging() => s.targets(),
                _ => return false,
            };
            (s.files.clone(), items, s.root())
        };
        files.available(Command::delete(permanent), &items, &dir)
    }

    fn confirm_recycle(&self, external: &[Bound]) -> bool {
        let files = self.borrow().files.clone();
        self.borrow_mut().drop_focus.phase = Focus::Committing;
        let accepted = files.confirm_recycle_drop(external);
        self.borrow_mut()
            .drop_focus
            .phase
            .finish_confirmation(accepted)
    }

    fn recycle(
        &self,
        names: &[OsString],
        external: Option<&[Bound]>,
        permanent: bool,
        alive: &dyn Fn() -> bool,
    ) -> bool {
        self.can_recycle(external, permanent)
            && controlled_drop(
                self,
                names,
                FileDrop::Erase {
                    external,
                    permanent,
                },
                alive,
            )
    }

    fn shell_drop(&self, changed: bool) {
        // An optimized Shell move can return NONE just like a cancellation.
        // Relist in either case, but only a confirmed effect retires undo.
        let mut s = self.borrow_mut();
        if changed {
            s.files.clear_history();
            s.desktop.clear_history();
        }
        s.schedule();
    }

    fn drag_image(&self) -> Option<(Image, Point)> {
        let mut s = self.try_borrow_mut().ok()?;
        let (id, origin) = s.desktop.drag_origin()?;
        // Dock magnification may already be receding after feedback(None).
        let icon = s.desktop.drag_icon()?;
        let grip = Point {
            x: origin.x - icon.left,
            y: origin.y - icon.top,
        };
        let size = icon.right - icon.left;
        Some((
            crate::render::drag_bitmap(s.images.get(id, size), size),
            grip,
        ))
    }
}

fn controlled_drop(
    host: &RefCell<State>,
    names: &[OsString],
    action: FileDrop<'_>,
    alive: &dyn Fn() -> bool,
) -> bool {
    if !host.can_commit() || !alive() {
        return false;
    }
    let external = match action {
        FileDrop::Erase { external, .. } => external,
        FileDrop::Create { .. } => None,
    };
    let (files, items, dir, revision, lease, layout) = {
        let s = host.borrow();
        let items = external.map_or_else(
            || s.browser.outgoing.clone().unwrap_or_else(|| s.targets()),
            |items| items.to_vec(),
        );
        if (s.desktop.dragging() || s.browser.outgoing.is_some()) != external.is_none()
            || !items.iter().map(|item| &item.source).eq(names)
            || s.drop_result.is_some()
        {
            return false;
        }
        let Ok(lease) = s.session() else { return false };
        (
            s.files.clone(),
            items,
            s.root(),
            s.revision,
            lease,
            s.source().layer.then(|| s.layout.clone()),
        )
    };
    // Capture the projection while the grab still exists. From this point
    // the backend owns an immutable selection and revalidates each binding;
    // an owned dialog may take focus, but not revoke the epoch or session.
    let centers = {
        let mut s = host.borrow_mut();
        let centers = match action {
            FileDrop::Create { client, .. } => Some(s.desktop.copy_centers(s.point(client))),
            FileDrop::Erase { .. } => None,
        };
        if external.is_none() {
            s.desktop.cancel();
        }
        s.drop_focus.phase = Focus::Committing;
        centers
    };
    let check = || {
        if let Some(expected) = &layout
            && (lease.is_none() || Layout::physical()? != *expected)
        {
            return Err("屏幕布局已改变".into());
        }
        if let Some(lease) = &lease {
            lease.check()?
        }
        if !alive()
            || !host.available()
            || host.borrow().revision != revision
            || !host.borrow().drop_focus.phase.can_commit()
        {
            return Err("拖放已取消".into());
        }
        Ok(())
    };
    let result = match action {
        FileDrop::Create { link, .. } => files.drop_copy(&items, &dir, link, &check),
        FileDrop::Erase { permanent, .. } => {
            let cmd = Command::delete(permanent);
            if crate::session::isolated() {
                crate::operations::observe::dispatched(cmd)
            }
            files.execute(cmd, &items, &dir, None, &check)
        }
    };
    let progress = DropProgress::from_receipt(items.len(), result.as_ref().ok());
    let mut s = host.borrow_mut();
    s.drop_focus.phase = Focus::Inactive;
    if external.is_some() {
        if progress != DropProgress::Unchanged {
            s.desktop.clear_history();
            s.schedule();
        }
        // No local DoDragDrop frame will drain an external receipt.
        s.external_result = Some(result);
    } else {
        s.drop_result = Some(match centers {
            Some(points) => DropResult::Create(result, progress.has_completed().then_some(points)),
            None => DropResult::Erase(result),
        });
    }
    progress == DropProgress::Complete
}

#[cfg(test)]
impl Window {
    // Match the daily dialog owner for both OLE and file operations, but
    // keep the private preview's source and never publish a notification.
    pub(crate) fn check_daily_drop(items: Vec<Item>) -> AppResult<Self> {
        assert!(crate::session::isolated());
        let mut app = Self::new(items, false)?;
        let tray = tray::Tray::new(app.hwnd, tray::Purpose::Daily)?;
        let owner = tray.owner();
        assert_ne!(owner, app.hwnd);
        assert!(!unsafe { IsWindowVisible(owner) }.as_bool());
        let files = Rc::new(crate::operations::Operations::new(owner, false)?);
        app.controller.revoke();
        app.0.controller = ole::Controller::with_owner(app.hwnd, app.state.clone(), owner)?;
        app.state.borrow_mut().files = files.clone();
        app.0.files = files;
        app.0.tray = Some(tray);
        assert_eq!(app.dialog_owner(), owner);
        Ok(app)
    }
}

impl Surface {
    #[cfg(test)]
    pub(crate) fn check_released_drop(
        &self,
        exercise: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        assert!(crate::session::isolated() && !self.files.live());
        let mut result = None;
        self.perform(Mode::Drag, || {
            result = Some(exercise());
            Ok(())
        });
        result.ok_or("未进入拖放模式")?
    }

    pub(super) fn finish_external_drop(&self) {
        if !self.controller.active() {
            let result = self.state.borrow_mut().external_result.take();
            if let Some(result) = result {
                self.perform(Mode::File, || {
                    self.finish_file(Completion::ExternalReport, result)
                });
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn check_bin_drop(
        &self,
        names: &[OsString],
        items: &[Bound],
        alive: &dyn Fn() -> bool,
    ) -> bool {
        assert!(crate::session::isolated() && !self.state.borrow().was_shown && !self.files.live());
        assert!(!self.state.can_recycle(Some(items), false));
        let done = controlled_drop(
            &self.state,
            names,
            FileDrop::Erase {
                external: Some(items),
                permanent: false,
            },
            alive,
        );
        let state = self.state.borrow();
        assert!(state.drop_result.is_none() && state.external_result.is_some());
        done
    }

    pub(crate) fn finish_drop(&self) -> HostResult<()> {
        let result = {
            let mut s = self.state.borrow_mut();
            s.desktop.cancel();
            s.drop_result.take()
        };
        match result {
            None => Ok(()),
            Some(DropResult::ShelfError(error)) => Err(error.into()),
            Some(DropResult::Erase(done)) => self.finish_file(Completion::Local, done),
            Some(DropResult::Create(done, points)) => {
                // The paste report consumes these receipts. Keep their
                // original ordinals until the new listing has been installed.
                let placement = points.map(|points| (points, self.files.indexed_paste_targets()));
                let report = self.finish_file(Completion::Paste, done);
                if !self.activity.closed()
                    && let Some((points, targets)) = placement
                    && !targets.is_empty()
                {
                    let mut s = self.state.borrow_mut();
                    let created = targets
                        .iter()
                        .filter_map(|(index, target)| {
                            let &at = points.get(*index)?;
                            let id = s
                                .items()
                                .iter()
                                .enumerate()
                                .find(|(id, item)| {
                                    item.source == target.source
                                        && s.listing().version(*id) == target.version
                                })?
                                .0;
                            Some((id, at))
                        })
                        .collect::<Vec<_>>();
                    s.desktop.place_created(&created);
                    drop(s);
                    self.sync_access();
                }
                report
            }
        }
    }

    /// Run only the application-owned right-drag confirmation, without
    /// enumerating third-party commands or invoking any selected command.
    pub(crate) fn check_modal_recovery(&self, at: POINT) -> AppResult<()> {
        if !crate::session::isolated() || !self.activity.ready() || !self.state.can_commit() {
            return Err("隔离菜单宿主无效".into());
        }
        let mut accepted = None;
        self.perform(Mode::Drag, || {
            accepted = Some(ole::confirm_layout(self.hwnd, at));
            Ok(())
        });
        if accepted != Some(false) {
            return Err("恢复时未取消菜单命令".into());
        }
        Ok(())
    }

    /// Simulate the live blank-space policy only for an isolated, never
    /// displayed fixture. The immutable destination and its sibling input
    /// are validated before the caller injects any replacement.
    pub(crate) fn check_blank(
        &self,
        input: &std::path::Path,
        exercise: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        {
            let mut s = self.state.borrow_mut();
            let root = std::path::Path::new(&s.source().dir);
            if !crate::session::isolated()
                || s.was_shown
                || s.source().layer
                || unsafe { IsWindowVisible(self.hwnd) }.as_bool()
                || s.inbound_fixture.is_some()
                || root.parent().and_then(std::path::Path::parent)
                    != Some(crate::fixture::target()?.as_path())
                || input.parent() != root.parent()
                || !input.is_file()
                || input.is_symlink()
            {
                return Err("空白投放验收仅允许隔离窗口和同一夹具中的文件".into());
            }
            s.source().root.lock_directory()?;
            s.inbound_fixture = Some(s.source().dir.clone());
        }
        let outcome = exercise();
        self.state.borrow_mut().inbound_fixture = None;
        outcome
    }

    /// Only the hidden acceptance window may exercise external admission, and
    /// only onto its generated child folder while this synchronous call runs.
    pub fn check_incoming(
        &self,
        dir: &std::path::Path,
        names: &[OsString],
        client: Point,
        observe: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        {
            let mut s = self.state.borrow_mut();
            let root = std::path::Path::new(&s.source().dir);
            if s.was_shown
                || s.source().layer
                || unsafe { IsWindowVisible(self.hwnd) }.as_bool()
                || root.parent() != Some(crate::fixture::target()?.as_path())
                || dir.parent() != Some(root)
                || !dir.is_dir()
                || dir.is_symlink()
                || names
                    .iter()
                    .any(|source| std::path::Path::new(source).parent() != Some(root))
            {
                return Err("入站验收须使用隔离窗口及自建目录".into());
            }
            s.inbound_fixture = Some(dir.into());
        }
        let result = self.controller.check_incoming(names, client, observe);
        self.state.borrow_mut().inbound_fixture = None;
        result
    }

    // Disarm the pending click before ReleaseCapture sends WM_CAPTURECHANGED.
    // The desktop preview still belongs to the drag until commit or cancel.
    fn perform_drag(&self, right: bool, drag: impl FnOnce() -> HostResult<()>) {
        self.perform(Mode::Drag, || {
            if !self.state.borrow_mut().hand_off_drag(right) {
                return Ok(());
            }
            self.release();
            drag()
        });
    }

    // A synthetic missing sample has no IDataObject. It can only participate
    // in layout, never act as an implicit fallback for a rejected file drop.
    fn placeholder_drag(&self, right: bool, client: Point, released: bool, names: &[OsString]) {
        let mut at = POINT {
            x: client.x,
            y: client.y,
        };
        let allowed = unsafe { ClientToScreen(self.hwnd, &mut at) }.as_bool()
            && unsafe { WindowFromPoint(at) } == self.hwnd
            && self.state.hit(client, true) == Hit::Layout
            && self.state.can_arrange();
        self.state.feedback(allowed.then_some(client), true);
        if !released {
            let style = if allowed { IDC_ARROW } else { IDC_NO };
            if let Ok(cursor) = unsafe { LoadCursorW(None, style) } {
                unsafe {
                    SetCursor(Some(cursor));
                }
            }
            return;
        }
        self.perform_drag(right, || {
            if allowed
                && (!right || ole::confirm_layout(self.hwnd, at))
                && unsafe { WindowFromPoint(at) } == self.hwnd
            {
                self.state.commit(client, &Hit::Layout, names);
            }
            self.state.borrow_mut().desktop.cancel();
            Ok(())
        });
    }

    /// Only a visible interactive window can hand a physical drag to OLE.
    /// Hidden HWND message replays exercise layout without entering a global
    /// modal loop; the COM callbacks themselves have a separate fixture.
    pub(super) fn start_drag(&self, client: Point, release: Option<usize>) -> bool {
        if !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return false;
        }
        let (right, names, held) = {
            let s = self.state.borrow();
            // The pressure fixture measures local drag feedback only. Never
            // sample the asynchronous mouse or initiate OLE for its messages.
            if s.layered && !s.source().layer {
                return false;
            }
            let Some(right) = s.mouse().drag_button() else {
                return false;
            };
            if !s.desktop.dragging() {
                return false;
            }
            let names = s.selection();
            if s.desktop.selection().any(|id| s.placeholder(id)) {
                drop(s);
                self.placeholder_drag(right, client, release.is_some(), &names);
                return true;
            }
            let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
            let button = ole::physical_button(right, swapped);
            if release.is_none() && unsafe { GetAsyncKeyState(button.0 as i32) } >= 0 {
                // A queued button-up, not this stale move, owns the endpoint.
                return false;
            }
            (right, names, s.targets())
        };
        self.perform_drag(right, || {
            // Binding can pump paints. The first OLE target might be a
            // foreign window, with no local DragEnter/DragLeave at all.
            // Only an accepted local layout hover can resume our overlay.
            self.state.feedback(None, true);
            let result = if self.activity.closed() || !self.state.borrow().desktop.dragging() {
                Ok(())
            } else if !held.iter().all(Bound::valid) {
                Err("拖动源已改变，请重新选择".into())
            } else if let Some(flags) = release {
                let mut keys = MODIFIERKEYS_FLAGS(flags as u32 & (MK_CONTROL.0 | MK_SHIFT.0));
                if unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 {
                    keys.0 |= MK_ALT;
                }
                self.controller.release_here(&names, right, client, keys)
            } else {
                self.controller.start(&names, right)
            };
            // A successful layout Drop already consumed its gesture. All
            // other outcomes discard only the ghost, never the source files.
            self.finish_drop()?;
            result.map_err(Into::into)
        });
        true
    }
}

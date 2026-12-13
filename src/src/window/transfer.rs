use super::*;
use crate::{operations::Command, pixels::Image};
use ole::{Hit, Host};
use windows::Win32::System::{Ole::MK_ALT, SystemServices::MODIFIERKEYS_FLAGS};

fn deletion(permanent: bool) -> Command {
    if permanent {
        Command::Permanent
    } else {
        Command::Recycle
    }
}
impl State {
    pub(super) fn session_valid(&self) -> bool {
        match self.session() {
            Ok(Some(session)) => session.check().is_ok(),
            Ok(None) => !self.source.layer,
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
            let sources = s.desktop.dragging().then(|| {
                s.desktop
                    .selection()
                    .filter(|&id| !s.placeholder(id))
                    .map(|id| s.bind(id))
                    .collect::<Vec<_>>()
            });
            let Ok(lease) = s.session() else { return false };
            (lease, s.source.layer.then(|| s.layout.clone()), sources)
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
        // Never accept an external file in the disposable preview: a native
        // move there could otherwise consume an unrelated user's original.
        let hit = s.desktop.hit(point);
        if !s.desktop.in_work_area(point) || (internal && !s.desktop.dragging()) {
            return Hit::Reject;
        }
        if !internal && !s.source.layer {
            let target = hit.map_or(&s.source.dir, |id| &s.items[id].source);
            if !crate::check::isolated()
                || s.was_shown
                || s.inbound_fixture.as_ref() != Some(target)
            {
                return Hit::Reject;
            }
        }
        if internal
            && s.desktop.view().auto
            && hit.is_none_or(|id| s.desktop.selection().any(|i| i == id))
        {
            return Hit::Reject;
        }
        match hit {
            Some(id) if internal && s.desktop.selection().any(|i| i == id) => Hit::Layout,
            Some(id) => {
                let item = s.bind(id);
                drop(s);
                if item.valid() {
                    Hit::Shell(item.source)
                } else {
                    Hit::Reject
                }
            }
            None if internal => Hit::Layout,
            None => {
                let root = s.root();
                let matches =
                    root.source == s.source.dir && root.version.is_some_and(|v| v.is_directory());
                drop(s);
                if matches && root.valid() {
                    Hit::Root(root)
                } else {
                    Hit::Reject
                }
            }
        }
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

    fn commit(&self, client: Point) -> bool {
        if self.hit(client, true) != Hit::Layout || !self.can_commit() {
            return false;
        }
        let mut s = self.borrow_mut();
        let point = s.point(client);
        s.layout_up(point);
        s.committed_layout = true;
        true
    }

    fn can_recycle(&self, internal: bool, permanent: bool) -> bool {
        if !internal || !self.available() {
            return false;
        }
        let (files, items, dir) = {
            let s = self.borrow();
            if !s.desktop.dragging() {
                return false;
            }
            (s.files.clone(), s.targets(), s.root())
        };
        files.available(deletion(permanent), &items, &dir)
    }

    fn recycle(&self, names: &[OsString], permanent: bool, alive: &dyn Fn() -> bool) -> bool {
        if !self.can_commit() || !alive() {
            return false;
        }
        let (files, items, dir, revision, lease, layout) = {
            let s = self.borrow();
            if !s.desktop.dragging() || names != s.selection() || s.drop_result.is_some() {
                return false;
            }
            let Ok(lease) = s.session() else { return false };
            (
                s.files.clone(),
                s.targets(),
                s.root(),
                s.revision,
                lease,
                s.source.layer.then(|| s.layout.clone()),
            )
        };
        // After the first item moves, can_commit() would (correctly) reject
        // that now-absent source. Recheck the host and gesture here; the
        // deletion backend revalidates each remaining binding individually.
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
                || !self.available()
                || self.borrow().revision != revision
                || !self.borrow().desktop.dragging()
            {
                return Err("拖放已取消".into());
            }
            Ok(())
        };
        let cmd = deletion(permanent);
        if crate::check::isolated() {
            crate::check::operations::dispatched(cmd)
        }
        let result = files.execute(cmd, &items, &dir, None, &check);
        let done = result.as_ref().is_ok_and(|out| {
            out.completed == items.len() && out.failed + out.uncertain == 0 && !out.cancelled
        });
        self.borrow_mut().drop_result = Some(result);
        done
    }
    fn refresh(&self) {
        let mut s = self.borrow_mut();
        if !s.committed_layout {
            s.files.clear_history();
            s.desktop.clear_history();
        }
        s.schedule();
    }

    fn drag_image(&self) -> Option<(Image, Point)> {
        let mut s = self.try_borrow_mut().ok()?;
        let (id, origin) = s.desktop.drag_origin()?;
        let icon = s.desktop.icon_frame(id).icon;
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

impl Surface {
    /// Run only the application-owned right-drag confirmation, without
    /// enumerating third-party commands or invoking any selected command.
    pub(crate) fn check_modal_recovery(&self, at: POINT) -> AppResult<()> {
        if !crate::check::isolated() || self.mode.get() != Mode::Idle || !self.state.can_commit() {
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
            let root = std::path::Path::new(&s.source.dir);
            if !crate::check::isolated()
                || s.was_shown
                || s.source.layer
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
            s.source.root.lock_directory()?;
            s.inbound_fixture = Some(s.source.dir.clone());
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
            let root = std::path::Path::new(&s.source.dir);
            if s.was_shown
                || s.source.layer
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

    // A synthetic missing sample has no IDataObject. It can only participate
    // in layout, never act as an implicit fallback for a rejected file drop.
    fn placeholder_drag(&self, right: bool, client: Point, released: bool) {
        let mut at = POINT {
            x: client.x,
            y: client.y,
        };
        let allowed = unsafe { ClientToScreen(self.hwnd, &mut at) }.as_bool()
            && unsafe { WindowFromPoint(at) } == self.hwnd
            && self.state.hit(client, true) == Hit::Layout;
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
        self.perform(Mode::Drag, || {
            self.state.borrow_mut().press = None;
            self.release();
            if allowed
                && (!right || ole::confirm_layout(self.hwnd, at))
                && unsafe { WindowFromPoint(at) } == self.hwnd
            {
                self.state.commit(client);
            }
            self.state.borrow_mut().desktop.cancel();
            self.state.borrow_mut().committed_layout = false;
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
            if s.layered && !s.source.layer {
                return false;
            }
            let Some(press) = s.press.as_ref() else {
                return false;
            };
            if !s.desktop.dragging() {
                return false;
            }
            let names = s.selection();
            if s.desktop.selection().any(|id| s.placeholder(id)) {
                let right = press.right;
                drop(s);
                self.placeholder_drag(right, client, release.is_some());
                return true;
            }
            let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
            let button = ole::physical_button(press.right, swapped);
            if release.is_none() && unsafe { GetAsyncKeyState(button.0 as i32) } >= 0 {
                // A queued button-up, not this stale move, owns the endpoint.
                return false;
            }
            (press.right, names, s.targets())
        };
        self.perform(Mode::Drag, || {
            self.state.borrow_mut().press = None;
            self.release();
            // Binding can pump paints. The first OLE target might be a
            // foreign window, with no local DragEnter/DragLeave at all.
            // Only an accepted local layout hover can resume our overlay.
            self.state.feedback(None, true);
            let result = if self.closed.get() || !self.state.borrow().desktop.dragging() {
                Ok(())
            } else if !held.iter().all(Bound::valid) {
                Err("拖动源已改变，请重新选择".into())
            } else if let Some(flags) = release {
                let mut keys = MODIFIERKEYS_FLAGS(flags as u32 & 12);
                if unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 {
                    keys.0 |= MK_ALT;
                }
                self.controller.release_here(&names, right, client, keys)
            } else {
                self.controller.start(&names, right)
            };
            // A successful layout Drop already consumed its gesture. All
            // other outcomes discard only the ghost, never the source files.
            self.state.borrow_mut().desktop.cancel();
            self.state.borrow_mut().committed_layout = false;
            let drop_result = self.state.borrow_mut().drop_result.take();
            if let Some(done) = drop_result {
                self.finish_file(done, true)?;
            }
            result
        });
        true
    }
}

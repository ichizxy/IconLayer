use super::*;
use crate::operations::Command;

fn mods() -> Mods {
    unsafe {
        Mods {
            ctrl: GetKeyState(VK_CONTROL.0 as i32) < 0,
            shift: GetKeyState(VK_SHIFT.0 as i32) < 0,
        }
    }
}

impl Surface {
    pub(super) fn activate(&self, names: Vec<Bound>) {
        let revision = self.state.borrow().revision;
        self.open_selection(names, |name| {
            shell::activate(self.dialog_owner(), name, || {
                self.check_operation(revision)?;
                // Binding the default command can pump WM_ENABLE.
                if !unsafe { IsWindowEnabled(self.hwnd) }.as_bool() {
                    return Err("窗口不可用".into());
                }
                Ok(())
            })
        });
    }

    fn open_selection(
        &self,
        names: Vec<Bound>,
        mut open: impl FnMut(&Bound) -> AppResult<shell::Invocation>,
    ) {
        self.perform(Mode::Open, || {
            names.iter().try_for_each(Bound::validate)?;
            for name in names {
                // Dismissing the chooser stops the batch, just like a failed
                // launch, but leaves the surface ready without an error.
                if self.closed.get() || open(&name)? == shell::Invocation::Cancelled {
                    break;
                }
            }
            Ok(())
        });
    }

    fn popup(&self, pos: Option<POINT>, keys: Mods, background: bool) {
        let ctx = self.shelf_context();
        let revision = ctx.revision;
        let (items, preview, mut at) = {
            let s = self.state.borrow();
            let bounds = s.layout.bounds;
            let client = s
                .desktop
                .context_point()
                .map(|p| POINT {
                    x: p.x - bounds.left,
                    y: p.y - bounds.top,
                })
                .unwrap_or(POINT { x: 12, y: 12 });
            (
                if background { Vec::new() } else { s.targets() },
                (s.root(), s.source.layer),
                client,
            )
        };
        self.perform(Mode::Menu, || {
            if let Some(point) = pos {
                at = point;
            } else {
                unsafe { ClientToScreen(self.hwnd, &mut at) }
                    .ok()
                    .map_err(error)?;
            }
            let request = menu::Request {
                owner: self.hwnd,
                items: &items,
                dir: &preview.0,
                layer: preview.1,
                at,
                keys,
                mode: self.menu_mode.get(),
            };
            self.redraw();
            let arrangement = menu::Arrangement::read(&self.state.borrow().desktop);
            let result = self.settings.in_menu(|| {
                request.show(
                    menu::Host {
                        preview: &self.preview_view,
                        dialog_owner: self.dialog_owner(),
                    },
                    &self.files,
                    arrangement,
                    &|| self.check_operation(revision),
                    |command, dir| {
                        self.execute_request(command, dir, revision, Some((ctx, &items, at)))
                    },
                )
            });
            if self.closed.get() || result.is_err() {
                self.preview_view.close();
            }
            let change = result?;
            if let Some(mode) = change {
                self.check_operation(revision)?;
                self.set_menu_mode(mode)?;
            }
            Ok(())
        });
    }

    fn press(&self, point: Point, msg: u32, flags: usize) {
        self.typing.take();
        let right = matches!(msg, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK);
        let double = matches!(msg, WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK);
        // CS_DBLCLKS pairs presses on the HWND, not the item. Remember
        // each button's panel DOWN across release/cancellation, but only
        // until its next press. A fresh DOWN always starts a new gesture.
        let from_panel = std::mem::take(&mut self.state.borrow_mut().panel_down[right as usize]);
        if self.state.borrow().press.is_some() {
            self.cancel();
            return;
        }
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
            SetCapture(self.hwnd);
        }
        let mut s = self.state.borrow_mut();
        s.focused = unsafe { GetFocus() } == self.hwnd;
        if let Some(panel) = s.panel_at(point) {
            s.panel_down[right as usize] = !double;
            if unsafe { GetCapture() } == self.hwnd {
                if !right {
                    s.desktop.board.down(point);
                    s.desktop.sync_board();
                }
                s.press = Some(Press {
                    right,
                    click: None,
                    panel: Some(panel),
                    unpainted_move: Cell::default(),
                });
            }
            return;
        }
        if double && from_panel {
            // Expansion exposed a different target. Even down() alone
            // could select it, start a drag or collapse a selection.
            drop(s);
            self.release();
            return;
        }
        let keys = Mods {
            ctrl: flags & 8 != 0,
            shift: flags & 4 != 0,
        };
        // down() may select a new item, or prepare to collapse a group
        // on release. Neither is the second click on a selected title.
        let prior = {
            let mut ids = s.desktop.selection();
            ids.next().filter(|_| ids.next().is_none())
        };
        if right {
            // Background commands address the layout, not the selected files.
            // Keep focus, range anchor and membership until an item is hit.
            if s.desktop.hit(point).is_some() {
                s.desktop.right_down(point);
            }
        } else {
            s.desktop.down(point, keys);
        }
        let plain = self.controls == Controls::Interactive && !right && !keys.ctrl && !keys.shift;
        let click = s.desktop.pressed().filter(|_| plain).and_then(|id| {
            if !s.single_click
                && prior == Some(id)
                && unsafe { GetKeyState(VK_MENU.0 as i32) } >= 0
                && s.stamps[id].is_some_and(|v| v.local())
                && !s.source.disconnected(&s.items[id].source)
                && s.desktop.on_label(id, point)
            {
                // Both a slow second DOWN and the fast DBLCLK go
                // through the same drag/capture gate on button-up.
                Some(Click::Rename(s.bind(id)))
            } else if s.single_click != (msg == WM_LBUTTONDBLCLK) {
                Some(Click::Open(s.bind(id)))
            } else {
                None
            }
        });
        s.press = Some(Press {
            right,
            click,
            panel: None,
            unpainted_move: Cell::default(),
        });
    }

    fn button_up(&self, point: Point, client: Point, right: bool, flags: usize) -> AppResult<()> {
        {
            let mut s = self.state.borrow_mut();
            if s.press.as_ref().is_none_or(|press| press.right != right) {
                return Ok(());
            }
            if let Some(id) = s.press.as_ref().and_then(|press| press.panel) {
                drop(s);
                self.panel_up(id, point, client, right);
                return Ok(());
            }
            // A coalesced move may first cross the threshold on button-up.
            s.desktop.move_to(point);
        }
        if self.controls == Controls::Interactive && self.start_drag(client, Some(flags)) {
            return Ok(());
        }
        if self.state.borrow().desktop.shelf_drag(point) {
            self.local_shelf_up(point);
            return Ok(());
        }
        let (popup, click) = {
            let mut s = self.state.borrow_mut();
            let press = s.press.take().unwrap();
            let clicked = !s.desktop.dragging() && s.desktop.pressed() == s.desktop.hit(point);
            // Releasing capture may unpin a bottom title or dismiss a
            // caption. Resolve the context target while it is still shown.
            let popup = (right && clicked && s.panel_at(point).is_none())
                .then(|| s.desktop.pressed().is_none());
            let click = press.click.filter(|action| {
                clicked
                    && flags & 12 == 0
                    && match action {
                        Click::Open(_) => true,
                        Click::Rename(_) => {
                            !s.single_click
                                && unsafe { GetKeyState(VK_MENU.0 as i32) } >= 0
                                && s.desktop
                                    .pressed()
                                    .is_some_and(|id| s.desktop.on_label(id, point))
                        }
                    }
            });
            if (right && !s.desktop.dragging())
                || (self.controls == Controls::Samples && s.desktop.dragging())
            {
                s.desktop.cancel();
            } else {
                s.layout_up(point);
            }
            (popup, click)
        };
        self.release();
        if let Some(blank) = popup {
            let mut at = POINT {
                x: client.x,
                y: client.y,
            };
            unsafe { ClientToScreen(self.hwnd, &mut at) }
                .ok()
                .map_err(error)?;
            self.popup(
                Some(at),
                Mods {
                    ctrl: flags & 8 != 0,
                    shift: flags & 4 != 0,
                },
                blank,
            );
        } else if let Some(action) = click {
            match action {
                Click::Open(name) => self.activate(vec![name]),
                Click::Rename(item) => {
                    let (root, revision) = {
                        let mut s = self.state.borrow_mut();
                        // The EDIT needs room for every line, even if the
                        // compact title was pinned below the last icon.
                        s.desktop.dismiss_caption();
                        (s.root(), s.revision)
                    };
                    self.perform(Mode::File, || {
                        self.file_command(Command::Rename, &[item], &root, revision)
                    });
                }
            }
        }
        Ok(())
    }

    pub(crate) fn file_key(&self, key: VIRTUAL_KEY, keys: Mods, alt: bool, repeated: bool) -> bool {
        use Command::*;
        if self.trial.is_some() {
            return false;
        }
        match (key, keys.ctrl, keys.shift, alt) {
            (VK_ESCAPE, false, false, false) if !self.state.borrow().canvas.cut.is_empty() => {
                self.perform(Mode::File, || {
                    let result = self.files.cancel_cut();
                    self.refresh_cut();
                    result
                });
                return true;
            }
            (VK_N, true, true, false) | (VK_RETURN, false, false, true) => {
                if !repeated {
                    let (items, dir, revision) = {
                        let s = self.state.borrow();
                        (s.targets(), s.root(), s.revision)
                    };
                    self.perform(Mode::File, || {
                        self.check_operation(revision)?;
                        if key == VK_N {
                            self.execute(
                                menu::Action::New(menu::create::Kind::Folder),
                                &dir,
                                revision,
                            )
                        } else {
                            menu::properties(self.dialog_owner(), &items, &dir, &|| {
                                self.check_operation(revision)
                            })
                        }
                    });
                }
                return true;
            }
            _ => {}
        }
        let Some(command) = menu::shortcuts::file(key, keys, alt) else {
            return false;
        };
        if !repeated {
            let (mut items, dir, revision) = {
                let s = self.state.borrow();
                (s.targets(), s.root(), s.revision)
            };
            if matches!(command, Paste | PasteLink | Undo | Redo) {
                items.clear()
            }
            self.perform(Mode::File, || {
                self.file_command(command, &items, &dir, revision)
            });
        }
        true
    }

    fn key(&self, key: VIRTUAL_KEY, repeated: bool) -> bool {
        let keys = mods();
        let held = self.state.borrow().press.is_some();
        if held && key != VK_ESCAPE {
            return true;
        }
        // The first Escape may already have closed a popup. Auto-repeat
        // must not clear the remaining selection or exit the live layer.
        if repeated && !held && matches!(key, VK_ESCAPE | VK_F5 | VK_SPACE) {
            return true;
        }
        if !held && self.composition.confirm_or_cancel(self.hwnd, key) {
            return true;
        }
        if !held && self.composition.active() {
            return false;
        }
        if matches!(
            key,
            VK_HOME
                | VK_END
                | VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_SPACE
                | VK_ESCAPE
                | VK_F5
                | VK_F2
                | VK_APPS
                | VK_F10
                | VK_RETURN
        ) || keys.ctrl
        {
            self.typing.take();
        }
        let alt = unsafe { GetKeyState(VK_MENU.0 as i32) } < 0;
        if key == VK_TAB && keys.ctrl && !alt && self.cycle_shelf(keys.shift) {
            return true;
        }
        if !held && self.file_key(key, keys, alt, repeated) {
            return true;
        }
        let action = match key {
            VK_M if keys.ctrl && unsafe { GetKeyState(VK_MENU.0 as i32) } < 0 => {
                if !repeated {
                    let revision = self.state.borrow().revision;
                    self.perform(Mode::Menu, || {
                        if let Some(mode) = menu::choose_mode(self.hwnd, self.menu_mode.get())? {
                            self.check_operation(revision)?;
                            self.set_menu_mode(mode)?;
                        }
                        Ok(())
                    });
                }
                return true;
            }
            VK_RETURN => {
                if !repeated {
                    let names = self.state.borrow().targets();
                    self.activate(names);
                }
                return true;
            }
            VK_APPS | VK_F10 if key == VK_APPS || keys.shift => {
                if !repeated {
                    self.popup(None, keys, false);
                }
                return true;
            }
            VK_F5 => {
                self.perform(Mode::Rescan, || self.rescan(true));
                return true;
            }
            VK_LEFT => Key::Left,
            VK_RIGHT => Key::Right,
            VK_UP => Key::Up,
            VK_DOWN => Key::Down,
            VK_HOME => Key::Home,
            VK_END => Key::End,
            VK_SPACE => Key::Space,
            VK_A if keys.ctrl => Key::All,
            VK_ESCAPE if held => {
                self.cancel();
                return true;
            }
            // Read-only sessions handle exit in trial_filter. The daily
            // desktop owns selection here; closing it goes through WM_CLOSE.
            VK_ESCAPE => Key::Escape,
            _ => return false,
        };
        self.state.borrow_mut().desktop.key(action, keys);
        true
    }

    pub(super) fn input(&self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<Option<LRESULT>> {
        let control_input = matches!(
            msg,
            WM_KEYDOWN
                | WM_KEYUP
                | WM_SYSKEYDOWN
                | WM_SYSKEYUP
                | WM_CHAR
                | WM_UNICHAR
                | WM_IME_CHAR
                | WM_IME_STARTCOMPOSITION
                | WM_IME_ENDCOMPOSITION
                | WM_IME_NOTIFY
                | WM_MOUSEWHEEL
                | WM_CONTEXTMENU
                | WM_LBUTTONDOWN
                | WM_LBUTTONDBLCLK
                | WM_RBUTTONDOWN
                | WM_RBUTTONDBLCLK
                | WM_LBUTTONUP
                | WM_RBUTTONUP
                | WM_MOUSEMOVE
        );
        if control_input && !crate::check::accept(self.hwnd, msg, w, l) {
            return Ok(Some(LRESULT(0)));
        }
        if self.controller.rejected_escape(msg, w, l) {
            return Ok(Some(LRESULT(0)));
        }
        self.composition.notice(msg, w, l);
        let client = Point {
            x: l.0 as i16 as i32,
            y: (l.0 >> 16) as i16 as i32,
        };
        let (point, dragging) = {
            let s = self.state.borrow();
            let point = s.point(client);
            let board = &s.desktop.board;
            let dragging = board.dragging() || msg == WM_LBUTTONUP && board.starts_drag(point);
            (point, dragging)
        };
        unsafe {
            match msg {
                // The mounted surface, rather than Explorer's hidden list,
                // must receive the first click and subsequent keyboard input.
                WM_MOUSEACTIVATE if self.tray.is_some() => {
                    return Ok(Some(LRESULT(MA_ACTIVATE as _)));
                }
                WM_GETDLGCODE if self.tray.is_some() => {
                    return Ok(Some(LRESULT(4))); // DLGC_WANTALLKEYS
                }
                WM_SETFOCUS => {
                    let mut s = self.state.borrow_mut();
                    s.focused = true;
                    s.drop_focus.regained();
                }
                WM_KEYDOWN | WM_SYSKEYDOWN
                    if self.mode.get() == Mode::Drag && VIRTUAL_KEY(w.0 as u16) == VK_ESCAPE =>
                {
                    self.cancel()
                }
                WM_KILLFOCUS | WM_CANCELMODE | WM_CAPTURECHANGED => {
                    if msg == WM_CANCELMODE && self.mode.get() == Mode::Menu {
                        self.invalidate_operation();
                    }
                    if msg == WM_KILLFOCUS {
                        self.typing.take();
                        let mut state = self.state.borrow_mut();
                        state.focused = false;
                        state.desktop.dismiss_caption();
                    }
                    let owned = self.state.borrow_mut().drop_focus.own_modal(
                        msg,
                        HWND(w.0 as _),
                        self.dialog_owner(),
                    );
                    if self.state.borrow().press.is_some()
                        || !owned
                            && (msg == WM_CANCELMODE
                                || msg == WM_KILLFOCUS && self.mode.get() == Mode::Drag)
                    {
                        self.cancel();
                    }
                }
                _ if self.mode.get() != Mode::Idle
                    || self.closed.get()
                    || self.controller.active()
                    || !self.state.borrow().session_valid() =>
                {
                    // DefWindowProc on a child forwards context menus (and
                    // wheel input) to its parent. A stale surface must consume
                    // these inputs, not dispatch them to the native desktop.
                    return Ok(control_input.then_some(LRESULT(0)));
                }
                WM_MOUSEWHEEL if w.0 & 8 != 0 => self.zoom((w.0 >> 16) as i16 as i32),
                WM_MOUSEWHEEL if self.shelf_wheel(client, (w.0 >> 16) as i16 as i32) => {}
                WM_SETCURSOR if l.0 as u16 == HTCLIENT as u16 && self.shelf_cursor() => {
                    return Ok(Some(LRESULT(1)));
                }
                WM_IME_STARTCOMPOSITION => {
                    self.place_composition();
                    return Ok(None);
                }
                WM_UNICHAR if w.0 as u32 == UNICODE_NOCHAR => return Ok(Some(LRESULT(1))),
                WM_CHAR | WM_UNICHAR | WM_IME_CHAR => self.typed(msg, w),
                WM_MOUSELEAVE => self.state.borrow_mut().desktop.leave(),
                WM_MOUSEMOVE => {
                    if self.state.borrow().press.is_none() {
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        });
                    }
                    if self.state.borrow().desktop.board.capturing() {
                        let mut s = self.state.borrow_mut();
                        s.desktop.board.move_to(point);
                        s.desktop.sync_board();
                        let overdue = s.desktop.board.dragging()
                            && s.press.as_ref().is_some_and(|press| {
                                crate::animation::drag_paint_due(&press.unpainted_move)
                            });
                        drop(s);
                        self.redraw();
                        if overdue {
                            let _ = UpdateWindow(self.hwnd);
                        }
                        return Ok(Some(LRESULT(0)));
                    }
                    let redraw = self.state.borrow_mut().desktop.move_to(point);
                    match self.controls {
                        Controls::Interactive => {
                            self.start_drag(client, None);
                        }
                        Controls::Samples if self.state.borrow().desktop.dragging() => {
                            self.cancel()
                        }
                        // The model already owns the in-memory preview.
                        _ => {}
                    }
                    if !redraw {
                        self.schedule_shelf();
                        return Ok(Some(LRESULT(0)));
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                    self.press(point, msg, w.0);
                }
                WM_LBUTTONUP | WM_RBUTTONUP => {
                    self.button_up(point, client, msg == WM_RBUTTONUP, w.0)?
                }
                WM_CONTEXTMENU => {
                    if self.state.borrow().press.is_some() {
                        self.cancel();
                    } else if l.0 == -1 {
                        self.popup(None, mods(), false);
                    } else {
                        let screen = POINT {
                            x: client.x,
                            y: client.y,
                        };
                        let mut p = screen;
                        ScreenToClient(self.hwnd, &mut p).ok().map_err(error)?;
                        let blank = {
                            let mut s = self.state.borrow_mut();
                            let p = s.point(Point { x: p.x, y: p.y });
                            if let Some(id) = s.panel_at(p) {
                                drop(s);
                                self.panel_menu(id, screen);
                                return Ok(Some(LRESULT(0)));
                            }
                            let blank = s.desktop.hit(p).is_none();
                            if !blank {
                                s.desktop.right_down(p);
                            }
                            s.desktop.cancel();
                            blank
                        };
                        self.popup(Some(screen), mods(), blank);
                    }
                }
                WM_SYSKEYDOWN
                    if !matches!(VIRTUAL_KEY(w.0 as u16), VK_F10 | VK_M | VK_RETURN | VK_V) =>
                {
                    return Ok(None);
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if !self.key(VIRTUAL_KEY(w.0 as u16), l.0 & (1 << 30) != 0) {
                        return Ok(None);
                    }
                }
                WM_KEYUP if VIRTUAL_KEY(w.0 as u16) == VK_APPS => {}
                _ => return Ok(None),
            }
        }
        self.redraw();
        // Hover input can starve the last frame too. Only the dispatch that
        // ended the drag owns it, not ReleaseCapture's nested notification.
        if dragging && self.state.borrow().press.is_none() {
            unsafe {
                let _ = UpdateWindow(self.hwnd);
            }
        }
        Ok(Some(LRESULT(0)))
    }
}

#[test]
fn open_cancel_stops_selection_and_clears_window_error() -> AppResult<()> {
    crate::check::isolate();
    let _sta = shell::Apartment::enter()?;
    // Hidden, stock icons, no Explorer session. The callback never launches.
    let items = vec![Item {
        name: "fixture".into(),
        source: std::env::current_exe().unwrap().into(),
    }];
    let source = Source::new(&items, false)?;
    let app = Window::build(items, source, None, false, false, None, true)?;
    let target = app.state.borrow().bind(0);
    for (code, attempts) in [
        (E_ACCESSDENIED, 1),
        (ERROR_CANCELLED.to_hresult(), 1),
        (S_OK, 2),
    ] {
        let mut calls = 0;
        app.open_selection(vec![target.clone(), target.clone()], |_| {
            assert_eq!(app.mode.get(), Mode::Open);
            calls += 1;
            shell::Invocation::from_result(code.ok())
        });
        assert_eq!(calls, attempts);
        assert_eq!(app.mode.get(), Mode::Idle);
        assert_eq!(
            *app.last_error.borrow(),
            (code == E_ACCESSDENIED).then(|| error(code.into()))
        );
    }
    app.check_error()
}

#[test]
fn review_layout_drag_in_private_window() -> AppResult<()> {
    use crate::{check, model::Rect, screens::Monitor};
    check::menus::private(|| {
        // Exercise the real HWND with stock glyphs, no Explorer session,
        // watcher, clipboard registration, preferences or Shell drag target.
        let dir = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .to_owned();
        let items: Vec<_> = ["one", "two"]
            .into_iter()
            .map(|name| Item {
                source: dir.join(name).into(),
                name: name.into(),
            })
            .collect();
        let source = Source::new(&items, false)?;
        let mut app = Window::build(items, source, None, false, false, None, true)?;
        assert_eq!(app.controls, Controls::CopyFixture);
        assert_eq!(Controls::resolve(None, false), Controls::Interactive);
        app.0.controls = Controls::resolve(Some(false), false);
        assert_eq!(app.controls, Controls::Samples);
        let hwnd = app.hwnd;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        let bounds = Rect {
            left: -640,
            top: 0,
            right: 720,
            bottom: 520,
        };
        app.state.borrow_mut().resize(Layout {
            bounds,
            monitors: vec![
                Monitor {
                    id: "main".into(),
                    work: Rect { left: 0, ..bounds },
                    dpi: 144,
                },
                Monitor {
                    id: "left".into(),
                    work: Rect { right: 0, ..bounds },
                    dpi: 96,
                },
            ],
        })?;
        let center = |r: Rect| Point {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        let send = |msg, flags, p: Point| {
            let at =
                ((p.x - bounds.left) as u16 as u32) | (((p.y - bounds.top) as u16 as u32) << 16);
            check::send_owned(hwnd, msg, flags, at as isize);
        };
        let initial = app.state.borrow().desktop.icon_frame(0).icon;
        let first = center(initial);
        let left = Point { x: -345, y: 165 };
        // Hover entry and exit must each invalidate; crossing blank cells
        // afterwards should not schedule another paint.
        for (at, repaint) in [
            (first, true),
            (left, true),
            (Point { x: -330, ..left }, false),
        ] {
            unsafe { UpdateWindow(hwnd) }.ok().map_err(error)?;
            send(WM_MOUSEMOVE, 0, at);
            assert_eq!(
                unsafe { GetUpdateRect(hwnd, None, false) }.as_bool(),
                repaint
            );
        }
        // Generated trials must reject both normal and coalesced drags.
        for moved in [true, false] {
            send(WM_LBUTTONDOWN, 1, first);
            if moved {
                send(WM_MOUSEMOVE, 1, left);
            }
            send(WM_LBUTTONUP, 0, left);
            assert_eq!(app.state.borrow().desktop.icon_frame(0).icon, initial);
        }
        app.0.controls = Controls::resolve(Some(true), false);
        assert_eq!(app.controls, Controls::Review);
        let icon = |i| app.state.borrow().desktop.icon_frame(i).icon;
        let down = |p, ctrl| {
            send(WM_LBUTTONDOWN, if ctrl { 9 } else { 1 }, p);
            assert_eq!(unsafe { GetCapture() }, hwnd);
            let s = app.state.borrow();
            assert!(s.press.as_ref().unwrap().click.is_none());
        };
        let ghosts = || {
            app.state
                .borrow()
                .desktop
                .frames()
                .into_iter()
                .filter(|f| f.ghost)
                .map(|f| (f.id, f.icon))
                .collect::<Vec<_>>()
        };
        let start = [icon(0), icon(1)];
        send(WM_RBUTTONDOWN, 2, first);
        assert!(app.state.borrow().press.is_none());
        send(WM_LBUTTONDBLCLK, 1, first);
        assert!(app.state.borrow().press.as_ref().unwrap().click.is_none());
        send(WM_LBUTTONUP, 0, first);
        down(first, false);
        app.paint(None)?;
        let before = app.state.borrow_mut().canvas.dib.pixels().to_vec();
        let near = Point {
            x: left.x - 3,
            y: left.y - 4,
        };
        send(WM_MOUSEMOVE, 1, near);
        assert_eq!(center(ghosts()[0].1), near);
        send(WM_MOUSEMOVE, 1, left);
        let preview = ghosts();
        assert_eq!(preview.len(), 1);
        assert_eq!(center(preview[0].1), left);
        assert!(preview[0].1.left < 0 && icon(0) == start[0]);
        app.paint(None)?;
        {
            let mut state = app.state.borrow_mut();
            let dib = &mut state.canvas.dib;
            let stride = dib.w;
            let after = dib.pixels();
            let r = preview[0].1;
            assert!((r.top..r.bottom).any(|y| {
                let i = ((y - bounds.top) * stride + r.left - bounds.left) as usize;
                let row = i..i + (r.right - r.left) as usize;
                before[row.clone()] != after[row]
            }));
        }
        send(WM_LBUTTONUP, 0, left);
        let snapped = Point { x: -371, y: 125 };
        assert_eq!(center(icon(0)), snapped);
        assert!(ghosts().is_empty() && unsafe { GetCapture() }.is_invalid());

        // A coalesced mouse move can first reach the threshold on release.
        down(center(icon(0)), false);
        send(WM_LBUTTONUP, 0, first);
        assert_eq!(icon(0), start[0]);
        down(center(icon(1)), true);
        send(WM_LBUTTONUP, 8, center(icon(1)));
        assert!(app.state.borrow().desktop.selection().eq([0, 1]));
        down(first, false);
        send(WM_MOUSEMOVE, 1, left);
        assert_eq!(ghosts().len(), 2);
        check::send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
        send(WM_LBUTTONUP, 0, left);
        assert!(!app.closed.get() && ghosts().is_empty());
        assert_eq!([icon(0), icon(1)], start);

        down(first, false);
        send(WM_MOUSEMOVE, 1, left);
        let preview = ghosts();
        send(WM_LBUTTONUP, 0, left);
        assert_eq!(preview.len(), 2);
        assert_eq!(center(preview[0].1), left);
        assert_eq!(center(icon(0)), snapped);
        assert_eq!(center(icon(1)), Point { x: -371, y: 225 });
        down(first, false);
        send(WM_MOUSEMOVE, 1, Point { x: 560, y: 410 });
        assert!(app.state.borrow().desktop.marquee().is_some());
        send(WM_LBUTTONUP, 0, Point { x: 560, y: 410 });
        assert!(app.state.borrow().desktop.selection().next().is_none());
        assert!(!app.controller.active() && app.save_layout()? == 0);
        check::send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
        assert!(app.closed.get(), "read-only review still exits on Escape");
        app.check_error()
    })
}

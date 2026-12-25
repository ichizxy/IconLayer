use super::*;
use crate::{
    model::{
        Mods, Rect,
        board::{Intent, Part},
    },
    settings::containers,
};
use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};

pub(super) fn point(l: LPARAM) -> Point {
    Point {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

pub(super) fn local(hwnd: HWND, l: LPARAM) -> AppResult<Point> {
    let p = point(l);
    let mut at = POINT { x: p.x, y: p.y };
    unsafe { ScreenToClient(hwnd, &mut at) }
        .ok()
        .map_err(error)?;
    Ok(Point { x: at.x, y: at.y })
}

fn center(r: Rect) -> Point {
    Point {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

impl Preview {
    fn sync_target(&self) -> AppResult<()> {
        // A merge may have consumed the panel that owned the press.
        let favorites = {
            let stage = self.stage.borrow();
            let board = &stage.desktop.board;
            let ws = board.workspace();
            let panel = ws.panel(self.panel.get()).unwrap_or(&ws.panels[0]);
            self.panel.set(panel.id);
            panel.active_tab().name == "常用"
        };
        if self.lens.is_some() {
            Ok(())
        } else {
            self.rail.target(favorites)
        }
    }

    fn design(&self, design: Design) -> AppResult<()> {
        if self.stage.borrow().desktop.board.design() == design {
            return Ok(());
        }
        self.apply(Preferences {
            mode: desktop_settings::Mode::from_design(design),
            ..self.settings.current()
        })
    }

    fn apply(&self, next: Preferences) -> AppResult<()> {
        self.stage.borrow_mut().apply(&next)?;
        let design = next.mode.design();
        self.settings.commit(next)?;
        self.rail.select(design, true)
    }

    // Both editors run a nested message loop. Keep dispatching frames, but
    // never borrow the sample across it or allow a second editor to enter.
    fn modal<T>(&self, edit: impl FnOnce() -> AppResult<Option<T>>) -> AppResult<Option<T>> {
        unsafe {
            let _ = EnableWindow(self.hwnd, false);
        }
        let answer = edit();
        if !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return Ok(None);
        }
        unsafe {
            let _ = EnableWindow(self.hwnd, true);
            let _ = SetFocus(Some(self.hwnd));
        }
        self.advance();
        answer
    }

    fn global(&self) -> AppResult<()> {
        self.release();
        let current = self.settings.current();
        if let Some(next) = self.modal(|| self.settings.edit(self.hwnd, &current))?
            && next != current
        {
            self.apply(next)?;
        }
        Ok(())
    }

    pub(super) fn command(&self, id: i32, sender: HWND) -> AppResult<()> {
        if (!(rail::FIRST..=rail::LAST).contains(&id) && !rail::ACTIONS.contains(&id))
            || self.rail.child(id)? != sender
            || !unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
            || !unsafe { IsWindowEnabled(sender) }.as_bool()
        {
            return Ok(());
        }
        self.advance();
        match id {
            frame::CLOSE => {
                return unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                    .map_err(error);
            }
            frame::MINIMIZE => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                return Ok(());
            },
            rail::LIGHT => self.rail.switch_light(false)?,
            rail::GLOBAL => self.global()?,
            rail::EDIT => self.edit(self.panel.get())?,
            _ => self.design(rail::design(id).unwrap())?,
        }
        if unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            self.invalidate();
            self.schedule();
        }
        Ok(())
    }

    fn end_capture(&self) -> bool {
        self.unpainted_move.set(None);
        self.captured.take()
    }

    pub(super) fn release(&self) {
        if self.end_capture() {
            self.stage.borrow_mut().desktop.cancel();
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
    }

    fn edit(&self, panel: PanelId) -> AppResult<()> {
        self.release();
        self.panel.set(panel);
        self.sync_target()?;
        let (original, design) = {
            let stage = self.stage.borrow();
            let board = &stage.desktop.board;
            (board.workspace().clone(), board.design())
        };
        let mut r = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut r) }.map_err(error)?;
        let work = work_area(unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) })?;
        let mid = (work.left + work.right) / 2;
        let at = POINT {
            x: if work.right - r.right >= r.left - work.left {
                r.right.min(mid)
            } else {
                r.left.max(mid + 1)
            },
            y: (r.top + r.bottom) / 2,
        };
        let mut prefs = self.settings.current();
        let result = self.modal(|| {
            containers::edit_preview(
                self.hwnd,
                at,
                &original,
                panel,
                design,
                &mut prefs.icons,
                &mut |draft| {
                    self.advance();
                    self.stage.borrow_mut().desktop.set_workspace(draft.clone());
                    self.invalidate();
                    self.schedule();
                    Ok(())
                },
            )
        });
        if unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            let final_state = result.as_ref().ok().and_then(Option::as_ref);
            self.stage
                .borrow_mut()
                .desktop
                .set_workspace(final_state.cloned().unwrap_or(original));
            if final_state.is_some() && prefs != self.settings.current() {
                self.settings.commit(prefs.clone())?;
                self.stage.borrow_mut().canvas.icons = std::sync::Arc::new(prefs.icons);
                self.invalidate();
            }
            self.sync_target()?;
        }
        result.map(|_| ())
    }

    fn tab(&self, focused: i32) -> AppResult<()> {
        let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let mut buttons = Vec::with_capacity(1 + rail::ACTIONS.len());
        for id in std::iter::once(self.rail.selected()).chain(rail::ACTIONS) {
            let button = self.rail.child(id)?;
            if unsafe { IsWindowEnabled(button) }.as_bool() {
                buttons.push((id, button));
            }
        }
        let mut stage = self.stage.borrow_mut();
        let d = &mut stage.desktop;
        // Clicks raise frames in paint order. Keep live tab stops in creation order.
        let mut order: Vec<_> = d.board.frames().iter().collect();
        order.sort_unstable_by_key(|f| f.id);
        let panels = order.len();
        let current = match focused {
            rail::FIRST..=rail::LAST => panels,
            id if let Some(i) = buttons.iter().position(|(n, _)| *n == id) => panels + i,
            _ => order
                .iter()
                .position(|f| f.id == self.panel.get())
                .unwrap_or(0),
        };
        let count = panels + buttons.len();
        let step = if reverse { count - 1 } else { 1 };
        let index = (current + step) % count;
        let focus = if let Some(next) = order.get(index) {
            self.panel.set(next.id);
            let at = next
                .slots
                .first()
                .map_or_else(|| center(next.grip), |s| center(s.icon));
            d.move_to(at);
            d.sync_board();
            self.hwnd
        } else {
            buttons[index - panels].1
        };
        drop(stage);
        unsafe {
            SendMessageW(
                self.hwnd,
                WM_CHANGEUISTATE,
                Some(WPARAM((UIS_CLEAR | UISF_HIDEFOCUS << 16) as _)),
                None,
            );
            let _ = SetFocus(Some(focus));
        }
        Ok(())
    }

    fn key(&self, key: VIRTUAL_KEY) -> AppResult<bool> {
        if key == VK_ESCAPE {
            if self.captured.get() {
                self.release();
            } else {
                unsafe { PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                    .map_err(error)?;
            }
            return Ok(true);
        }
        if self.captured.get() {
            return Ok(false);
        }
        if self.lens.is_some() && !matches!(key, VK_LEFT | VK_RIGHT | VK_RETURN | VK_F2 | VK_APPS) {
            return Ok(false);
        }
        if key == VK_L {
            if unsafe { IsWindowEnabled(self.rail.child(rail::LIGHT)?) }.as_bool() {
                self.rail.switch_light(false)?;
            }
            return Ok(true);
        }
        if key == VK_F3 {
            self.global()?;
            return Ok(true);
        }
        let focused = unsafe { GetDlgCtrlID(GetFocus()) };
        if key == VK_TAB {
            self.tab(focused)?;
            return Ok(true);
        }
        let radio = (rail::FIRST..=rail::LAST).contains(&focused);
        let choice = match key {
            VK_LEFT | VK_UP if radio => Some(if focused == rail::FIRST {
                rail::LAST
            } else {
                focused - 1
            }),
            VK_RIGHT | VK_DOWN if radio => Some(if focused == rail::LAST {
                rail::FIRST
            } else {
                focused + 1
            }),
            _ => rail::shortcut(key),
        };
        if let Some(id) = choice {
            self.design(rail::design(id).unwrap())?;
            if radio {
                unsafe {
                    let _ = SetFocus(Some(self.rail.child(id)?));
                }
            }
            return Ok(true);
        }
        if key == VK_F5 {
            let dpi = self.stage.borrow().dpi;
            let mut stage = Stage::new(dpi, motion_enabled())?;
            stage.apply(&self.settings.current())?;
            self.rail.switch_light(true)?;
            self.panel.set(stage.desktop.board.frames()[0].id);
            self.stage.replace(stage);
            self.wheel.set(WheelSteps::default());
            return Ok(true);
        }
        let mut stage = self.stage.borrow_mut();
        let d = &mut stage.desktop;
        let frames = d.board.frames();
        let current = frames
            .iter()
            .position(|f| f.id == self.panel.get())
            .unwrap_or(0);
        let panel = frames[current].id;
        match key {
            VK_LEFT | VK_RIGHT => {
                d.board.cycle(panel, if key == VK_LEFT { -1 } else { 1 });
            }
            VK_SPACE | VK_RETURN => {
                if let Some(r) = frames[current].fold {
                    let at = center(r);
                    let now = Instant::now();
                    if d.board.down_at(at, now) {
                        d.board.up_at(at, now)?;
                    }
                } else {
                    drop(stage);
                    self.edit(panel)?;
                    return Ok(true);
                }
            }
            VK_F2 | VK_APPS => {
                drop(stage);
                self.edit(panel)?;
                return Ok(true);
            }
            _ => return Ok(false),
        }
        d.sync_board();
        Ok(true)
    }

    pub(super) fn input(&self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<Option<LRESULT>> {
        if !matches!(
            msg,
            WM_SETFOCUS
                | WM_KILLFOCUS
                | WM_CANCELMODE
                | WM_CAPTURECHANGED
                | WM_KEYDOWN
                | WM_CONTEXTMENU
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_MOUSEMOVE
                | WM_MOUSELEAVE
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
        ) {
            return Ok(None);
        }
        if !unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
            && !matches!(msg, WM_KILLFOCUS | WM_CANCELMODE)
        {
            return Ok(Some(LRESULT(0)));
        }
        self.advance();
        let p = self.rail.local(point(l));
        let mut redraw = true;
        let mut overdue = false;
        let sample_capture = self.lens.is_none() && self.captured.get();
        let dragging = sample_capture && msg != WM_MOUSEMOVE && {
            let board = &self.stage.borrow().desktop.board;
            board.dragging() || msg == WM_LBUTTONUP && board.starts_drag(p)
        };
        match msg {
            WM_SETFOCUS => {}
            WM_CAPTURECHANGED if !self.captured.get() => {}
            WM_KILLFOCUS | WM_CANCELMODE | WM_CAPTURECHANGED => {
                self.release();
                self.stage.borrow_mut().desktop.leave();
            }
            WM_MOUSELEAVE => self.stage.borrow_mut().desktop.leave(),
            WM_LBUTTONDOWN if p.y < 0 => return Ok(None),
            WM_MOUSEMOVE if p.y < 0 && !self.captured.get() => {
                self.stage.borrow_mut().desktop.leave();
            }
            WM_MOUSEMOVE => {
                unsafe {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    });
                }
                let d = &mut self.stage.borrow_mut().desktop;
                if d.board.capturing() {
                    d.board.move_to_at(p, Instant::now());
                    d.sync_board();
                    overdue = sample_capture
                        && d.board.dragging()
                        && crate::animation::drag_paint_due(&self.unpainted_move);
                } else {
                    redraw = d.move_to(p);
                }
                let cursor = match d.board.hit(p).map(|h| h.part) {
                    Some(Part::Fold | Part::More | Part::Tab(_) | Part::Column(_) | Part::Pan) => {
                        IDC_HAND
                    }
                    Some(Part::Grip) => IDC_SIZEALL,
                    Some(Part::Resize { x: 0, .. }) => IDC_SIZENS,
                    Some(Part::Resize { y: 0, .. } | Part::Divider(_)) => IDC_SIZEWE,
                    Some(Part::Resize { x, y }) if x == y => IDC_SIZENWSE,
                    Some(Part::Resize { .. }) => IDC_SIZENESW,
                    _ => IDC_ARROW,
                };
                unsafe {
                    SetCursor(LoadCursorW(None, cursor).ok());
                }
            }
            WM_LBUTTONDOWN => {
                unsafe {
                    let _ = SetFocus(Some(self.hwnd));
                    SetCapture(self.hwnd);
                }
                self.unpainted_move.set(None);
                self.captured.set(true);
                let d = &mut self.stage.borrow_mut().desktop;
                if let Some(hit) = d.board.hit(p) {
                    self.panel.set(hit.panel);
                }
                if !d.board.down_at(p, Instant::now()) {
                    d.down(
                        p,
                        Mods {
                            ctrl: w.0 & 8 != 0,
                            shift: w.0 & 4 != 0,
                        },
                    );
                }
                d.sync_board();
            }
            WM_LBUTTONUP if self.end_capture() => {
                let intent = {
                    let d = &mut self.stage.borrow_mut().desktop;
                    let intent = if d.board.capturing() {
                        d.board.up_at(p, Instant::now())?
                    } else {
                        d.move_to(p);
                        if d.shelf_drag(p) {
                            d.drop_shelf(p)?;
                        } else {
                            d.up(p);
                        }
                        None
                    };
                    d.sync_board();
                    intent
                };
                unsafe {
                    let _ = ReleaseCapture();
                }
                match intent {
                    Some(Intent::More(panel)) => self.edit(panel)?,
                    Some(Intent::Sort(tab, order)) => {
                        let d = &mut self.stage.borrow_mut().desktop;
                        let mut ws = d.board.workspace().clone();
                        if let Some(page) = ws
                            .panels
                            .iter_mut()
                            .flat_map(|p| &mut p.tabs)
                            .find(|t| t.id == tab)
                        {
                            page.sort = Some(order);
                            d.set_workspace(ws);
                        }
                    }
                    None => {}
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let p = self.rail.local(local(self.hwnd, l)?);
                let d = &mut self.stage.borrow_mut().desktop;
                let mut delta = (w.0 >> 16) as i16 as i32;
                if msg == WM_MOUSEHWHEEL {
                    delta = -delta;
                }
                let zoom = msg == WM_MOUSEWHEEL && w.0 & MK_CONTROL.0 as usize != 0;
                let mut wheel = self.wheel.get();
                let delta = wheel.filter(&d.board, p, zoom, delta).unwrap_or_default();
                self.wheel.set(wheel);
                redraw = if zoom {
                    !self.captured.get() && d.board.step_view(p, delta / 120)
                } else {
                    ((msg == WM_MOUSEHWHEEL || w.0 & MK_SHIFT.0 as usize != 0)
                        && d.board.pan_details(p, delta))
                        || d.board.wheel_delta(p, delta)
                };
                d.sync_board();
            }
            WM_CONTEXTMENU => {
                let panel = if l.0 == -1 {
                    Some(self.panel.get())
                } else {
                    let p = self.rail.local(local(self.hwnd, l)?);
                    if p.y < 0 {
                        return Ok(None);
                    }
                    self.stage.borrow().desktop.board.hit(p).map(|h| h.panel)
                };
                if let Some(id) = panel.filter(|&id| {
                    self.stage
                        .borrow()
                        .desktop
                        .board
                        .workspace()
                        .panel(id)
                        .is_some()
                }) {
                    self.edit(id)?;
                }
            }
            WM_KEYDOWN
                if matches!(VIRTUAL_KEY(w.0 as u16), VK_L | VK_F3) && l.0 & (1 << 30) != 0 => {}
            WM_KEYDOWN if self.key(VIRTUAL_KEY(w.0 as u16))? => {}
            _ => return Ok(None),
        }
        if !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            return Ok(Some(LRESULT(0)));
        }
        if matches!(
            msg,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
        ) {
            self.sync_target()?;
        }
        if redraw {
            self.invalidate();
            // UpdateWindow can dispatch WM_PAINT synchronously. The stage
            // must be free, and only the outer release saw an active drag.
            if overdue || dragging && !self.captured.get() {
                unsafe {
                    let _ = UpdateWindow(self.hwnd);
                }
            }
        }
        self.schedule();
        Ok(Some(LRESULT(0)))
    }
}

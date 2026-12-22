//! Modal only for the owner. Non-activating panels need neither a hook nor
//! mouse capture. An outside press stays queued for the original recipient.
use super::{
    Loader, Row, Style, access,
    layout::{Panel, accelerator, folder_command},
    paint::Skin,
    window::Popup,
};
use crate::{
    AppResult,
    failure::HostResult,
    menu::shortcuts,
    model::{Mods, Point, Rect},
    screens::{Layout, Monitor},
    shell::error,
};
use std::{
    ops::ControlFlow::{self, Break, Continue},
    rc::Rc,
    time::{Duration, Instant},
};
use ui_core::popup::{Anchor, Hit, Navigation, Scale, Travel};
use windows::Win32::{
    Foundation::*,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod trace;

#[cfg(test)]
use crate::check::menus::key_down;
#[cfg(not(test))]
fn key_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(key.0 as i32) < 0 }
}

pub(super) type Flow = ControlFlow<Option<usize>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hover {
    Expand(usize, usize),
    Change(usize, usize),
    Scroll(usize, i32),
}

pub(super) struct Session<'a> {
    pub owner: HWND,
    pub stack: Vec<Popup>,
    pub skin: Skin,
    pub work: Rect,
    local: &'a super::LocalPopup<'a>,
    load: &'a Loader<'a>,
    close: &'a dyn Fn(usize) -> AppResult<()>,
    hover: Option<(Instant, Hover)>,
    // An empty lazy branch can be retried explicitly or on pointer re-entry.
    empty_hover: Option<(HWND, usize)>,
    // The screen pixel at the last keyboard action belongs to the keyboard
    // even if a submenu or a scrolled row appears under the pointer.
    keyboard_at: Option<Point>,
    travel: Travel,
    press: Option<(HWND, usize, u32)>,
    // Even a cancelled click owns its release outside the popup.
    held: Option<u32>,
    wheel: i32,
    checked: Instant,
    #[cfg(test)]
    trace: Option<trace::Trace>,
}

pub(super) fn screen(layout: &Layout, at: POINT) -> AppResult<&Monitor> {
    layout
        .monitors
        .iter()
        .filter(|m| m.work.left < m.work.right && m.work.top < m.work.bottom)
        .min_by_key(|m| {
            let r = m.work;
            let dx = i64::from(at.x.abs_diff(at.x.clamp(r.left, r.right - 1)));
            let dy = i64::from(at.y.abs_diff(at.y.clamp(r.top, r.bottom - 1)));
            dx * dx + dy * dy
        })
        .ok_or_else(|| "找不到菜单所在的工作区".into())
}

impl<'a> Session<'a> {
    pub fn open(owner: HWND, at: POINT, rows: &[Row], style: Style) -> AppResult<Self> {
        let layout = Layout::physical()?;
        let monitor = screen(&layout, at)?;
        let skin = Skin::detect(Scale { dpi: monitor.dpi }, style)?;
        Self::create(owner, at, rows, skin, monitor.work)
    }

    pub fn create(owner: HWND, at: POINT, rows: &[Row], skin: Skin, work: Rect) -> AppResult<Self> {
        let anchor = Point { x: at.x, y: at.y };
        let panel = Panel::new(
            rows,
            skin.scale,
            work,
            Anchor::Root(anchor),
            skin.width(rows)?,
        )?;
        let root = Popup::open(owner, &skin, panel, "右键菜单".into())?;
        Ok(Self {
            owner,
            stack: vec![root],
            skin,
            work,
            load: &super::no_children,
            local: &|_, _| Ok(super::Local::Paint),
            close: &|_| Ok(()),
            hover: None,
            empty_hover: None,
            keyboard_at: None,
            travel: Travel::default(),
            press: None,
            held: None,
            wheel: 0,
            checked: Instant::now(),
            #[cfg(test)]
            trace: None,
        })
    }

    pub fn with_local(mut self, local: &'a super::LocalPopup<'a>) -> Self {
        self.local = local;
        self
    }

    pub fn with_loader(mut self, load: &'a Loader<'a>) -> Self {
        self.load = load;
        self
    }

    pub fn with_close(mut self, close: &'a dyn Fn(usize) -> AppResult<()>) -> Self {
        self.close = close;
        self
    }

    // Drop borrowed bitmaps and accessibility rows before notifying the
    // provider. On selection the caller keeps the open path for verification.
    fn collapse(&mut self, level: usize) -> AppResult<()> {
        while self.stack.len() > level + 1 {
            let child = self.stack.pop().unwrap();
            if self.empty_hover.is_some_and(|(hwnd, _)| hwnd == child.hwnd) {
                self.empty_hover = None;
            }
            if self.press.is_some_and(|(hwnd, _, _)| hwnd == child.hwnd) {
                self.press = None;
            }
            drop(child);
            let parent = &self.stack.last().unwrap().panel;
            if let Some(id) = parent.layout.selected.and_then(|i| parent.rows[i].lazy) {
                (self.close)(id)?;
            }
        }
        Ok(())
    }

    fn select(&mut self, level: usize, index: Option<usize>, reveal: bool) -> AppResult<()> {
        if self.stack.len() == level + 1
            && self.stack[level].panel.layout.selected == index
            && !reveal
        {
            return Ok(());
        }
        self.hover = None;
        self.collapse(level)?;
        let popup = &mut self.stack[level];
        if reveal {
            popup.panel.layout.select(index);
        } else {
            popup.panel.layout.selected = index;
        }
        popup.redraw(&self.skin, false)
    }

    fn expand(
        &mut self,
        level: usize,
        i: usize,
        keyboard: bool,
        valid: &dyn Fn() -> bool,
    ) -> HostResult<Flow> {
        self.hover = None;
        if self.stack.len() > level + 1 && self.stack[level].panel.layout.selected == Some(i) {
            return Ok(Continue(()));
        }
        self.collapse(level)?;
        let row = &self.stack[level].panel.rows[i];
        let rows = if let Some(id) = row.lazy {
            // Shell initialization can pump messages. Never hold a mutable
            // popup reference across it or use results from a stale session.
            if !valid() || !self.active()? {
                return Ok(Break(None));
            }
            {
                let rect = self.stack[level].panel.layout.item(i);
                let local = (self.local)(
                    id,
                    super::Trigger {
                        parent: self.stack[level].hwnd,
                        rect,
                    },
                )?;
                if !valid() || !self.active()? {
                    return Ok(Break(None));
                }
                match local {
                    super::Local::Selected(token) => return Ok(Break(Some(token))),
                    super::Local::Dismiss => return Ok(Break(None)),
                    super::Local::Return(point) => {
                        self.cancel_pointer();
                        self.keyboard_at = None;
                        self.held = None;
                        self.empty_hover = None;
                        if let Hit::Item(j) = self.stack[level].panel.layout.hit(point) {
                            self.move_to(level, j)?;
                        }
                        return Ok(Continue(()));
                    }
                    super::Local::Cancel => {
                        self.cancel_pointer();
                        self.held = None;
                        self.empty_hover = Some((self.stack[level].hwnd, i));
                        self.select(level, Some(i), true)?;
                        return Ok(Continue(()));
                    }
                    super::Local::Paint => {}
                }
            }
            let result = (self.load)(id);
            if !valid() || !self.active()? {
                return Ok(Break(None));
            }
            Rc::<[Row]>::from(result?)
        } else {
            Rc::from(row.children.as_slice())
        };
        if rows.is_empty() {
            if let Some(id) = row.lazy {
                (self.close)(id)?;
                if !valid() || !self.active()? {
                    return Ok(Break(None));
                }
            }
            // Keep the binding and focus, but never treat the matching
            // button-up as a second request to initialize this branch.
            self.empty_hover = Some((self.stack[level].hwnd, i));
            self.press = None;
            self.select(level, Some(i), true)?;
            return Ok(Continue(()));
        }
        self.empty_hover = None;
        let parent = &mut self.stack[level];
        parent.panel.layout.select(Some(i));
        let p = &parent.panel;
        let row = &p.rows[i];
        let anchor = p.layout.child_anchor(i);
        let width = self.skin.width(&rows)?;
        let mut panel = Panel::new(rows, self.skin.scale, self.work, anchor, width)?;
        if keyboard {
            panel.layout.select(panel.navigate(Navigation::Home));
        }
        parent.redraw(&self.skin, true)?;
        let child = Popup::open(self.owner, &self.skin, panel, row.caption().0)?;
        self.stack.push(child);
        Ok(Continue(()))
    }

    fn choose(
        &mut self,
        level: usize,
        i: usize,
        keyboard: bool,
        valid: &dyn Fn() -> bool,
    ) -> HostResult<Flow> {
        let Some(row) = self.stack[level].panel.rows.get(i).filter(|r| r.enabled()) else {
            return Ok(Continue(()));
        };
        if let Some(command) = row.command {
            return Ok(Break(Some(command)));
        }
        self.expand(level, i, keyboard, valid)
    }

    fn cancel_pointer(&mut self) {
        self.hover = None;
        self.press = None;
        self.travel = Travel::default();
    }

    fn keyboard_input(&mut self, at: POINT) {
        self.cancel_pointer();
        self.wheel = 0;
        self.keyboard_at = Some(Point { x: at.x, y: at.y });
    }

    fn key(&mut self, msg: &MSG, valid: &dyn Fn() -> bool) -> HostResult<Flow> {
        self.keyboard_input(msg.pt);
        let level = self.stack.len() - 1;
        let panel = &self.stack[level].panel;
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        // A held key may navigate, but must never activate a second level
        // that only appeared as a consequence of its first key-down.
        let navigation = match key {
            VK_HOME => Some(Navigation::Home),
            VK_END => Some(Navigation::End),
            VK_DOWN => Some(Navigation::Down),
            VK_UP => Some(Navigation::Up),
            VK_PRIOR => Some(Navigation::PageUp),
            VK_NEXT => Some(Navigation::PageDown),
            _ => None,
        };
        let repeat = msg.lParam.0 & (1 << 30) != 0;
        if repeat
            && !(msg.message == WM_KEYDOWN
                && (navigation.is_some() || matches!(key, VK_LEFT | VK_RIGHT)))
        {
            return Ok(Continue(()));
        }
        let ctrl = key_down(VK_CONTROL);
        let system = matches!(msg.message, WM_SYSKEYDOWN | WM_SYSCHAR);
        let alt = key_down(VK_MENU) || (system && msg.lParam.0 & (1 << 29) != 0);
        if matches!(msg.message, WM_CHAR | WM_SYSCHAR) {
            if !ctrl
                && (!system || alt)
                && let Some(ch) = char::from_u32(msg.wParam.0 as u32)
                && ch.is_alphanumeric()
            {
                return self.mnemonic(ch, valid);
            }
            return Ok(Continue(()));
        }
        // Only dispatch a unique, provider-bound accelerator. A Shell label
        // is not authority to bind a key. Highlighting overrides the default.
        let keys = Mods {
            ctrl,
            shift: key_down(VK_SHIFT),
        };
        if let Some(shortcut) = shortcuts::popup(key, keys, alt, system) {
            if panel.rows.iter().any(|r| r.folder) {
                if let Some(command) = folder_command(&panel.rows, shortcut) {
                    return Ok(Break(Some(command)));
                }
            } else if let Some(index) = accelerator(&panel.rows, shortcut) {
                return self.choose(level, index, true, valid);
            }
            if level == 0
                && let Some((parent, index)) = Row::forwarded(&panel.rows, shortcut)
            {
                if let Some(command) = panel.rows[parent].children[index].command {
                    return Ok(Break(Some(command)));
                }
                if let flow @ Break(_) = self.expand(level, parent, true, valid)? {
                    return Ok(flow);
                }
                return self.choose(level + 1, index, true, valid);
            }
            return Ok(Continue(()));
        }
        // Alt+Space and other system keys are not menu activations.
        let letter = (b'A' as u16..=b'Z' as u16).contains(&key.0)
            || (b'0' as u16..=b'9' as u16).contains(&key.0);
        if system || alt {
            if alt && !ctrl && letter {
                return self.mnemonic(key.0 as u8 as char, valid);
            }
            return Ok(Continue(()));
        }
        if ctrl && key != VK_ESCAPE {
            return Ok(Continue(()));
        }
        if let Some(key) = navigation {
            self.select(level, panel.navigate(key), true)?;
            return Ok(Continue(()));
        }
        match key {
            VK_ESCAPE | VK_LEFT if level > 0 => {
                self.collapse(level - 1)?;
                self.stack[level - 1].redraw(&self.skin, false)?;
            }
            VK_ESCAPE | VK_APPS | VK_F10 => return Ok(Break(None)),
            VK_RETURN | VK_SPACE | VK_RIGHT => {
                let row = match (panel.layout.selected, key) {
                    (None, VK_RETURN) => {
                        if let Some(command) = folder_command(&panel.rows, shortcuts::OPEN) {
                            return Ok(Break(Some(command)));
                        }
                        None
                    }
                    (selected, _) => selected,
                };
                if let Some(i) = row
                    && (key != VK_RIGHT || panel.rows[i].submenu())
                {
                    return self.choose(level, i, true, valid);
                }
            }
            _ if letter => {
                return self.mnemonic(key.0 as u8 as char, valid);
            }
            _ => unsafe {
                let _ = TranslateMessage(msg);
            },
        }
        Ok(Continue(()))
    }

    fn mnemonic(&mut self, ch: char, valid: &dyn Fn() -> bool) -> HostResult<Flow> {
        let level = self.stack.len() - 1;
        let p = &self.stack[level].panel;
        let matches: Vec<_> = p
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                (row.enabled() && row.caption().1 == Some(ch.to_ascii_uppercase())).then_some(i)
            })
            .collect();
        match matches.as_slice() {
            [] => {}
            [i] => return self.choose(level, *i, true, valid),
            _ => {
                let i = matches
                    .iter()
                    .find(|&&id| p.layout.selected.is_none_or(|s| id > s))
                    .unwrap_or(&matches[0]);
                self.select(level, Some(*i), true)?;
            }
        }
        Ok(Continue(()))
    }

    fn defer(&mut self, task: Hover, delay: u64) {
        if self.hover.is_none_or(|(_, event)| event != task) {
            self.hover = Some((Instant::now() + Duration::from_millis(delay), task));
        }
    }

    fn move_to(&mut self, level: usize, i: usize) -> AppResult<()> {
        let panel = &self.stack[level].panel;
        if panel.layout.selected == Some(i) && self.stack.len() > level + 1 {
            self.hover = None;
            return Ok(());
        }
        let row = &panel.rows[i];
        let open = row.enabled() && row.submenu();
        let selected = row.enabled().then_some(i);
        self.select(level, selected, false)?;
        if open && self.empty_hover != Some((self.stack[level].hwnd, i)) {
            self.defer(Hover::Expand(level, i), 220);
        } else {
            self.hover = None;
        }
        Ok(())
    }

    fn scroll(&mut self, level: usize, ticks: i32) -> AppResult<()> {
        self.cancel_pointer();
        self.collapse(level)?;
        let popup = &mut self.stack[level];
        popup.panel.layout.scroll(ticks);
        popup.redraw(&self.skin, false)
    }

    fn timer(&mut self, valid: &dyn Fn() -> bool) -> HostResult<Flow> {
        if let Some((time, task)) = self.hover
            && Instant::now() >= time
        {
            self.hover = None;
            match task {
                Hover::Expand(level, i) => return self.expand(level, i, false, valid),
                Hover::Change(level, i) => {
                    if let Some(point) = self.travel.last {
                        self.travel.start(level, i, point);
                    }
                    self.move_to(level, i)?;
                }
                Hover::Scroll(level, direction) => {
                    self.scroll(level, direction)?;
                    if self.stack[level].panel.layout.can_scroll(direction) {
                        self.defer(task, 85);
                    }
                }
            }
        }
        Ok(Continue(()))
    }

    fn mouse_point(&self, level: usize, msg: &MSG) -> Point {
        let mut p = Point {
            x: msg.lParam.0 as i16 as i32,
            y: (msg.lParam.0 >> 16) as i16 as i32,
        };
        if msg.message != WM_MOUSEWHEEL {
            let area = self.stack[level].panel.layout.area;
            p.x += area.left;
            p.y += area.top;
        }
        p
    }

    fn mouse(&mut self, level: usize, msg: &MSG, valid: &dyn Fn() -> bool) -> HostResult<Flow> {
        let p = self.mouse_point(level, msg);
        // USER32 can re-hit-test stationary pixels on window changes.
        // Compare in screen coordinates across the entire popup stack, not
        // by HWND, row index or a fresh (possibly newer) cursor query.
        if msg.message == WM_MOUSEMOVE && self.keyboard_at == Some(p) {
            return Ok(Continue(()));
        }
        if matches!(
            msg.message,
            WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN
        ) {
            self.keyboard_at = None;
        }
        if msg.message == WM_MOUSEWHEEL {
            let level = self
                .stack
                .iter()
                .rposition(|popup| popup.panel.layout.area.contains(p))
                .unwrap_or(self.stack.len() - 1);
            self.wheel -= (msg.wParam.0 >> 16) as i16 as i32;
            let ticks = self.wheel / WHEEL_DELTA as i32;
            self.wheel %= WHEEL_DELTA as i32;
            if ticks != 0 && self.stack[level].panel.layout.can_scroll(ticks) {
                self.scroll(level, ticks * 3)?;
            }
            return Ok(Continue(()));
        }
        let panel = &self.stack[level].panel;
        let hit = panel.layout.hit(p);
        if msg.message == WM_MOUSEMOVE {
            if self
                .empty_hover
                .is_some_and(|(hwnd, i)| hwnd != msg.hwnd || !matches!(hit, Hit::Item(j) if j == i))
            {
                self.empty_hover = None;
            }
            // Crossing a row or panel disarms the original click. A return
            // trip (possibly after a lazy expansion) must not invoke it.
            if self.press.is_some_and(|(hwnd, i, _)| {
                hwnd != msg.hwnd || !matches!(hit, Hit::Item(j) if j == i)
            }) {
                self.press = None;
            }
            // The path to a tall child may leave both the parent panel and
            // the owner. Stop its hover timer even across that empty gap.
            if msg.pt.x == p.x && msg.pt.y == p.y {
                unsafe {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: msg.hwnd,
                        dwHoverTime: 0,
                    });
                }
            }
            if self.travel.last == Some(p) {
                return Ok(Continue(()));
            }
            match hit {
                Hit::Item(i) => {
                    let child = self
                        .stack
                        .get(level + 1)
                        .and_then(|popup| panel.layout.corridor(&popup.panel.layout));
                    let delay = self.travel.delay(level, i, p, child);
                    if child.is_some() && panel.rows[i].separator() {
                        // Separators are not competing selections.
                        self.hover = None;
                    } else if delay {
                        // Continue protecting a slowly moving pointer. Once
                        // it rests on the sibling the timer selects it.
                        self.hover = Some((
                            Instant::now() + Duration::from_millis(350),
                            Hover::Change(level, i),
                        ));
                    } else {
                        self.move_to(level, i)?;
                    }
                }
                Hit::Scroll(direction) => {
                    self.travel = Travel::default();
                    self.defer(Hover::Scroll(level, direction), 200);
                }
                Hit::None => {
                    self.travel = Travel::default();
                    self.hover = None;
                }
            }
        } else if matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
            self.held = Some(if msg.message == WM_LBUTTONDOWN {
                WM_LBUTTONUP
            } else {
                WM_RBUTTONUP
            });
            self.hover = None;
            self.press = None;
            match hit {
                Hit::Scroll(direction) => self.scroll(level, direction)?,
                Hit::Item(i) if panel.rows[i].enabled() => {
                    self.press = Some((msg.hwnd, i, msg.message));
                    self.travel.start(level, i, p);
                    if panel.rows[i].submenu() {
                        return self.expand(level, i, false, valid);
                    }
                    self.select(level, Some(i), false)?;
                }
                _ => {}
            }
        } else if let (Some((hwnd, i, button)), Hit::Item(j)) = (self.press.take(), hit)
            && hwnd == msg.hwnd
            && i == j
            && matches!(
                (button, msg.message),
                (WM_LBUTTONDOWN, WM_LBUTTONUP) | (WM_RBUTTONDOWN, WM_RBUTTONUP)
            )
        {
            return self.choose(level, i, false, valid);
        }
        Ok(Continue(()))
    }

    fn active(&self) -> AppResult<bool> {
        if unsafe { GetFocus() } != self.owner || !unsafe { IsWindowVisible(self.owner) }.as_bool()
        {
            return Ok(false);
        }
        for popup in &self.stack {
            if !popup.valid()? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // Return the message actually handled so the isolated driver can await
    // each posted input without sleeping, using exactly this production pump.
    pub fn step(&mut self, valid: &dyn Fn() -> bool) -> HostResult<(Option<MSG>, Flow)> {
        if self.checked.elapsed() >= Duration::from_millis(100) {
            self.checked = Instant::now();
            if !valid() {
                return Ok((None, Break(None)));
            }
        }
        let mut msg = MSG::default();
        let queued = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) }.as_bool();
        if !self.active()? {
            return Ok((None, Break(None)));
        }
        if !queued {
            #[cfg(test)]
            let before = self.trace_before(None);
            let flow = self.timer(valid)?;
            #[cfg(test)]
            self.trace_after(before);
            if flow.is_break() {
                return Ok((None, flow));
            }
            let result =
                unsafe { MsgWaitForMultipleObjectsEx(None, 25, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            if result == WAIT_FAILED {
                return Err(error(windows::core::Error::from_thread()).into());
            }
            return Ok((None, Continue(())));
        }
        let inside = self.stack.iter().any(|p| p.hwnd == msg.hwnd);
        if msg.message == WM_QUIT
            || (msg.message == WM_SYSKEYDOWN && msg.wParam.0 == VK_F4.0 as usize)
            || (!inside
                && matches!(
                    msg.message,
                    WM_LBUTTONDOWN
                        | WM_RBUTTONDOWN
                        | WM_MBUTTONDOWN
                        | WM_XBUTTONDOWN
                        | WM_LBUTTONDBLCLK
                        | WM_RBUTTONDBLCLK
                        | WM_NCLBUTTONDOWN
                        | WM_NCRBUTTONDOWN
                        | WM_NCMBUTTONDOWN
                        | WM_NCXBUTTONDOWN
                        | WM_POINTERDOWN
                ))
        {
            return Ok((None, Break(None)));
        }
        // Don't dispatch new sent messages between observing and removing
        // this input (a sent call may pump the queue itself).
        let flags = PM_REMOVE | PM_QS_INPUT | PM_QS_POSTMESSAGE | PM_QS_PAINT;
        if !unsafe { PeekMessageW(&mut msg, None, 0, 0, flags) }.as_bool() {
            return Ok((None, Continue(())));
        }
        let level = self.stack.iter().position(|p| p.hwnd == msg.hwnd);
        let ours = level.is_some() || msg.hwnd == self.owner;
        if self.held == Some(msg.message) {
            self.held = None;
            if level.is_none() {
                return Ok((Some(msg), Break(None)));
            }
        }
        #[cfg(test)]
        let before = self.trace_before(Some(&msg));
        let flow = match msg.message {
            WM_QUIT => {
                unsafe {
                    PostQuitMessage(msg.wParam.0 as i32);
                }
                Break(None)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_SYSCHAR if ours => self.key(&msg, valid)?,
            WM_KEYUP | WM_SYSKEYUP if ours => Continue(()),
            WM_MOUSEWHEEL if ours => self.mouse(0, &msg, valid)?,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
                if let Some(level) = level =>
            {
                self.mouse(level, &msg, valid)?
            }
            WM_MOUSEMOVE if ours => {
                if self
                    .keyboard_at
                    .is_some_and(|p| (p.x, p.y) != (msg.pt.x, msg.pt.y))
                {
                    self.keyboard_at = None;
                }
                self.empty_hover = None;
                self.cancel_pointer();
                Continue(())
            }
            WM_MOUSELEAVE if let Some(level) = level => {
                if self.empty_hover.is_some_and(|(hwnd, _)| hwnd == msg.hwnd) {
                    self.empty_hover = None;
                    self.travel = Travel::default();
                }
                if self.press.is_some_and(|(hwnd, _, _)| hwnd == msg.hwnd) {
                    self.press = None;
                }
                if self.hover.is_some_and(|(_, event)| match event {
                    Hover::Expand(i, _) | Hover::Change(i, _) | Hover::Scroll(i, _) => i == level,
                }) {
                    self.hover = None;
                    // Re-entry at the same pixel must rearm the hover.
                    self.travel = Travel::default();
                }
                Continue(())
            }
            access::ACTION if let Some(level) = level => {
                self.keyboard_input(msg.pt);
                let i = msg.wParam.0;
                if self.stack[level]
                    .panel
                    .rows
                    .get(i)
                    .is_some_and(Row::enabled)
                {
                    if msg.lParam.0 == 1 {
                        self.choose(level, i, true, valid)?
                    } else {
                        self.select(level, Some(i), true)?;
                        Continue(())
                    }
                } else {
                    Continue(())
                }
            }
            _ => {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                Continue(())
            }
        };
        #[cfg(test)]
        self.trace_after(before);
        if let Break(Some(_)) = flow
            && (!valid() || !self.active()?)
        {
            return Ok((Some(msg), Break(None)));
        }
        Ok((Some(msg), flow))
    }
}

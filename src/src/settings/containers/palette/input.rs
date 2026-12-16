//! Child windows expose native roles, state and ranges. Only their visible
//! surface is shared. All gesture capture is scoped to this dialog.
use super::*;
use windows::Win32::System::SystemServices::{MK_CONTROL, SS_NOTIFY};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}

pub(super) fn contains(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

pub(super) fn map(mut p: POINT, from: Option<HWND>, to: Option<HWND>) -> POINT {
    unsafe {
        MapWindowPoints(from, to, std::slice::from_mut(&mut p));
    }
    p
}

impl RailDrag {
    fn value(&mut self, x: i32, span: i32, fine: bool, current: i32) -> i32 {
        if self.fine != fine {
            // Re-anchor where the modifier changed, even mid-drag.
            self.initial = current;
            self.from = x;
            self.fine = fine;
        }
        let travel = if fine { span * 5 } else { span };
        self.initial + ((x - self.from) as f64 * ALPHA_SPAN as f64 / travel as f64).round() as i32
    }
}

impl Dialog {
    pub(in super::super) fn install_palette(&self, title: &str) -> AppResult<()> {
        let instance = unsafe { GetModuleHandleW(None) }.map_err(error)?.into();
        let add = |parent, id, class, caption: &str, style| unsafe {
            let ex = if id == QUICK {
                WS_EX_CONTROLPARENT
            } else {
                WINDOW_EX_STYLE(0)
            };
            let hwnd = CreateWindowExW(
                ex,
                class,
                &HSTRING::from(caption),
                WS_CHILD | style,
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(id as _)),
                Some(instance),
                None,
            )
            .map_err(error)?;
            if !SetWindowSubclass(hwnd, Some(procedure), id as usize, 0).as_bool() {
                return Err("无法初始化样式面板".to_owned());
            }
            Ok(hwnd)
        };
        let host = add(
            self.hwnd,
            QUICK,
            WC_STATIC,
            "",
            WS_GROUP | WINDOW_STYLE(SS_NOTIFY.0),
        )?;
        add(
            host,
            TRIGGER,
            WC_BUTTON,
            title,
            WS_GROUP | WS_TABSTOP | WS_VISIBLE | WINDOW_STYLE((BS_CHECKBOX | BS_PUSHLIKE) as u32),
        )?;
        for (i, recipe) in RECIPES.iter().enumerate() {
            let group = if i == 0 {
                WS_GROUP | WS_TABSTOP
            } else {
                WINDOW_STYLE(0)
            };
            add(
                host,
                SWATCH + i as i32,
                WC_BUTTON,
                recipe.name,
                WS_DISABLED | group | WINDOW_STYLE((BS_RADIOBUTTON | BS_PUSHLIKE) as u32),
            )?;
        }
        let h = add(
            host,
            RAIL,
            TRACKBAR_CLASSW,
            self.widget(ALPHA_TRACK).ok_or("缺少透明度滑轨")?.label,
            WS_DISABLED | WS_GROUP | WS_TABSTOP | WINDOW_STYLE(TBS_NOTICKS | TBS_FIXEDLENGTH),
        )?;
        configure_track(h, NumberField::Transparency);
        // On Appearance the palette borrows the full-size trackbar instead
        // of creating another hit area in front of the same setting.
        let main = self.child(ALPHA_TRACK);
        if !unsafe { SetWindowSubclass(main, Some(procedure), ALPHA_TRACK as _, 0) }.as_bool() {
            return Err("无法初始化透明度滑轨".into());
        }
        Ok(())
    }

    fn uses_main_rail(&self, h: HWND) -> bool {
        self.visible_alpha_track().is_some() && h == self.child(ALPHA_TRACK)
    }

    pub(super) fn exposed(&self, id: i32) -> bool {
        (id == TRIGGER || self.palette.open())
            && self.palette.presented.get().bounds(id).is_some()
            && unsafe {
                let h = self.quick(id);
                IsWindowVisible(h).as_bool() && IsWindowEnabled(h).as_bool()
            }
    }

    fn focus_tool(&self, id: i32) -> AppResult<bool> {
        let main = id == RAIL && self.visible_alpha_track().is_some();
        if !main && !self.exposed(id) {
            // A navigation key from a visible control can finish the reveal;
            // never focus a future HWND or queue an action for a later frame.
            self.animate(|m, _, _| m.unfold.snap(1.))?;
            unsafe { UpdateWindow(self.child(QUICK)).ok().map_err(error)? };
            if !self.exposed(id) {
                return Ok(false);
            }
        }
        let h = if main {
            self.child(ALPHA_TRACK)
        } else {
            self.quick(id)
        };
        unsafe {
            let _ = SetFocus(Some(h));
            Ok(GetFocus() == h)
        }
    }

    fn wheel(&self, w: WPARAM) -> AppResult<()> {
        let delta = self.palette.wheel.get() + (w.0 >> 16) as i16 as i32;
        self.palette.wheel.set(delta % WHEEL_DELTA as i32);
        self.set_transparency(self.palette_style().transparency + delta / WHEEL_DELTA as i32)
    }

    // The OS retains capture, focus, keyboard and range semantics. Intercept
    // only the precision modifier and detented wheel in the open palette.
    fn main_rail(&self, h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<bool> {
        let p = &self.palette;
        if msg == WM_CAPTURECHANGED || msg == WM_CANCELMODE || msg == WM_LBUTTONUP {
            p.precision.set(None);
        }
        if !p.open() {
            return Ok(false);
        }
        if msg == WM_KILLFOCUS && !unsafe { IsChild(self.child(QUICK), HWND(w.0 as _)) }.as_bool() {
            self.close_palette(false)?;
        }
        if !self
            .look
            .borrow()
            .scale
            .design
            .palette_style()
            .precision_rail
        {
            return Ok(false);
        }
        if msg == WM_MOUSEWHEEL && unsafe { GetCapture() }.is_invalid() {
            self.wheel(w)?;
            return Ok(true);
        }
        if msg == WM_MOUSEMOVE && unsafe { GetCapture() } == h {
            let fine = w.0 & MK_CONTROL.0 as usize != 0;
            if fine || p.precision.get().is_some() {
                let x = point(l).x;
                let current = self.palette_style().transparency;
                let mut drag = p.precision.get().unwrap_or(RailDrag {
                    from: x,
                    initial: current,
                    fine,
                });
                let value = drag.value(x, Rail::read(h, RECT::default()).span(), fine, current);
                p.precision.set(Some(drag));
                self.set_transparency(value)?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in super::super) fn palette_host(&self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<()> {
        let p = &self.palette;
        match msg {
            WM_SETTINGCHANGE => p.enabled.set(motion_enabled()),
            WM_SHOWWINDOW if w.0 == 0 => {}
            WM_SIZE if w.0 == SIZE_MINIMIZED as usize => {}
            WM_ACTIVATE if (w.0 & 0xffff) == WA_INACTIVE as usize => {}
            WM_CANCELMODE | WM_NCLBUTTONDOWN => return self.close_palette(false),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => return self.close_palette(true),
            WM_PARENTNOTIFY
                if p.open()
                    && matches!(
                        w.0 as u16 as u32,
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                    ) =>
            {
                let at = point(l);
                let inside = contains(self.geometry().host, at)
                    || self.visible_alpha_track().is_some_and(|track| {
                        track.area.contains(ui_core::Point { x: at.x, y: at.y })
                    });
                return if inside {
                    Ok(())
                } else {
                    self.close_palette(false)
                };
            }
            _ => return Ok(()),
        }
        if p.lifted() || p.wide() || p.drag.get().is_some() {
            self.collapse_palette()?;
        }
        let mut motion = p.motion.get();
        motion.settle();
        p.motion.set(motion);
        Ok(())
    }

    pub(in super::super) fn palette_key(
        &self,
        hwnd: HWND,
        key: VIRTUAL_KEY,
        ctrl: bool,
    ) -> AppResult<bool> {
        let main = self.palette.open() && self.uses_main_rail(hwnd);
        let owns = main || unsafe { IsChild(self.child(QUICK), hwnd) }.as_bool();
        let id = if main {
            RAIL
        } else {
            unsafe { GetDlgCtrlID(hwnd) }
        };
        if owns && !main && !self.exposed(id) {
            return Ok(true);
        }
        if self.palette.drag.get().is_some_and(|d| d.id() == TRIGGER) {
            // A captured stroke has one commit path: button-up. In
            // particular Enter and the arrow keys must not apply a recipe.
            if matches!(key, VK_ESCAPE | VK_TAB) {
                self.close_palette(true)?;
            }
            if key != VK_TAB {
                return Ok(true);
            }
        }
        // Native Tab follows Z order. Restore it even if Tab immediately
        // follows Escape before the closing spring has reached the footer.
        if key == VK_TAB && !self.palette.open() && self.palette.lifted.get() {
            self.collapse_palette()?;
        }
        if self.palette.open() {
            if key == VK_ESCAPE {
                self.close_palette(true)?;
                return Ok(true);
            }
            if !owns || ctrl && key == VK_TAB {
                self.close_palette(false)?;
                return Ok(false);
            }
        }
        if !owns {
            return Ok(false);
        }
        match key {
            VK_RETURN | VK_SPACE if id != RAIL => {
                if id == TRIGGER {
                    self.toggle_palette()?;
                } else {
                    self.recipe(id)?;
                }
            }
            _ if !self.palette.open() => return Ok(false),
            VK_TAB => {
                let reverse = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                let selected = (SWATCH..=LAST)
                    .find(|&i| send(self.quick(i), BM_GETCHECK, 0, 0) != 0)
                    .unwrap_or(SWATCH);
                self.focus_tool(match (id, reverse) {
                    (TRIGGER, false) | (RAIL, true) => selected,
                    (TRIGGER, true) | (SWATCH..=LAST, false) => RAIL,
                    _ => TRIGGER,
                })?;
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if id != RAIL => {
                let forward = matches!(key, VK_RIGHT | VK_DOWN);
                let next = match (id, forward) {
                    (LAST | TRIGGER, true) => SWATCH,
                    (SWATCH | TRIGGER, false) => LAST,
                    _ => id + if forward { 1 } else { -1 },
                };
                if self.focus_tool(next)? {
                    self.recipe(next)?;
                }
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT
                if id == RAIL =>
            {
                let n = self.palette_style().transparency;
                self.set_transparency(match key {
                    VK_HOME => ALPHA_MIN,
                    VK_END => ALPHA_MAX,
                    VK_PRIOR => n + page_step(NumberField::Transparency),
                    VK_NEXT => n - page_step(NumberField::Transparency),
                    VK_UP | VK_RIGHT => n + 1,
                    _ => n - 1,
                })?;
            }
            VK_RETURN if id == RAIL => self.close_palette(true)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn contact(&self, id: i32, down: bool) -> AppResult<()> {
        let p = &self.palette;
        let slot = if down { &p.pressed } else { &p.hot };
        // Keep the last point of contact for the spring's release tail.
        let old = slot.get();
        if id != 0 {
            slot.set(id);
        }
        self.animate(|m, t, on| {
            let axis = if down { &mut m.press } else { &mut m.hover };
            if id != 0 && old != 0 && old != id {
                axis.snap(0.);
            }
            axis.retarget(f64::from(id != 0), t, on);
        })
    }

    fn gesture(&self, drag: Drag, at: POINT, fine: bool) -> AppResult<()> {
        let targets = self.palette.presented.get();
        match drag {
            Drag::Tap => {}
            Drag::Armed(_) | Drag::Seeking(_) => {
                let p = &self.palette;
                let screen = map(at, Some(self.child(QUICK)), None);
                if let Drag::Armed(start) = drag {
                    let up = start.y - screen.y;
                    if up < self.look.borrow().scale.px(15) || 2 * up < (start.x - screen.x).abs() {
                        return Ok(());
                    }
                    self.toggle_palette()?;
                }
                if p.open() && p.drag.get().is_some() {
                    p.drag.set(Some(Drag::Seeking(screen)));
                    invalidate(self.child(QUICK));
                }
            }
            Drag::Rail(mut drag) => {
                if let Some(rail) = targets.rail {
                    let value =
                        drag.value(at.x, rail.span(), fine, self.palette_style().transparency);
                    self.palette.drag.set(Some(Drag::Rail(drag)));
                    self.set_transparency(value)?;
                }
            }
            Drag::Swatch { id, last } => {
                if let Some(target) = targets.swatch(at)
                    && last != target
                {
                    self.palette
                        .drag
                        .set(Some(Drag::Swatch { id, last: target }));
                    self.contact(target, true)?;
                    self.recipe(target)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn release_palette(&self) {
        if let Some(drag) = self.palette.drag.take() {
            unsafe {
                if GetCapture() == self.quick(drag.id()) {
                    let _ = ReleaseCapture();
                }
            }
            let mut m = self.palette.motion.get();
            m.press.snap(0.);
            self.palette.motion.set(m);
            invalidate(self.child(QUICK));
        }
    }

    fn leave_target(&self) -> AppResult<()> {
        self.contact(0, false)?;
        if self.palette.hot.get() == TRIGGER {
            self.reveal(false)?;
        }
        Ok(())
    }

    fn pointer(&self, hwnd: HWND, source: i32, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<()> {
        let host = self.child(QUICK);
        let p = &self.palette;
        let at = map(point(l), Some(hwnd), Some(host));
        let targets = p.presented.get();
        // A projected key can cross a sibling or empty host space. Use
        // the HWND only as a coordinate source until capture is acquired.
        let id = if matches!(msg, WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
            && p.drag.get().is_none()
        {
            targets.hit(at)
        } else {
            source
        };
        let fine = id == RAIL
            && w.0 & MK_CONTROL.0 as usize != 0
            && self
                .look
                .borrow()
                .scale
                .design
                .palette_style()
                .precision_rail;
        match msg {
            WM_MOUSEMOVE => {
                if id == 0 || id != TRIGGER && !p.open() {
                    if p.motion.get().hover.target() != 0. {
                        self.leave_target()?;
                    }
                } else if (id != TRIGGER || p.drag.get().is_none())
                    && (p.hot.get() != id
                        || p.motion.get().hover.target() == 0.
                        || p.hover_source.get() != source)
                {
                    p.hover_source.set(source);
                    let mut info = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    unsafe {
                        let _ = TrackMouseEvent(&mut info);
                    }
                    self.contact(id, false)?;
                    if id == TRIGGER {
                        self.reveal(true)?;
                    }
                }
                if let Some(drag) = p.drag.get().filter(|d| d.id() == id) {
                    self.gesture(drag, at, fine)?;
                }
            }
            WM_MOUSELEAVE if p.hover_source.get() == source => self.leave_target()?,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if id == 0 {
                    if source == QUICK && !contains(self.geometry().body, at) {
                        self.close_palette(true)?;
                    }
                    return Ok(());
                }
                if p.drag.get().is_some() || id != TRIGGER && !p.open() {
                    return Ok(());
                }
                let hwnd = self.quick(id);
                let scale = self.look.borrow().scale;
                let drag = match id {
                    TRIGGER if scale.design.palette_style().drag_select && !p.open() => {
                        Drag::Armed(map(at, Some(host), None))
                    }
                    TRIGGER => Drag::Tap,
                    RAIL => {
                        let Some(rail) = targets.rail else {
                            return Ok(());
                        };
                        let local = at.x - rail.area.left;
                        let on_thumb = (rail.thumb.left..rail.thumb.right).contains(&local);
                        Drag::Rail(RailDrag {
                            from: at.x,
                            initial: if fine || on_thumb {
                                self.palette_style().transparency
                            } else {
                                rail.pos(at.x).clamp(ALPHA_MIN, ALPHA_MAX)
                            },
                            fine,
                        })
                    }
                    _ => Drag::Swatch { id, last: -1 },
                };
                // Mark pointer focus before SetFocus dispatches WM_SETFOCUS.
                p.drag.set(Some(drag));
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                    SetCapture(hwnd);
                    if GetCapture() != hwnd {
                        self.release_palette();
                        return Ok(());
                    }
                }
                if !(SWATCH..=LAST).contains(&id) {
                    self.contact(id, true)?;
                }
                self.gesture(drag, at, fine)?;
            }
            WM_LBUTTONUP => {
                if let Some(drag) = p.drag.get().filter(|d| d.id() == id) {
                    p.drag.set(None);
                    let held = unsafe { GetCapture() } == hwnd;
                    if held {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    }
                    self.contact(0, true)?;
                    if matches!(drag, Drag::Seeking(_)) {
                        if held
                            && p.open()
                            && unsafe { GetFocus() } == hwnd
                            && self.answer.get().is_none()
                            && let Some(id) = targets.swatch(at)
                            && unsafe { IsWindowVisible(self.quick(id)) }.as_bool()
                        {
                            self.recipe(id)?;
                        } else {
                            self.close_palette(true)?;
                        }
                    } else if id == TRIGGER {
                        if held && targets.hit(at) == TRIGGER {
                            self.toggle_palette()?;
                        } else {
                            self.reveal(false)?;
                        }
                    }
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if p.drag.get().is_some_and(|d| d.id() == id) => {
                if id == TRIGGER {
                    self.close_palette(false)?;
                } else {
                    self.release_palette();
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn dispatch_palette(
        &self,
        h: HWND,
        id: i32,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> AppResult<bool> {
        if id == ALPHA_TRACK {
            return self.main_rail(h, msg, w, l);
        }
        // Messages queued before a child was withdrawn must not be
        // reinterpreted in its new (hidden) client coordinate system.
        if (RAIL..=LAST).contains(&id)
            && matches!(
                msg,
                WM_MOUSEMOVE
                    | WM_MOUSEWHEEL
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONDBLCLK
                    | WM_LBUTTONUP
                    | WM_KEYDOWN
                    | WM_KEYUP
            )
            && !self.exposed(id)
        {
            return Ok(true);
        }
        match msg {
            WM_ERASEBKGND => {}
            WM_SHOWWINDOW if id == QUICK && w.0 == 0 => {
                let p = &self.palette;
                if p.wide() || p.lifted() || p.drag.get().is_some() {
                    self.collapse_palette()?;
                }
                return Ok(false);
            }
            WM_CANCELMODE if id == QUICK || id == TRIGGER => self.close_palette(false)?,
            WM_PAINT | WM_PRINTCLIENT | WM_PRINT => {
                if id == QUICK {
                    self.paint_palette(h, msg, w)?;
                } else if msg == WM_PAINT {
                    unsafe {
                        let _ = ValidateRect(Some(h), None);
                    }
                }
            }
            WM_COMMAND if id == QUICK && w.0 >> 16 == 0 => match (w.0 & 0xffff) as i32 {
                TRIGGER if self.exposed(TRIGGER) => self.toggle_palette()?,
                i @ SWATCH..=LAST => self.recipe(i)?,
                _ => {}
            },
            // BM_CLICK is a semantic action, not a pointer at (0, 0).
            BM_CLICK if id == TRIGGER || (SWATCH..=LAST).contains(&id) => {
                if self.palette.drag.get().is_none() && self.exposed(id) {
                    send(self.child(QUICK), WM_COMMAND, id as _, h.0 as _);
                }
            }
            WM_HSCROLL if id == QUICK && HWND(l.0 as _) == self.quick(RAIL) => {
                if self.exposed(RAIL) {
                    self.set_transparency(send(self.quick(RAIL), GET_POS, 0, 0) as i32)?;
                } else {
                    send(
                        self.quick(RAIL),
                        TBM_SETPOS,
                        0,
                        self.palette_style().transparency as _,
                    );
                }
            }
            WM_MOUSEWHEEL => {
                let p = &self.palette;
                let at = map(point(l), None, Some(self.child(QUICK)));
                if p.open() && p.drag.get().is_none() && p.presented.get().hit(at) == RAIL {
                    if !self
                        .look
                        .borrow()
                        .scale
                        .design
                        .palette_style()
                        .precision_rail
                    {
                        return Ok(false);
                    }
                    self.wheel(w)?;
                }
            }
            WM_RBUTTONDOWN if id == QUICK => {
                if !contains(self.geometry().body, point(l)) {
                    self.close_palette(true)?;
                }
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK
            | WM_CAPTURECHANGED | WM_CANCELMODE => {
                self.pointer(h, id, msg, w, l)?;
            }
            WM_SETFOCUS | WM_KILLFOCUS | WM_UPDATEUISTATE => {
                if msg == WM_SETFOCUS && id == TRIGGER {
                    self.reveal(true)?;
                } else if msg == WM_KILLFOCUS
                    && (!unsafe { IsChild(self.child(QUICK), HWND(w.0 as _)) }.as_bool()
                        && !self.uses_main_rail(HWND(w.0 as _))
                        || id == TRIGGER
                            && self.palette.drag.get().is_some_and(|d| d.id() == TRIGGER))
                {
                    self.close_palette(false)?;
                }
                invalidate(self.child(QUICK));
                return Ok(false);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

unsafe extern "system" fn procedure(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    sub: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(procedure), sub);
        } else if let Ok(parent) = GetParent(h)
            && let Ok(dialog) = if sub == QUICK as usize || sub == ALPHA_TRACK as usize {
                Ok(parent)
            } else {
                GetParent(parent)
            }
            && let Some(d) = (GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Dialog).as_ref()
        {
            match d.dispatch_palette(h, sub as i32, msg, w, l) {
                Ok(true) => return LRESULT(0),
                Err(e) => d.failed(e),
                Ok(false) => {}
            }
        }
        DefSubclassProc(h, msg, w, l)
    }
}

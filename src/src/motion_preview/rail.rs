//! A fixed comparison rail above the sample. It never changes the model's
//! coordinate system, and native buttons own focus, capture and radio state.
use super::*;
use crate::text::Font;
use windows::{
    Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    core::HSTRING,
};

pub(super) const FIRST: i32 = 101;
pub(super) const LAST: i32 = FIRST + Design::ALL.len() as i32 - 1;
pub(super) const EDIT: i32 = LAST + 1;
pub(super) const LIGHT: i32 = EDIT + 1;
pub(super) const GLOBAL: i32 = LIGHT + 1;
pub(super) const ACTIONS: [i32; 5] = [LIGHT, EDIT, GLOBAL, frame::MINIMIZE, frame::CLOSE];

fn buttons() -> impl Iterator<Item = i32> {
    (FIRST..=LAST).chain(ACTIONS)
}

pub(super) fn height(dpi: u32) -> i32 {
    (frame::HEADER * dpi as i32 + 48) / 96
}

pub(super) fn font(dpi: u32) -> AppResult<Font> {
    // Preserve Han strokes when a small work area constrains the mock
    // desktop. The five-character action still fits the narrowest slot.
    let px = (14 * dpi as i32 + 48) / 96;
    theme::font(
        px.max(10).min(dpi as i32 / 6),
        400,
        w!("Microsoft YaHei UI"),
    )
}

fn palette(design: Design, contrast: bool) -> theme::Palette {
    theme::Palette::styled(design, theme::system_dark(), contrast)
}

pub(super) fn design(id: i32) -> Option<Design> {
    Design::ALL.get((id - FIRST) as usize).copied()
}

// Keep 1–9 stable. A–H cover the remaining variants of nine packages.
fn track(key: VIRTUAL_KEY) -> Option<i32> {
    let code = key.0;
    if (VK_1.0..=VK_9.0).contains(&code) {
        Some(i32::from(code - VK_1.0))
    } else if (VK_NUMPAD1.0..=VK_NUMPAD9.0).contains(&code) {
        Some(i32::from(code - VK_NUMPAD1.0))
    } else if (VK_A.0..=VK_H.0).contains(&code) {
        Some(9 + i32::from(code - VK_A.0))
    } else {
        None
    }
}

pub(super) fn shortcut(key: VIRTUAL_KEY) -> Option<i32> {
    const _: () = assert!(Design::ALL.len() <= 17);
    let id = FIRST + track(key)?;
    (id <= LAST).then_some(id)
}

// Keep both neighbours clickable without shrinking the three original slots.
fn visible_start(active: i32, last: i32) -> i32 {
    (active - 1).clamp(FIRST, last - 2)
}

#[test]
fn full_registry_keeps_all_tracks_reachable() {
    for i in 0..17 {
        let key = if i < 9 { VK_1.0 + i } else { VK_A.0 + i - 9 };
        assert_eq!(track(VIRTUAL_KEY(key)), Some(i.into()));
        if i < 9 {
            assert_eq!(track(VIRTUAL_KEY(VK_NUMPAD1.0 + i)), Some(i.into()));
        }
        let id = FIRST + i32::from(i);
        let start = visible_start(id, FIRST + 16);
        assert!((FIRST..=FIRST + 14).contains(&start));
        for neighbour in (id - 1).max(FIRST)..=(id + 1).min(FIRST + 16) {
            assert!((start..=start + 2).contains(&neighbour));
        }
    }
    for key in [
        VK_0,
        VK_NUMPAD0,
        VK_MULTIPLY,
        VK_I,
        VK_L,
        VK_F2,
        VK_F3,
        VK_F5,
    ] {
        assert_eq!(track(key), None);
    }
}

pub(super) struct Rail {
    hwnd: HWND,
    pub motion: theme::Controls,
    dpi: Cell<u32>,
    colors: Cell<theme::Palette>,
    settings: Cell<&'static str>,
    light: Cell<Spring>,
    animate: Cell<bool>,
    pub(super) face: RefCell<Font>,
    buffer: theme::Buffer,
}

impl Rail {
    pub fn new(hwnd: HWND, stage: &Stage, font: Font) -> Self {
        let contrast = stage.canvas.contrast.is_some();
        Self {
            hwnd,
            motion: theme::Controls::new(hwnd, contrast),
            dpi: Cell::new(stage.dpi),
            colors: Cell::new(palette(stage.desktop.board.design(), contrast)),
            settings: Cell::new("收纳盒设置"),
            light: Cell::new(Spring::new(0., 520, 1.)),
            animate: Cell::new(!contrast && motion_enabled()),
            face: RefCell::new(font),
            buffer: theme::Buffer::default(),
        }
    }

    pub fn height(&self) -> i32 {
        height(self.dpi.get())
    }

    pub fn hit(&self, l: LPARAM) -> LRESULT {
        frame::hit(self.hwnd, l, self.dpi.get() as i32)
    }

    pub fn daylight(&self) -> u8 {
        (self.light.get().value() * 255.).round() as u8
    }

    pub fn changing(&self) -> bool {
        self.light.get().active()
    }

    pub fn settle(&self) {
        let mut light = self.light.get();
        if light.active() {
            light.snap(light.target());
            self.light.set(light);
        }
    }

    pub fn advance(&self, now: Instant) -> bool {
        if !self.changing() {
            return false;
        }
        let before = self.daylight();
        let mut light = self.light.get();
        light.tick(now);
        self.light.set(light);
        // Critical damping never rebounds. Once the exact endpoint is
        // visible there is no reason to wake for the sub-byte tail.
        let after = self.daylight();
        if after == (light.target() * 255.) as u8 {
            self.settle();
        }
        before != after
    }

    #[cfg(test)]
    pub fn animate_light(&self, enabled: bool) {
        self.animate.set(enabled);
    }

    pub fn switch_light(&self, reset: bool) -> AppResult<()> {
        let mut light = self.light.get();
        let dawn = !reset && light.target() == 0.;
        light.retarget(
            f64::from(dawn),
            Instant::now(),
            !reset && self.animate.get(),
        );
        self.light.set(light);
        let h = self.child(LIGHT)?;
        unsafe { SetWindowTextW(h, &HSTRING::from(self.label(LIGHT))) }.map_err(error)
    }

    pub fn local(&self, p: Point) -> Point {
        Point {
            y: p.y - self.height(),
            ..p
        }
    }

    fn area(&self, id: i32) -> RECT {
        let px = |n| n * self.dpi.get() as i32 / 96;
        let (l, r) = match id {
            LIGHT => (242, 314),
            EDIT => (316, 402),
            GLOBAL => (404, 476),
            frame::MINIMIZE | frame::CLOSE => {
                return frame::caption_button(px(sample::WIDTH), self.dpi.get() as i32, id);
            }
            _ => {
                let slot = id - visible_start(self.selected(), LAST);
                let edge = |i| 12 + 200 * i / 3;
                (edge(slot), edge(slot + 1))
            }
        };
        theme::rect(px(l), px(7), px(r), self.height() - px(7))
    }

    pub fn selected(&self) -> i32 {
        FIRST
            + Design::ALL
                .iter()
                .position(|d| *d == self.colors.get().design)
                .unwrap() as i32
    }

    pub fn child(&self, id: i32) -> AppResult<HWND> {
        unsafe { GetDlgItem(Some(self.hwnd), id) }.map_err(error)
    }

    fn label(&self, id: i32) -> &'static str {
        match id {
            LIGHT if self.light.get().target() == 0. => "切到晨光",
            LIGHT => "切到暮色",
            EDIT => self.settings.get(),
            GLOBAL => "全局设置",
            frame::MINIMIZE => "最小化",
            _ => design(id).unwrap().label(),
        }
    }

    pub fn create(&self) -> AppResult<()> {
        unsafe {
            let instance = GetModuleHandleW(None).map_err(error)?;
            for id in buttons() {
                if id == frame::CLOSE {
                    frame::arrange(self.hwnd, self.dpi.get() as i32)?;
                    SetWindowSubclass(self.child(id)?, Some(button_proc), id as _, 0)
                        .ok()
                        .map_err(error)?;
                    continue;
                }
                let style = if id > LAST {
                    WS_GROUP | WS_TABSTOP
                } else {
                    let radio = WINDOW_STYLE((BS_RADIOBUTTON | BS_PUSHLIKE) as u32);
                    if id == FIRST { radio | WS_GROUP } else { radio }
                };
                let h = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    WC_BUTTON,
                    &HSTRING::from(self.label(id)),
                    WS_CHILD | style,
                    0,
                    0,
                    0,
                    0,
                    Some(self.hwnd),
                    Some(HMENU(id as _)),
                    Some(instance.into()),
                    None,
                )
                .map_err(error)?;
                SetWindowSubclass(h, Some(button_proc), id as _, 0)
                    .ok()
                    .map_err(error)?;
            }
        }
        self.arrange()
    }

    pub fn reflow(&self, dpi: u32, contrast: bool) -> AppResult<()> {
        let _old = self.refresh(dpi, contrast)?;
        self.arrange()
    }

    pub fn refresh(&self, dpi: u32, contrast: bool) -> AppResult<Option<Font>> {
        self.motion.preferences(contrast);
        self.animate.set(!contrast && motion_enabled());
        if !self.animate.get() {
            self.settle();
        }
        self.colors.set(palette(self.colors.get().design, contrast));
        // Keep the old HFONT alive until all native buttons use the new one.
        let old = if self.dpi.get() != dpi {
            self.dpi.set(dpi);
            Some(self.face.replace(font(dpi)?))
        } else {
            None
        };
        Ok(old)
    }

    fn arrange(&self) -> AppResult<()> {
        let face = self.face.borrow().0;
        for id in buttons() {
            let h = self.child(id)?;
            unsafe {
                if id == LIGHT {
                    let _ = EnableWindow(h, !self.colors.get().contrast);
                }
                SendMessageW(h, WM_SETFONT, Some(WPARAM(face.0 as _)), None);
            }
        }
        self.select(self.colors.get().design, false)
    }

    fn position(&self, start: i32) -> AppResult<()> {
        for id in buttons() {
            let h = self.child(id)?;
            unsafe {
                if id <= LAST && !(start..=start + 2).contains(&id) {
                    let _ = ShowWindow(h, SW_HIDE);
                    continue;
                }
                let r = self.area(id);
                SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                )
                .map_err(error)?;
            }
        }
        Ok(())
    }

    pub fn select(&self, next: Design, animate: bool) -> AppResult<()> {
        let a = palette(next, self.colors.get().contrast);
        let previous = visible_start(self.selected(), LAST);
        self.colors.set(a);
        let active = self.selected();
        let start = visible_start(active, LAST);
        self.motion.set_design(next);
        self.motion.select(FIRST..=LAST, self.area(active), animate);
        if !animate || previous != start {
            self.position(start)?;
        }
        unsafe {
            for id in buttons() {
                let h = self.child(id)?;
                if id <= LAST {
                    SendMessageW(
                        h,
                        BM_SETCHECK,
                        Some(WPARAM(usize::from(id == active))),
                        None,
                    );
                }
                let _ = InvalidateRect(Some(h), None, false);
            }
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
        Ok(())
    }

    pub fn target(&self, favorites: bool) -> AppResult<()> {
        let label = if favorites {
            "常用设置"
        } else {
            "收纳盒设置"
        };
        if self.settings.replace(label) != label {
            unsafe { SetWindowTextW(self.child(EDIT)?, &HSTRING::from(label)) }.map_err(error)?;
        }
        Ok(())
    }

    pub fn paint(&self, dc: HDC) {
        let r = theme::rect(
            0,
            0,
            sample::WIDTH * self.dpi.get() as i32 / 96,
            self.height(),
        );
        unsafe {
            let brush = GetStockObject(DC_BRUSH);
            let old = SetDCBrushColor(dc, theme::rgb(self.colors.get().paper));
            FillRect(dc, &r, HBRUSH(brush.0));
            SetDCBrushColor(dc, old);
        }
    }

    pub fn button(&self, d: &NMCUSTOMDRAW) -> bool {
        let id = d.hdr.idFrom as i32;
        let a = self.colors.get();
        if matches!(id, frame::CLOSE | frame::MINIMIZE) {
            return frame::paint(d, &self.buffer, &self.motion, self.dpi.get() as i32, a);
        }
        if !(FIRST..=GLOBAL).contains(&id) {
            return false;
        }
        let s = self.motion.button(d, id == self.selected());
        let kind = match id {
            LIGHT => theme::Button::Link,
            EDIT | GLOBAL => theme::Button::Secondary,
            _ => theme::Button::Option(self.motion.indicator(id, self.area(id))),
        };
        self.buffer
            .paint(d.hdc, d.rc, |image| {
                let mut c = theme::Canvas {
                    image,
                    dpi: self.dpi.get() as i32,
                    colors: a,
                };
                c.fill(d.rc, a.paper, 0);
                let face = self.face.borrow();
                c.button(d.rc, s, kind, self.label(id), &face, &face);
                if s.focused {
                    c.focus(d.rc, a.contrast && (s.checked || s.pressed));
                }
            })
            .is_ok()
    }
}

// Forward only window accelerators and navigation. In particular, Space,
// pressed feedback, mouse capture and accessibility stay on the real button.
unsafe extern "system" fn button_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(button_proc), id);
        } else if msg == WM_KEYDOWN {
            let key = VIRTUAL_KEY(w.0 as _);
            if key == VK_RETURN {
                return SendMessageW(h, BM_CLICK, None, None);
            }
            if (shortcut(key).is_some()
                || matches!(
                    key,
                    VK_TAB
                        | VK_LEFT
                        | VK_RIGHT
                        | VK_UP
                        | VK_DOWN
                        | VK_ESCAPE
                        | VK_APPS
                        | VK_F2
                        | VK_F3
                        | VK_F5
                        | VK_L
                ))
                && let Ok(parent) = GetParent(h)
            {
                return SendMessageW(parent, msg, Some(w), Some(l));
            }
        }
        DefSubclassProc(h, msg, w, l)
    }
}

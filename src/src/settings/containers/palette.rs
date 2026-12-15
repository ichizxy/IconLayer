//! The footer control grows in place. A single child owns the composited
//! surface, with real BUTTONs and a TRACKBAR for focus, keys and accessibility.
//! No second edit session: all changes go straight into Dialog's draft.
use super::*;
use crate::{
    animation::{Spring, motion_enabled},
    pixels::Dib,
};
use std::time::Instant;
use ui_core::Family;

mod frame;
mod input;
mod paint;
use frame::Frame;
#[cfg(test)]
mod tests;

const TRIGGER: i32 = 601;
const RAIL: i32 = 602;
const SWATCH: i32 = 603;
const LAST: i32 = SWATCH + RECIPES.len() as i32 - 1;

struct Recipe {
    name: &'static str,
    material: Material,
    dark: bool,
    tint: u32,
    accent: u32,
    transparency: i32,
    radius: i32,
    border: i32,
}

const RECIPES: [Recipe; 4] = [
    Recipe {
        name: "冰川",
        material: Material::Glass,
        dark: false,
        tint: 0xe9f2ff,
        accent: 0x326be8,
        transparency: 16,
        radius: 20,
        border: 1,
    },
    Recipe {
        name: "松青",
        material: Material::Mist,
        dark: false,
        tint: 0xcceee3,
        accent: 0x087d6c,
        transparency: 10,
        radius: 26,
        border: 1,
    },
    Recipe {
        name: "墨夜",
        material: Material::Glass,
        dark: true,
        tint: 0x1d2332,
        accent: 0xab9aff,
        transparency: 22,
        radius: 16,
        border: 1,
    },
    Recipe {
        name: "素纸",
        material: Material::Solid,
        dark: false,
        tint: 0xfff4df,
        accent: 0xad5720,
        transparency: 0,
        radius: 6,
        border: 0,
    },
];

impl Recipe {
    fn apply(&self, style: Style) -> Style {
        Style {
            material: self.material,
            dark: self.dark,
            tint: self.tint,
            accent: self.accent,
            transparency: self.transparency,
            radius: self.radius,
            border: self.border,
            ..style
        }
    }

    // A transparency adjustment keeps the chosen recipe selected.
    fn selected(&self, s: Style) -> bool {
        Style {
            transparency: s.transparency,
            ..self.apply(s)
        } == s
    }
}

#[derive(Clone, Copy)]
struct Motion {
    unfold: Spring,
    legend: Spring,
    flip: Spring,
    value: Spring,
    press: Spring,
    hover: Spring,
}

impl Motion {
    fn axes(&mut self) -> [&mut Spring; 6] {
        [
            &mut self.unfold,
            &mut self.legend,
            &mut self.flip,
            &mut self.value,
            &mut self.press,
            &mut self.hover,
        ]
    }
    fn moving(mut self) -> bool {
        self.axes().iter().any(|s| s.active())
    }
    fn settle(&mut self) {
        for s in self.axes() {
            s.snap(s.target());
        }
    }
}

/// Native thumb and channel in trackbar-local pixels. Only the projected
/// origin moves while the popup opens; paint and capture share this sample.
#[derive(Clone, Copy)]
struct Rail {
    area: RECT,
    channel: RECT,
    thumb: RECT,
}

impl Rail {
    fn read(h: HWND, area: RECT) -> Self {
        let mut channel = RECT::default();
        let mut thumb = RECT::default();
        send(h, TBM_GETCHANNELRECT, 0, (&raw mut channel) as isize);
        send(h, TBM_GETTHUMBRECT, 0, (&raw mut thumb) as isize);
        Self {
            area,
            channel,
            thumb,
        }
    }

    // The outer channel includes the thumb's shoulders. Its centre
    // travels only the remaining span; using the full rect drifts near 0/100.
    fn start(self) -> i32 {
        self.channel.left + (self.thumb.right - self.thumb.left) / 2
    }

    fn span(self) -> i32 {
        (self.channel.right - self.channel.left - (self.thumb.right - self.thumb.left)).max(1)
    }

    fn pos(self, x: i32) -> i32 {
        ((x - self.area.left - self.start()) * 100 + self.span() / 2) / self.span()
    }
}

#[derive(Clone, Copy)]
struct RailDrag {
    from: i32,
    initial: i32,
    fine: bool,
}

#[derive(Clone, Copy)]
enum Drag {
    Tap,
    // The button's client origin moves twice: on reveal and on lift.
    // These two points are always in screen pixels, never button pixels.
    Armed(POINT),
    Seeking(POINT),
    Rail(RailDrag),
    Swatch { id: i32, last: i32 },
}

impl Drag {
    fn id(self) -> i32 {
        match self {
            Self::Rail(_) => RAIL,
            Self::Swatch { id, .. } => id,
            _ => TRIGGER,
        }
    }
}

pub(super) struct Quick {
    lifted: Cell<bool>,
    enabled: Cell<bool>,
    hot: Cell<i32>,
    hover_source: Cell<i32>,
    pressed: Cell<i32>,
    drag: Cell<Option<Drag>>,
    presented: Cell<Frame>,
    wheel: Cell<i32>,
    precision: Cell<Option<RailDrag>>,
    motion: Cell<Motion>,
    faces: Cell<Option<[Style; 2]>>,
    backdrop: RefCell<Option<Dib>>,
    layer: RefCell<Option<Dib>>,
    buffer: theme::Buffer,
    #[cfg(test)]
    now: Cell<Option<Instant>>,
}

impl Quick {
    pub(super) fn lifted(&self) -> bool {
        self.lifted.get()
    }

    pub(super) fn new(design: Design) -> Self {
        let spring = |response, damping: f64| {
            let (ms, ratio) = match design.family() {
                Family::Island => (response, damping),
                Family::Deck => (response * 4 / 5, (damping + 0.09).min(1.)),
                Family::Index => (response * 2 / 3, 1.),
            };
            Spring::new(0., ms, ratio)
        };
        Self {
            lifted: Cell::default(),
            enabled: Cell::new(motion_enabled()),
            hot: Cell::default(),
            hover_source: Cell::default(),
            pressed: Cell::default(),
            drag: Cell::default(),
            presented: Cell::default(),
            wheel: Cell::default(),
            precision: Cell::default(),
            motion: Cell::new(Motion {
                unfold: spring(325, 0.84),
                legend: spring(155, 0.96),
                flip: spring(278, 0.86),
                value: spring(132, 0.74),
                press: spring(115, 0.7),
                hover: spring(142, 0.93),
            }),
            faces: Cell::default(),
            backdrop: RefCell::default(),
            layer: RefCell::default(),
            buffer: theme::Buffer::default(),
            #[cfg(test)]
            now: Cell::default(),
        }
    }

    fn open(&self) -> bool {
        self.motion.get().unfold.target() == 1.
    }

    fn wide(&self) -> bool {
        let t = self.motion.get().unfold;
        !self.lifted() && (t.active() || t.target() > 0.)
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.now.get() {
            return now;
        }
        Instant::now()
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    host: RECT,
    button: RECT,
    reach: i32,
    body: RECT,
    swatches: [RECT; 4],
    rail: Option<RECT>,
}

impl Geometry {
    fn new(
        s: Metrics,
        anchor: RECT,
        reach: i32,
        lifted: bool,
        wide: bool,
        auxiliary: bool,
    ) -> Self {
        let px = |n| s.px(n);
        let right = anchor.right + px(14);
        let bottom = anchor.bottom + px(6);
        let host = if lifted {
            // The Appearance page already owns a visible native slider.
            // Other pages insert a single auxiliary row into the same popup.
            let left = px(s.rail()).min(right - px(230)).max(0);
            rect(
                (right - px(316)).max(left),
                bottom - px(if auxiliary { 167 } else { 129 }),
                right,
                bottom,
            )
        } else if wide {
            RECT {
                left: anchor.left - reach,
                ..anchor
            }
        } else {
            anchor
        };
        let local = |r: RECT| {
            rect(
                r.left - host.left,
                r.top - host.top,
                r.right - host.left,
                r.bottom - host.top,
            )
        };
        let button = local(anchor);
        let body = rect(
            px(9),
            px(10),
            right - host.left - px(9),
            button.bottom + px(3),
        );
        let w = body.right - body.left;
        let edge = |i| body.left + px(4) + (w - px(8)) * i / 4;
        let swatches = std::array::from_fn(|i| {
            let n = i as i32;
            rect(edge(n), body.top + px(5), edge(n + 1), body.top + px(65))
        });
        let rail = auxiliary.then(|| {
            rect(
                body.left + px(54),
                body.top + px(68),
                body.right - px(51),
                body.top + px(98),
            )
        });
        Self {
            host,
            button,
            reach,
            body,
            swatches,
            rail,
        }
    }
}

// One travel axis, three detents. Only deliberate hover / focus stops
// at the middle detent; a tap travels straight through without a caption.
fn detent(design: Design) -> f64 {
    match design.family() {
        Family::Island => 0.30,
        Family::Deck => 0.20,
        Family::Index => 0.13,
    }
}

impl Dialog {
    fn quick(&self, id: i32) -> HWND {
        unsafe {
            GetDlgItem(Some(self.child(QUICK)), id).or_else(|_| GetDlgItem(Some(self.inactive), id))
        }
        .unwrap_or_default()
    }

    // Keep the trigger in the footer, but don't move five hidden HWNDs with
    // every caption update. Use the full lifetime of the raised surface, not
    // individual visibility thresholds: a closing spring can still reverse.
    fn mount_palette_tools(&self, host: HWND, lifted: bool) -> AppResult<()> {
        let parent = if lifted { host } else { self.inactive };
        unsafe {
            if GetParent(self.quick(RAIL)).map_err(error)? == parent {
                return Ok(());
            }
            let mut after = self.quick(TRIGGER);
            for id in (SWATCH..=LAST).chain([RAIL]) {
                let h = self.quick(id);
                SetParent(h, Some(parent)).map_err(error)?;
                if lifted {
                    // Restore the native radio group and tab order.
                    SetWindowPos(
                        h,
                        Some(after),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOREDRAW,
                    )
                    .map_err(error)?;
                    after = h;
                }
            }
        }
        Ok(())
    }

    fn palette_style(&self) -> Style {
        // A Dialog owns exactly one existing panel for its entire lifetime.
        self.current().panel(self.panel).unwrap().style
    }

    fn geometry(&self) -> Geometry {
        let s = self.look.borrow().scale;
        let anchor = self.widget(QUICK).unwrap().area;
        let gap = anchor.left - self.widget(RESET).unwrap().area.right - s.px(6);
        Geometry::new(
            s,
            anchor,
            gap.clamp(0, s.px(84)),
            self.palette.lifted(),
            self.palette.wide(),
            self.page.get() != PAGE + 1,
        )
    }

    fn position_palette(&self) -> AppResult<()> {
        let g = self.geometry();
        let top = self.palette.lifted.get();
        // Restore the host's original position in the native tab order.
        let after = if top { HWND_TOP } else { self.child(RESET) };
        let r = g.host;
        let host = self.child(QUICK);
        self.mount_palette_tools(host, top)?;
        let origin = input::map(POINT::default(), Some(host), Some(self.hwnd));
        unsafe {
            SetWindowPos(
                host,
                Some(after),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOCOPYBITS,
            )
            .map_err(error)?;
        }
        let s = self.look.borrow().scale;
        if top && let Some(rail) = g.rail {
            // Size while hidden to obtain native channel and thumb metrics.
            let h = self.quick(RAIL);
            send(h, TBM_SETTHUMBLENGTH, s.px(20) as _, 0);
            unsafe {
                SetWindowPos(
                    h,
                    None,
                    0,
                    0,
                    rail.right - rail.left,
                    rail.bottom - rail.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
                )
                .map_err(error)?;
            }
        }
        if !unsafe { IsWindowVisible(host) }.as_bool() {
            // Seed the hidden footer at creation and on hidden DPI changes.
            return self.present(Frame::layout(s, g, &self.palette));
        }
        if top || self.palette.wide() {
            let previous = self.palette.presented.get();
            return self.present(previous.translated(origin.x - r.left, origin.y - r.top));
        }
        // On return to the footer the smaller backing store can no longer
        // hold the previous outline. Paint the circle before exposing it.
        invalidate(host);
        unsafe { UpdateWindow(host).ok().map_err(error) }
    }

    fn present(&self, frame: Frame) -> AppResult<()> {
        let previous = self.palette.presented.replace(frame);
        for id in TRIGGER..=LAST {
            let bounds = frame.bounds(id);
            let old = previous.bounds(id);
            if bounds == old {
                continue;
            }
            let h = self.quick(id);
            // Immediately reopening may still carry velocity toward closed.
            // A key can cross its visibility threshold even while open is
            // the target. Don't leave capture or focus on that disappearing key.
            if bounds.is_none() {
                if self.palette.drag.get().is_some_and(|drag| drag.id() == id) {
                    self.release_palette();
                }
                unsafe {
                    if GetFocus() == h {
                        let _ = SetFocus(Some(self.quick(TRIGGER)));
                    }
                }
            }
            let r = bounds.unwrap_or_default();
            let show = if bounds.is_some() {
                SWP_SHOWWINDOW
            } else {
                // Reversing before the sheet reaches the footer reuses
                // this very trackbar. Its hidden metrics must still be
                // valid for the closing ink and the first returning frame.
                SWP_HIDEWINDOW | SWP_NOSIZE
            };
            unsafe {
                if bounds.is_some() != old.is_some() {
                    let _ = EnableWindow(h, bounds.is_some());
                }
                // The backing store has already painted this region. Don't
                // copy old pixels when moving the transparent input HWNDs.
                SetWindowPos(
                    h,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW | SWP_NOCOPYBITS | show,
                )
                .map_err(error)?;
            }
        }
        Ok(())
    }

    pub(super) fn collapse_palette(&self) -> AppResult<()> {
        let p = &self.palette;
        self.release_palette();
        self.withdraw_tools(false)?;
        let mut m = p.motion.get();
        m.unfold.snap(0.);
        m.legend.snap(0.);
        m.hover.snap(0.);
        m.settle();
        p.motion.set(m);
        p.lifted.set(false);
        self.position_palette()
    }

    fn withdraw_tools(&self, focus: bool) -> AppResult<()> {
        let trigger = self.quick(TRIGGER);
        unsafe {
            let current = GetFocus();
            if current != trigger && (focus || IsChild(self.child(QUICK), current).as_bool()) {
                let _ = SetFocus(Some(trigger));
            }
        }
        self.palette.wheel.set(0);
        self.palette.precision.set(None);
        send(trigger, BM_SETCHECK, 0, 0);
        let mut frame = self.palette.presented.get();
        frame.tools = false;
        self.present(frame)
    }

    fn can_move(&self) -> bool {
        self.palette.enabled.get()
            && !self.look.borrow().contrast
            && self.palette_style().duration_ms > 0
            && unsafe { IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool() }
    }

    fn animate(&self, target: impl FnOnce(&mut Motion, Instant, bool)) -> AppResult<()> {
        let p = &self.palette;
        let mut m = p.motion.get();
        let enabled = self.can_move();
        target(&mut m, p.now(), enabled);
        if !enabled {
            m.settle();
        }
        self.publish_palette(m)
    }

    fn publish_palette(&self, mut m: Motion) -> AppResult<()> {
        let p = &self.palette;
        if m.moving() && !self.motion.request() {
            m.settle();
        }
        let wide = p.wide();
        let snapped = !m.unfold.active() && p.motion.get().unfold.target() != m.unfold.target();
        p.motion.set(m);
        if p.lifted.get() && !p.open() && !m.unfold.active() {
            self.collapse_palette()?;
        } else if wide != p.wide() {
            // Reserve only the clear strip in the footer, once per entry
            // or exit. The spring never moves the icon or its neighbours.
            self.position_palette()?;
        }
        invalidate(self.child(QUICK));
        if snapped {
            // With motion disabled there is no clock wake before the next
            // gesture. Present the new shape as part of this transition.
            unsafe { UpdateWindow(self.child(QUICK)).ok().map_err(error)? };
        }
        Ok(())
    }

    pub(super) fn palette_frame(&self, now: Instant) -> AppResult<()> {
        let mut m = self.palette.motion.get();
        if !m.moving() {
            return Ok(());
        }
        if self.can_move() {
            for s in m.axes() {
                s.tick(now);
            }
        } else {
            m.settle();
        }
        self.publish_palette(m)
    }

    fn reveal(&self, show: bool) -> AppResult<()> {
        let p = &self.palette;
        if p.lifted() || p.drag.get().is_some() {
            return Ok(());
        }
        let s = self.look.borrow().scale;
        let stop = if show && self.geometry().reach >= s.px(76) {
            detent(s.design)
        } else {
            0.
        };
        if p.motion.get().unfold.target() != stop {
            self.animate(|m, t, on| {
                m.unfold.retarget(stop, t, on);
                m.legend.retarget(f64::from(show), t, on);
            })?;
        }
        Ok(())
    }

    pub(super) fn toggle_palette(&self) -> AppResult<()> {
        if self.palette.open() {
            return self.close_palette(true);
        }
        if !self.issues.borrow().is_empty() || self.answer.get().is_some() {
            return Ok(());
        }
        let p = &self.palette;
        let style = self.palette_style();
        if !p.lifted.replace(true) {
            self.cache_backdrop()?;
            p.faces.set(Some([style; 2]));
            let mut m = p.motion.get();
            m.value.snap(style.transparency as f64);
            p.motion.set(m);
            self.position_palette()?;
        }
        self.sync_palette(style);
        let design = self.look.borrow().scale.design;
        self.animate(|m, t, on| {
            // Cap the outgoing ink at what was visible when pressed. An
            // early tap must not flash a word as the outline accelerates.
            let room = frame::caption_room(m.unfold.value(), design);
            m.legend.snap(m.legend.value() * room);
            m.legend.retarget(0., t, on);
            m.unfold.retarget(1., t, on);
        })?;
        send(self.quick(TRIGGER), BM_SETCHECK, 1, 0);
        unsafe {
            let _ = SetFocus(Some(self.quick(TRIGGER)));
        }
        Ok(())
    }

    fn close_palette(&self, focus: bool) -> AppResult<()> {
        self.release_palette();
        if self.palette.open() {
            self.withdraw_tools(focus)?;
            self.animate(|m, t, on| {
                m.unfold.retarget(0., t, on);
                m.legend.retarget(0., t, on);
            })?;
        } else {
            self.reveal(false)?;
        }
        Ok(())
    }

    fn sync_palette(&self, s: Style) {
        send(self.quick(RAIL), TBM_SETPOS, 1, s.transparency as isize);
        for (i, recipe) in RECIPES.iter().enumerate() {
            send(
                self.quick(SWATCH + i as i32),
                BM_SETCHECK,
                usize::from(recipe.selected(s)),
                0,
            );
        }
    }

    fn recipe(&self, id: i32) -> AppResult<()> {
        if !self.exposed(id) || !self.issues.borrow().is_empty() {
            return Ok(());
        }
        let old = self.palette_style();
        let s = RECIPES[(id - SWATCH) as usize].apply(old);
        if old == s {
            return Ok(());
        }
        Rc::make_mut(&mut self.draft.borrow_mut())
            .panel_mut(self.panel)
            .ok_or("找不到收纳盒")?
            .style = s;
        self.sync()?;
        self.sync_palette(s);
        self.cache_backdrop()?;
        self.changed();
        self.animate(|m, t, on| {
            // Replace only the hidden face, even if the user reverses
            // direction in the middle of a previous material change.
            m.flip.tick(t);
            let hidden = usize::from(m.flip.value() < 0.5);
            let mut faces = self.palette.faces.get().unwrap_or([old; 2]);
            faces[hidden] = s;
            self.palette.faces.set(Some(faces));
            m.flip.retarget(hidden as f64, t, on);
            m.value.retarget(s.transparency as f64, t, on);
        })
    }

    fn set_transparency(&self, n: i32) -> AppResult<()> {
        if !self.issues.borrow().is_empty() {
            return Ok(());
        }
        let n = n.clamp(0, 100);
        if n == self.palette_style().transparency {
            return Ok(());
        }
        // The Appearance page owns the regular EDIT and TRACKBAR. Mirror
        // these changes through its existing input and validation handler.
        if self.page.get() == PAGE + 1 {
            return write(self.child(ALPHA), &n.to_string());
        }
        if !self.palette.open() {
            return Ok(());
        }
        Rc::make_mut(&mut self.draft.borrow_mut())
            .panel_mut(self.panel)
            .ok_or("找不到收纳盒")?
            .style
            .transparency = n;
        self.changed();
        send(self.quick(RAIL), TBM_SETPOS, 1, n as isize);
        self.animate(|m, t, on| m.value.retarget(n as f64, t, on))
    }
}

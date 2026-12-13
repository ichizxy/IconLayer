//! Session-only visibility and the two completed clicks that can change it.
use super::*;
use crate::input::{Limits, Selection};
use std::{
    rc::Weak,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Default)]
struct Clock {
    hidden_at: Option<Instant>,
    paused: Duration,
}

#[derive(Default)]
pub(super) struct Session {
    clock: Cell<Clock>,
    layers: RefCell<Vec<(HWND, Weak<Window>)>>,
}

impl Session {
    fn register(&self, window: HWND, layer: &Rc<Window>) {
        self.layers
            .borrow_mut()
            .push((window, Rc::downgrade(layer)));
    }

    fn live_layers(&self) -> Vec<(HWND, Rc<Window>)> {
        self.layers
            .borrow()
            .iter()
            .filter_map(|(window, state)| {
                let state = state.upgrade()?;
                // Never address a stale HWND that Windows has since recycled.
                (unsafe { GetWindowLongPtrW(*window, GWLP_USERDATA) }
                    == Rc::as_ptr(&state) as isize)
                    .then_some((*window, state))
            })
            .collect()
    }

    pub(super) fn visible(&self) -> bool {
        self.clock.get().hidden_at.is_none()
    }

    pub(super) fn layer_count(&self) -> usize {
        self.live_layers().len()
    }

    pub(super) fn animation_time(&self) -> Instant {
        let clock = self.clock.get();
        let now = clock.hidden_at.unwrap_or_else(Instant::now);
        now.checked_sub(clock.paused).unwrap_or(now)
    }

    fn set(&self, visible: bool) -> Result<()> {
        if visible == self.visible() {
            return Ok(());
        }
        let layers = self.live_layers();
        if layers.is_empty()
            || layers.iter().any(|(_, state)| {
                state.busy.get()
                    || state
                        .model
                        .try_borrow()
                        .map_or(true, |model| model.tracking())
            })
        {
            return Err("桌面正在处理操作；请完成后再切换显隐".into());
        }
        let now = Instant::now();
        let mut clock = self.clock.get();
        if visible {
            clock.paused += now.saturating_duration_since(clock.hidden_at.take().unwrap());
        } else {
            clock.hidden_at = Some(now);
        }
        self.clock.set(clock);
        for (hwnd, layer) in &layers {
            let mut model = layer.model.borrow_mut();
            model.blank = Clicks::default();
            model.pointer = None;
            model.hover = None;
            model.input.reset_click_pair();
            model.drag = None;
            model.effect = DROPEFFECT_NONE;
            model.ole_feedback = None;
            model.ole_placement = None;
            model.sync_dock(*hwnd);
            model.last = json!({"kind":"visibility","visible":visible});
        }
        for (hwnd, layer) in layers {
            unsafe {
                let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_UPDATENOW);
            }
            layer.report();
        }
        Ok(())
    }
}

impl Window {
    pub(super) fn enable_visibility(self: &Rc<Self>, window: HWND, session: Rc<Session>) {
        session.register(window, self);
        self.model.borrow_mut().visibility = Some(session);
    }

    pub(super) fn set_content_visible(&self, visible: bool) -> Result<()> {
        let session = self
            .model
            .borrow()
            .visibility
            .clone()
            .ok_or("此视图不支持桌面显隐")?;
        session.set(visible)
    }
}

#[derive(Clone, Copy)]
struct Click {
    at: Point,
    time: u32,
}

struct LeftPress {
    click: Click,
    selection: Selection,
}

#[derive(Default)]
pub(super) struct Clicks {
    first: Option<LeftPress>,
    left: Option<LeftPress>,
    right: Option<Point>,
}

impl Clicks {
    pub(super) fn tracking(&self) -> bool {
        self.left.is_some() || self.right.is_some()
    }

    pub(super) fn cancel(&mut self) {
        *self = Self::default();
    }

    fn observe(
        &mut self,
        event: Event,
        blank: bool,
        idle: bool,
        limits: Limits,
        input: &mut Input,
    ) -> bool {
        match event {
            Event::LeftDown(at, mods, time) => {
                if blank && idle && mods.plain() {
                    self.left = Some(LeftPress {
                        click: Click { at, time },
                        selection: input.selection_checkpoint(),
                    });
                } else {
                    self.cancel();
                }
            }
            Event::Move(at, mods) => {
                if self
                    .left
                    .as_ref()
                    .is_some_and(|press| !mods.plain() || limits.dragged(press.click.at, at))
                {
                    self.cancel();
                }
            }
            Event::LeftUp(at, mods, _) => {
                let second = self.left.take().filter(|press| {
                    blank
                        && mods.plain()
                        && input.marquee().is_none()
                        && !limits.dragged(press.click.at, at)
                });
                let Some(second) = second else {
                    self.first = None;
                    return false;
                };
                let first = self.first.take().filter(|first| {
                    limits.clicks_pair(
                        first.click.at,
                        first.click.time,
                        second.click.at,
                        second.click.time,
                    )
                });
                if let Some(first) = first {
                    input.restore_selection(first.selection);
                    return true;
                }
                self.first = Some(second);
            }
            Event::Focus(true) => {}
            _ => self.cancel(),
        }
        false
    }
}

impl Model {
    pub(super) fn content_visible(&self) -> bool {
        self.visibility
            .as_ref()
            .is_none_or(|session| session.visible())
    }

    pub(super) fn visibility_layers(&self) -> usize {
        self.visibility
            .as_ref()
            .map_or(0, |session| session.layer_count())
    }

    pub(super) fn animation_time(&self) -> Instant {
        self.visibility
            .as_ref()
            .map_or_else(Instant::now, |session| session.animation_time())
    }

    pub(super) fn truly_blank(&self, at: Point) -> bool {
        self.profile.grid.bounds.contains(at)
            && (!self.content_visible()
                || self.input.hit(&self.hit_layout(), at).is_none()
                    && self.geometry.panel_at(at).is_none()
                    && self
                        .geometry
                        .overflow_control
                        .is_none_or(|button| !button.contains(at))
                    && !self.dock_furniture_at(at))
    }

    pub(super) fn visibility_click(&mut self, event: Event) -> bool {
        if self.visibility.is_none() {
            return false;
        }
        // While hidden, right-click has its own background-only press.
        if !self.content_visible() && matches!(event, Event::RightDown(_) | Event::RightUp(_)) {
            self.blank.first = None;
            self.blank.left = None;
            return false;
        }
        if !self.content_visible() && self.blank.right.is_some() && matches!(event, Event::Move(..))
        {
            return false;
        }
        let blank = match event {
            Event::LeftDown(at, _, _) | Event::LeftUp(at, _, _) => self.truly_blank(at),
            _ => false,
        };
        let idle = !self.tracking();
        self.blank
            .observe(event, blank, idle, self.profile.limits, &mut self.input)
    }

    pub(super) fn wallpaper_input(&mut self, event: Event) -> Option<Action> {
        match event {
            Event::Focus(_) => self.send(event),
            Event::RightDown(at) if self.truly_blank(at) => {
                self.blank.right = Some(at);
                None
            }
            Event::Move(at, _)
                if self
                    .blank
                    .right
                    .is_some_and(|start| self.profile.limits.dragged(start, at)) =>
            {
                self.blank.right = None;
                None
            }
            Event::RightUp(at)
                if self.blank.right.take().is_some_and(|start| {
                    !self.profile.limits.dragged(start, at) && self.truly_blank(at)
                }) =>
            {
                Some(Action::Context {
                    target: ContextTarget::Background,
                    point: at,
                })
            }
            Event::Key(Key::Menu | Key::F10, mods)
                if self.input.active()
                    && !mods.ctrl
                    && !mods.alt
                    && (!matches!(event, Event::Key(Key::F10, _)) || mods.shift) =>
            {
                let area = self.profile.grid.bounds;
                let point = self
                    .pointer
                    .filter(|&point| area.contains(point))
                    .unwrap_or(Point {
                        x: (area.left + area.right) / 2,
                        y: (area.top + area.bottom) / 2,
                    });
                Some(Action::Context {
                    target: ContextTarget::Background,
                    point,
                })
            }
            _ => None,
        }
    }
}

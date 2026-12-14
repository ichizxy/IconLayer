//! Only the owner STA resolves an automation element to a live model index.
//! No provider callback borrows State across a Windows or Shell call.
use super::*;
use crate::accessibility::{Action, Icon, Request, View};
use std::path::Path;

impl State {
    fn available_icon(&self, id: usize) -> bool {
        let name = &self.items[id].source;
        !self.source.disconnected(name)
            && (!Path::new(name).is_absolute() || self.stamps[id].is_some_and(|v| v.local()))
    }
}

impl Surface {
    pub(crate) fn access_data(&self) -> Option<View> {
        // WM_ENABLE arrives after WS_DISABLED changes. Read the HWND, not
        // the message payload: nested activation can already have changed it.
        let native = unsafe { IsWindowEnabled(self.hwnd) }.as_bool();
        let visible = unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        let s = self.state.try_borrow().ok()?;
        let bounds = s.layout.bounds;
        let client = |r: crate::model::Rect| crate::model::Rect {
            left: r.left - bounds.left,
            top: r.top - bounds.top,
            right: r.right - bounds.left,
            bottom: r.bottom - bounds.top,
        };
        let enabled = native && !self.closed.get() && !s.suspended;
        let icons = s
            .desktop
            .visible_indices()
            .into_iter()
            .map(|index| {
                let f = s.desktop.icon_frame(index);
                let r = f.bounds;
                let available = s.available_icon(index);
                Icon {
                    index,
                    name: s.items[index].name.clone(),
                    rect: client(r),
                    native_image: s.desktop.native_pixels().then(|| client(f.icon)),
                    layer: f.layer,
                    in_panel: s.desktop.board.owner(index).is_some(),
                    selected: f.selected,
                    focused: f.focused,
                    enabled: enabled && (available || s.placeholder(index)),
                    invokable: available && self.trial.is_none(),
                }
            })
            .collect();
        Some(View {
            generation: s.generation,
            revision: s.revision,
            enabled,
            visible,
            caption: s.desktop.caption_hit_area().map(|(id, r)| (id, client(r))),
            origin: Point {
                x: bounds.left,
                y: bounds.top,
            },
            panels: if s.desktop.view().visible {
                s.desktop.board.frames().to_vec()
            } else {
                Vec::new()
            },
            icons,
        })
    }

    pub(crate) fn access_action(&self, req: Request) -> bool {
        if self.trial.is_some()
            || self.closed.get()
            || self.mode.get() != Mode::Idle
            || self.controller.active()
            || !unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
            || (crate::check::isolated() && !crate::check::accessibility::allow(&req))
        {
            return false;
        }
        let current = || {
            // Both binding and SetFocus can pump a modal disable. Recheck
            // after each, before the selection or activation is committed.
            unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
                && self.state.try_borrow().is_ok_and(|s| {
                    !s.suspended
                        && s.press.is_none()
                        && !s.desktop.board.capturing()
                        && s.generation == req.generation
                        && req.revision == s.revision
                        && req
                            .index
                            .is_none_or(|i| i < s.items.len() && s.desktop.can_target(i))
                })
        };
        if !current() || req.index.is_none() && req.action != Action::Focus {
            return false;
        }
        // Enter a busy state before resolving a redirected root or setting
        // focus: both can re-enter us and invalidate the original request.
        self.mode.set(Mode::Open);
        let target = req.index.map(|i| {
            let s = self.state.borrow();
            (s.bind(i), s.placeholder(i), s.available_icon(i))
        });
        let valid = target
            .as_ref()
            .is_none_or(|(item, placeholder, available)| {
                *available && item.valid() || *placeholder && req.action != Action::Invoke
            })
            && self.check_operation(req.revision).is_ok()
            && current();
        if valid && req.action == Action::Focus {
            unsafe {
                let _ = SetFocus(Some(self.hwnd));
            }
        }
        self.mode.set(Mode::Idle);
        if !valid
            || !current()
            || self.closed.get()
            || req.action == Action::Focus && unsafe { GetFocus() } != self.hwnd
        {
            return false;
        }
        let Some(index) = req.index else {
            return true;
        };
        if req.action == Action::Invoke {
            let Some((item, _, _)) = target else {
                return false;
            };
            self.activate(vec![item]);
            return self.last_error.borrow().is_none();
        }
        let mut state = self.state.borrow_mut();
        let desktop = &mut state.desktop;
        match req.action {
            Action::Focus => desktop.focus_item(index),
            Action::Select => desktop.select_item(index),
            Action::Add | Action::Remove => desktop.set_selected(index, req.action == Action::Add),
            Action::Invoke => unreachable!(),
        }
        drop(state);
        self.redraw();
        true
    }
}

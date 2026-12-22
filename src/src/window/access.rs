//! Only the owner STA resolves an automation element to a live model index.
//! No provider callback borrows State across a Windows or Shell call.
use super::*;
use crate::{
    accessibility::{Action, PanelAction, PanelRequest, Request, View},
    model::{
        Rect,
        semantics::{Host, Item as AccessibleItem, Viewport},
    },
};
use std::path::Path;

impl State {
    fn available_icon(&self, id: usize) -> bool {
        let name = &self.items()[id].source;
        !self.source().disconnected(name)
            && (!Path::new(name).is_absolute()
                || self.listing().version(id).is_some_and(|v| v.local()))
    }
}

impl Surface {
    pub(crate) fn access_data(&self) -> Option<View> {
        self.access_snapshot(None, None)
    }

    pub(crate) fn access_snapshot(
        &self,
        previous: Option<&View>,
        screen: Option<Rect>,
    ) -> Option<View> {
        // WM_ENABLE arrives after WS_DISABLED changes. Read the HWND, not
        // the message payload: nested activation can already have changed it.
        let native = unsafe { IsWindowEnabled(self.hwnd) }.as_bool();
        let visible = unsafe { IsWindowVisible(self.hwnd) }.as_bool();
        let s = self.state.try_borrow().ok()?;
        let bounds = s.layout.bounds;
        let viewport = Viewport {
            origin: Point {
                x: bounds.left,
                y: bounds.top,
            },
            bounds: screen.unwrap_or_else(|| Rect {
                left: 0,
                top: 0,
                right: bounds.right - bounds.left,
                bottom: bounds.bottom - bounds.top,
            }),
        };
        let host = Host {
            generation: s.generation(),
            revision: s.revision,
            enabled: native && !self.activity.closed() && !s.suspended,
            visible,
            panel_enabled: self.panel_ready(&s),
        };
        Some(View::capture(
            &s.desktop,
            viewport,
            host,
            previous,
            |index| {
                let available = s.available_icon(index);
                AccessibleItem {
                    name: s.items()[index].name.clone(),
                    enabled: available || s.placeholder(index),
                    invokable: available && self.trial.is_none(),
                }
            },
        ))
    }

    fn panel_ready(&self, s: &State) -> bool {
        s.desktop.board.enabled()
            && self.controls == Controls::Interactive
            && self.trial.is_none()
            && self.activity.ready()
            && !s.mouse().held()
            && !s.desktop.board.capturing()
            && matches!(s.shelf, Some(Ok(_)))
    }

    fn access_ready(&self) -> bool {
        self.trial.is_none()
            && self.activity.ready()
            && !self.controller.active()
            && unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
    }

    fn panel_anchor(&self, req: PanelRequest) -> Option<POINT> {
        if !self.access_ready() || !unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
            return None;
        }
        let mut at = {
            let s = self.state.try_borrow().ok()?;
            if !self.panel_ready(&s)
                || s.suspended
                || !s.desktop.view().visible
                || s.generation() != req.generation
                || s.revision != req.revision
                || s.desktop.board.revision() != req.board
            {
                return None;
            }
            let anchor = req.action.anchor(s.desktop.board.frames())?;
            POINT {
                x: anchor.x - s.layout.bounds.left,
                y: anchor.y - s.layout.bounds.top,
            }
        };
        unsafe { ClientToScreen(self.hwnd, &mut at) }
            .as_bool()
            .then_some(at)
    }

    pub(crate) fn access_panel(&self, req: PanelRequest) -> bool {
        use crate::menu::containers::Command;
        if crate::session::isolated() {
            // No shelf actions are permitted by the release reader or its
            // file-invocation witness. Unit tests pin just one exact ticket.
            #[cfg(not(test))]
            return false;
            #[cfg(test)]
            if TEST_PANEL.take() != Some((self.hwnd, req)) {
                return false;
            }
        }
        let Some(mut at) = self.panel_anchor(req) else {
            return false;
        };
        let command = match req.action {
            PanelAction::Activate(_, tab) => Command::Activate(tab),
            PanelAction::Collapse(panel, collapsed) => Command::Collapse(panel, collapsed),
            PanelAction::More(panel) => {
                // The popup closes if the owner lacks focus. Unlike a mouse
                // click, Invoke need not have activated it. SetFocus pumps
                // messages, so recheck the ticket and anchor afterwards.
                if unsafe { GetFocus() } != self.hwnd {
                    let valid = self.activity.quiet(Quiet::Access, || {
                        if self.check_operation(req.revision).is_err() {
                            return false;
                        }
                        unsafe {
                            let _ = SetFocus(Some(self.hwnd));
                        }
                        true
                    });
                    if valid != Some(true) || unsafe { GetFocus() } != self.hwnd {
                        return false;
                    }
                    let Some(current) = self.panel_anchor(req) else {
                        return false;
                    };
                    at = current;
                }
                self.panel_menu(panel, at);
                return self.last_error.borrow().is_none();
            }
        };
        let ctx = self.shelf_context();
        self.activity
            .quiet(Quiet::Panel, || {
                self.run_shelf_command(ctx, command, &[], at)
            })
            .is_some_and(|result| result.is_ok())
    }

    pub(crate) fn access_action(&self, req: Request) -> bool {
        if !self.access_ready()
            || (crate::session::isolated() && !crate::check::accessibility::allow(&req))
        {
            return false;
        }
        let current = || {
            // Both binding and SetFocus can pump a modal disable. Recheck
            // after each, before the selection or activation is committed.
            unsafe { IsWindowEnabled(self.hwnd) }.as_bool()
                && self.state.try_borrow().is_ok_and(|s| {
                    !s.suspended
                        && !s.mouse().held()
                        && !s.desktop.board.capturing()
                        && s.generation() == req.generation
                        && req.revision == s.revision
                        && req
                            .index
                            .is_none_or(|i| i < s.items().len() && s.desktop.can_target(i))
                })
        };
        if !current() || req.index.is_none() && req.action != Action::Focus {
            return false;
        }
        // Enter a busy state before resolving a redirected root or setting
        // focus: both can re-enter us and invalidate the original request.
        let Some((valid, target)) = self.activity.quiet(Quiet::Access, || {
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
            (valid, target)
        }) else {
            return false;
        };
        if !valid
            || !current()
            || self.activity.closed()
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
            self.perform_item(crate::command::Action::Open, item);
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

#[cfg(test)]
thread_local! {
    static TEST_PANEL: Cell<Option<(HWND, PanelRequest)>> = const { Cell::new(None) };
}

#[cfg(test)]
impl Surface {
    pub(crate) fn permit_panel_test(&self, action: PanelAction) {
        let s = self.state.borrow();
        assert!(
            crate::session::isolated() && !s.source().layer && !s.files.live() && s.shelf.is_some()
        );
        let request = PanelRequest {
            generation: s.generation(),
            revision: s.revision,
            board: s.desktop.board.revision(),
            action,
        };
        assert!(TEST_PANEL.replace(Some((self.hwnd, request))).is_none());
    }
}

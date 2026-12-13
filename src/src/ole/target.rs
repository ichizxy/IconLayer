use super::{
    EFFECTS, Hit, Host, Registration,
    files::{Native, Sources},
    image::Preview,
};
use crate::model::Point;
use std::rc::{Rc, Weak};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{Com::IDataObject, Ole::*, SystemServices::*},
        UI::WindowsAndMessaging::*,
    },
    core::{IUnknown, Interface, Ref, Result, implement, w},
};

pub(super) fn new(state: Weak<Registration>) -> IDropTarget {
    Target { state }.into()
}

fn screen(pt: POINTL) -> POINT {
    POINT { x: pt.x, y: pt.y }
}

fn client(hwnd: HWND, pt: POINTL) -> Option<Point> {
    let mut p = screen(pt);
    unsafe { ScreenToClient(hwnd, &mut p) }
        .as_bool()
        .then_some(Point { x: p.x, y: p.y })
}

pub(super) struct Incoming {
    host: Weak<dyn Host>,
    data: IDataObject,
    identity: IUnknown,
    sources: Option<Rc<Sources>>,
    internal: bool,
    right: bool,
    hit: Hit,
    native: Option<Native>,
    effect: DROPEFFECT,
    allowed: DROPEFFECT,
    keys: MODIFIERKEYS_FLAGS,
    preview: Preview,
}

impl Incoming {
    fn enter(
        state: &Registration,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
        allowed: DROPEFFECT,
    ) -> Option<Self> {
        let identity = data.cast::<IUnknown>().ok()?;
        let outgoing = state.source.borrow().clone();
        let right = keys.contains(MK_RBUTTON);
        if let Some(source) = &outgoing {
            if !state.valid(source.epoch) || identity != source.identity || right != source.right {
                return None;
            }
        } else if state.starting.get() {
            return None;
        }
        Some(Self {
            host: state.host.clone(),
            data: data.clone(),
            identity,
            internal: outgoing.is_some(),
            sources: outgoing.map(|s| s.sources.clone()),
            right,
            hit: Hit::Reject,
            native: None,
            effect: DROPEFFECT_NONE,
            allowed,
            keys,
            preview: Preview::default(),
        })
    }

    pub(super) fn over_bin(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.bin)
    }

    fn hover(&mut self, state: &Registration, epoch: u64, event: &Event) {
        self.effect = DROPEFFECT_NONE;
        let Some(host) = self.host.upgrade() else {
            return;
        };
        let pos = client(state.hwnd, event.pt);
        let mut hit = pos.map_or(Hit::Reject, |p| host.hit(p, self.internal));
        // Binding, data extraction and hover can all pump messages. Pin
        // the original root only for this call, not between callbacks.
        let _root = if let Hit::Root(bound) = &hit {
            let lease = bound.lock_directory().ok();
            if lease.is_none() {
                hit = Hit::Reject;
            }
            lease
        } else {
            None
        };
        let mut allowed = self.allowed & event.allowed;
        if hit != self.hit {
            // Never let a failed/unsupported icon fall through to Layout.
            self.native = None;
            self.hit = hit;
            let target = match &self.hit {
                Hit::Shell(name) => Some(name),
                Hit::Root(root) => Some(&root.source),
                _ => None,
            };
            if let Some(name) = target {
                if self.sources.is_none() {
                    self.sources = Sources::read(&self.data).ok().map(Rc::new);
                }
                if let Some(sources) = &self.sources
                    && state.valid(epoch)
                {
                    self.native = Native::bind(state.dialog_owner, name, sources).ok();
                }
            }
        }
        if let Some(sources) = &self.sources {
            allowed &= sources.allowed();
        }
        self.keys = event.keys;
        if allowed != DROPEFFECT_NONE && state.valid(epoch) {
            if self.hit == Hit::Layout && self.internal {
                self.effect = if allowed.contains(DROPEFFECT_MOVE) {
                    DROPEFFECT_MOVE
                } else {
                    allowed & DROPEFFECT_LINK
                };
            } else if let Some(native) = &mut self.native {
                if native.current() {
                    self.effect = native.hover(&self.data, event.keys, event.pt, allowed);
                    if native.bin
                        && (self.effect != DROPEFFECT_MOVE
                            || event.keys.0 & (MK_CONTROL.0 | MK_ALT) != 0
                            || !host.can_recycle(self.internal, event.keys.contains(MK_SHIFT)))
                    {
                        self.effect = DROPEFFECT_NONE;
                    }
                } else {
                    // Stay rejected until a new hit/DragEnter. Never silently
                    // rebind a different object under the same pointer.
                    self.native = None;
                }
            }
        }
        if !state.valid(epoch) {
            return;
        }
        let accepted = self.effect != DROPEFFECT_NONE;
        let layout = accepted && self.hit == Hit::Layout;
        state.layout.set(layout);
        host.feedback(pos.filter(|_| accepted), self.internal);
        if self.sources.is_some() && state.valid(epoch) {
            self.preview.update(
                state.hwnd,
                &self.data,
                screen(event.pt),
                self.effect,
                layout,
            );
        }
    }

    fn finish(
        &mut self,
        state: &Registration,
        epoch: u64,
        data: &IDataObject,
        event: &Event,
    ) -> Option<DROPEFFECT> {
        let host = self.host.upgrade()?;
        let pos = client(state.hwnd, event.pt)?;
        let sources = self.sources.as_ref()?;
        let allowed = self.allowed & event.allowed & sources.allowed();
        let modifiers = MK_CONTROL.0 | MK_SHIFT.0 | MK_ALT;
        if self.effect & allowed == DROPEFFECT_NONE
            || (self.keys.0 ^ event.keys.0) & modifiers != 0
            || host.hit(pos, self.internal) != self.hit
            || data.cast::<IUnknown>().ok()? != self.identity
            || !state.valid(epoch)
        {
            return None;
        }
        if self.internal
            && self.hit == Hit::Layout
            && self.right
            && !confirm_layout(state.hwnd, screen(event.pt))
        {
            return None;
        }
        let permanent = event.keys.contains(MK_SHIFT);
        if self.over_bin() {
            if !self.internal
                || self.effect != DROPEFFECT_MOVE
                || !host.can_recycle(true, permanent)
            {
                return None;
            }
            let label = if permanent {
                w!("永久删除…")
            } else {
                w!("移到回收站")
            };
            if self.right && !confirm(state.hwnd, screen(event.pt), label) {
                return None;
            }
        }
        // Even a retained IDataObject can return different files at release.
        // Recheck after Shell calls and any popup's nested message loop.
        if !sources.unchanged(data)
            || !state.valid(epoch)
            || client(state.hwnd, event.pt) != Some(pos)
            || host.hit(pos, self.internal) != self.hit
        {
            return None;
        }
        let effect = if self.internal && self.hit == Hit::Layout {
            if !state.can_commit(epoch) || !host.commit(pos) {
                return None;
            }
            self.effect
        } else {
            let native = self.native.as_mut()?;
            let _root = match &self.hit {
                Hit::Root(bound) => Some(bound.lock_directory().ok()?),
                _ => None,
            };
            if !native.current() || !state.can_commit(epoch) {
                return None;
            }
            if let Hit::Root(bound) = &self.hit {
                bound.validate().ok()?;
            }
            // Shell negotiated the effect. Do not call its Drop for the
            // Recycle Bin: only our guarded backend may commit this intent.
            if native.bin {
                let done = host.recycle(&sources.names(), permanent, &|| state.valid(epoch));
                if !done {
                    return None;
                }
                DROPEFFECT_MOVE
            } else {
                let result = native.finish(data, event.keys, event.pt, allowed);
                if state.valid(epoch) {
                    host.refresh();
                }
                result
            }
        };
        self.preview.finish(data, screen(event.pt), effect);
        Some(effect)
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some(host) = self.host.upgrade() {
            host.feedback(None, self.internal);
        }
    }
}

pub(crate) fn confirm_layout(hwnd: HWND, pt: POINT) -> bool {
    confirm(hwnd, pt, w!("移动图标到此处"))
}
fn confirm(hwnd: HWND, pt: POINT, label: windows::core::PCWSTR) -> bool {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return false;
        };
        let ok = (!crate::check::isolated() || crate::check::operations::cancel_right(hwnd))
            && AppendMenuW(menu, MF_STRING, 1, label).is_ok()
            && AppendMenuW(menu, MF_STRING, 2, w!("取消")).is_ok()
            && TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            )
            .0 == 1;
        let _ = DestroyMenu(menu);
        ok
    }
}

struct Event {
    pt: POINTL,
    keys: MODIFIERKEYS_FLAGS,
    allowed: DROPEFFECT,
}

enum Step<'a> {
    Enter(Option<&'a IDataObject>),
    Over,
    Finish(Option<&'a IDataObject>),
}

#[implement(IDropTarget)]
struct Target {
    state: Weak<Registration>,
}

impl Target {
    fn dispatch(
        &self,
        step: Step,
        keys: MODIFIERKEYS_FLAGS,
        pt: POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if effect.is_null() {
            return Err(E_POINTER.into());
        }
        let allowed = unsafe { effect.replace(DROPEFFECT_NONE) } & EFFECTS;
        let Some(state) = self.state.upgrade() else {
            return Ok(());
        };
        let epoch = state.epoch.get();
        if !state.valid(epoch) {
            state.cancel();
            return Ok(());
        }
        if state.receiving.replace(true) {
            // A nested Target callback cannot take over or finish the outer
            // drag. Poison its epoch before returning a forbidden cursor.
            state.cancel();
            return Ok(());
        }
        let event = Event { pt, keys, allowed };
        let mut current = state.incoming.take();
        let mut result = DROPEFFECT_NONE;
        match step {
            Step::Enter(data) => {
                drop(current);
                current = data.and_then(|d| Incoming::enter(&state, d, keys, allowed));
            }
            Step::Over => {}
            Step::Finish(data) => {
                if let (Some(mut incoming), Some(data)) = (current.take(), data) {
                    result = incoming
                        .finish(&state, epoch, data, &event)
                        .unwrap_or_default();
                }
            }
        }
        if let Some(mut incoming) = current {
            incoming.hover(&state, epoch, &event);
            if state.valid(epoch) {
                result = incoming.effect;
                state.incoming.replace(Some(incoming));
            }
        } else {
            state.layout.set(false);
        }
        state.receiving.set(false);
        unsafe { effect.write(result) };
        Ok(())
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Step::Enter(data.as_ref()), keys, *pt, effect)
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Step::Over, keys, *pt, effect)
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(state) = self.state.upgrade() {
            if state.receiving.get() {
                state.cancel();
            } else {
                state.leave();
            }
        }
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.dispatch(Step::Finish(data.as_ref()), keys, *pt, effect)
    }
}

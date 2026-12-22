use super::{
    EFFECTS, Hit, Host, Registration,
    files::{Native, Sources},
    image::Preview,
};
use crate::{model::Point, snapshot::Bound};
use file_policy::drag::{self, Blank, Drag, Effects, Modifiers, Offer};
use std::rc::{Rc, Weak};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ScreenToClient,
        System::{Com::IDataObject, Ole::*, SystemServices::*},
        UI::WindowsAndMessaging::*,
    },
    core::{IUnknown, Interface, PCWSTR, Ref, Result, implement, w},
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

fn modifiers(keys: MODIFIERKEYS_FLAGS) -> Modifiers {
    Modifiers {
        control: keys.contains(MK_CONTROL),
        shift: keys.contains(MK_SHIFT),
        alt: keys.0 & MK_ALT != 0,
    }
}

fn effects(allowed: DROPEFFECT) -> Effects {
    Effects {
        copy: allowed.contains(DROPEFFECT_COPY),
        move_items: allowed.contains(DROPEFFECT_MOVE),
        link: allowed.contains(DROPEFFECT_LINK),
    }
}

fn ole_effect(effect: Effects) -> DROPEFFECT {
    let mut result = DROPEFFECT_NONE;
    if effect.copy {
        result |= DROPEFFECT_COPY;
    }
    if effect.move_items {
        result |= DROPEFFECT_MOVE;
    }
    if effect.link {
        result |= DROPEFFECT_LINK;
    }
    result
}

impl drag::LayoutAccess for dyn Host + '_ {
    fn can_arrange(&self) -> bool {
        Host::can_arrange(self)
    }
    fn can_create(&self) -> bool {
        Host::can_create(self)
    }
}

fn label(action: Blank) -> PCWSTR {
    match action {
        Blank::Arrange => w!("移动图标到此处"),
        Blank::Copy => w!("复制到此处"),
        Blank::Link => w!("在此处创建快捷方式"),
    }
}

pub(super) struct Incoming {
    host: Weak<dyn Host>,
    data: IDataObject,
    identity: IUnknown,
    sources: Option<Rc<Sources>>,
    drag: Drag,
    hit: Hit,
    hover_pos: Option<Point>,
    native: Option<Native>,
    external: Option<Vec<Bound>>,
    blank: Option<Blank>,
    effect: Effects,
    keys: Modifiers,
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
            drag: Drag {
                internal: outgoing.is_some(),
                right,
                allowed: effects(allowed),
            },
            sources: outgoing.map(|s| s.sources.clone()),
            hit: Hit::Reject,
            hover_pos: None,
            native: None,
            external: None,
            blank: None,
            effect: Effects::NONE,
            keys: modifiers(keys),
            preview: Preview::default(),
        })
    }

    pub(super) fn over_bin(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.bin)
    }

    fn offer(&self, event: &Event) -> Option<Offer> {
        let source = self.sources.as_ref()?.allowed();
        Some(self.drag.offer(
            modifiers(event.keys),
            effects(event.allowed),
            effects(source),
        ))
    }

    fn hover(&mut self, state: &Registration, epoch: u64, event: &Event) {
        self.effect = Effects::NONE;
        self.blank = None;
        let Some(host) = self.host.upgrade() else {
            return;
        };
        let pos = client(state.hwnd, event.pt);
        self.hover_pos = pos;
        let mut hit = pos.map_or(Hit::Reject, |p| host.hit(p, self.drag.internal));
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
                    if !self.drag.internal
                        && self.over_bin()
                        && self.external.is_none()
                        && state.valid(epoch)
                    {
                        self.external = sources.recycle_files(&self.data);
                    }
                }
            }
        }
        self.keys = modifiers(event.keys);
        if let Some(offer) = self.offer(event)
            && offer.allowed != Effects::NONE
            && state.valid(epoch)
        {
            if matches!(self.hit, Hit::Shelf { .. }) {
                self.effect = offer.shelf();
            } else if self.hit == Hit::Layout {
                if let Some((choice, effect)) = offer.desktop(host.as_ref()) {
                    self.blank = Some(choice);
                    self.effect = effect;
                }
            } else if let Some(native) = &mut self.native {
                if native.current() {
                    self.effect = offer.native(
                        native.bin,
                        self.external.is_some(),
                        |allowed| {
                            effects(native.hover(
                                &self.data,
                                event.keys,
                                event.pt,
                                ole_effect(allowed),
                            ))
                        },
                        |permanent| host.can_recycle(self.external.as_deref(), permanent),
                    );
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
        let accepted = self.effect != Effects::NONE;
        let shelf = matches!(self.hit, Hit::Shelf { .. });
        let layout = accepted && (shelf || self.hit == Hit::Layout && host.can_arrange());
        state
            .layout
            .set(layout && (shelf || self.blank == Some(Blank::Arrange)));
        host.feedback(pos.filter(|_| accepted), self.drag.internal);
        if self.sources.is_some() && state.valid(epoch) {
            self.preview.update(
                state.hwnd,
                &self.data,
                screen(event.pt),
                ole_effect(self.effect),
                layout,
            );
        }
    }

    // OLE need not send DragOver while the pointer rests. Only an actual
    // edge scroll may advance the pinned gap, and only before revalidation.
    fn pin_release(&mut self, host: &dyn Host, pos: Point) -> bool {
        let hit = host.hit(pos, self.drag.internal);
        if hit == self.hit {
            return true;
        }
        if self.drag.internal
            && self.hover_pos == Some(pos)
            && let Hit::Shelf {
                revision,
                target: Some(next),
            } = hit
            && let Hit::Shelf {
                revision: old,
                target: Some(prev),
            } = self.hit
            && revision == old
            && (next.panel, next.tab) == (prev.panel, prev.tab)
            && host.edge_drop_origin(pos) == Some(prev)
        {
            self.hit = hit;
            return true;
        }
        false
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
        let offer = self.offer(event)?;
        if !offer.accepts(self.keys, self.effect)
            || !self.pin_release(host.as_ref(), pos)
            || data.cast::<IUnknown>().ok()? != self.identity
            || !state.valid(epoch)
        {
            return None;
        }
        let sources = self.sources.as_ref()?;
        let mut choice = self.blank;
        if self.drag.right
            && matches!(self.hit, Hit::Shelf { .. })
            && !confirm_layout(state.hwnd, screen(event.pt))
        {
            return None;
        }
        if self.drag.right && choice.is_some() {
            let options = offer.menu(host.as_ref()).collect::<Vec<_>>();
            let labels = options.iter().copied().map(label).collect::<Vec<_>>();
            choice = Some(*options.get(popup(state.hwnd, screen(event.pt), &labels)?)?);
        }
        let recycle = if self.over_bin() {
            let plan = offer.recycle(self.effect, self.external.is_some(), |permanent| {
                host.can_recycle(self.external.as_deref(), permanent)
            })?;
            if !state.can_commit(epoch) {
                return None;
            }
            let label = if plan.permanent {
                w!("永久删除…")
            } else {
                w!("移到回收站")
            };
            if self.drag.right && !confirm(state.hwnd, screen(event.pt), label) {
                return None;
            }
            if let Some(items) = &self.external
                && (!sources.still_offered(data, items)
                    || !state.can_commit(epoch)
                    || !host.confirm_recycle(items))
            {
                return None;
            }
            Some(plan)
        } else {
            None
        };
        // Even a retained IDataObject can return different files at release.
        // Recheck after Shell calls and any popup's nested message loop.
        let current = match &self.external {
            Some(items) if self.over_bin() => sources.still_offered(data, items),
            _ => sources.unchanged(data),
        };
        if !current
            || data.cast::<IUnknown>().ok()? != self.identity
            || !state.valid(epoch)
            || client(state.hwnd, event.pt) != Some(pos)
            || host.hit(pos, self.drag.internal) != self.hit
        {
            return None;
        }
        let effect = if self.drag.internal && matches!(self.hit, Hit::Shelf { .. }) {
            if !state.can_commit(epoch) || !host.commit(pos, &self.hit, &sources.names()) {
                return None;
            }
            ole_effect(self.effect)
        } else if self.drag.internal && self.hit == Hit::Layout {
            let choice = choice?;
            let effect = offer.effect(choice, host.as_ref());
            if effect == Effects::NONE || !state.can_commit(epoch) {
                return None;
            }
            let done = match choice {
                Blank::Arrange => host.commit(pos, &self.hit, &sources.names()),
                Blank::Copy | Blank::Link => {
                    host.create(&sources.names(), pos, choice == Blank::Link, &|| {
                        state.valid(epoch)
                    })
                }
            };
            if !done {
                return None;
            }
            ole_effect(effect)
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
            // Only our guarded backend may commit a recycle intent.
            if native.bin {
                let plan = recycle?;
                let done = host.recycle(
                    &sources.names(),
                    self.external.as_deref(),
                    plan.permanent,
                    &|| state.valid(epoch),
                );
                if !done {
                    return None;
                }
                if plan.report == Effects::NONE {
                    // An unavailable feedback format cannot undo a committed
                    // recycle. Still report NONE and never retry the operation.
                    let _ = crate::operations::acknowledge_recycle(data);
                    return None;
                }
                ole_effect(plan.report)
            } else {
                let result = native.finish(data, event.keys, event.pt, ole_effect(offer.allowed));
                if state.valid(epoch) {
                    host.shell_drop(result.is_some_and(|effect| {
                        sources.shell_changed(effect, self.effect == Effects::MOVE)
                    }));
                }
                result.unwrap_or(DROPEFFECT_NONE)
            }
        };
        self.preview.finish(data, screen(event.pt), effect);
        Some(effect)
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        if let Some(host) = self.host.upgrade() {
            host.feedback(None, self.drag.internal);
        }
    }
}

pub(crate) fn confirm_layout(hwnd: HWND, pt: POINT) -> bool {
    confirm(hwnd, pt, label(Blank::Arrange))
}
fn confirm(hwnd: HWND, pt: POINT, label: PCWSTR) -> bool {
    popup(hwnd, pt, &[label]) == Some(0)
}
fn popup(hwnd: HWND, pt: POINT, labels: &[PCWSTR]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let selected = if !labels.is_empty()
            && (!crate::session::isolated() || crate::check::operations::cancel_right(hwnd))
            && labels
                .iter()
                .enumerate()
                .all(|(i, label)| AppendMenuW(menu, MF_STRING, i + 1, *label).is_ok())
            && AppendMenuW(menu, MF_STRING, labels.len() + 1, w!("取消")).is_ok()
        {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                hwnd,
                None,
            )
            .0 as usize
        } else {
            0
        };
        let _ = DestroyMenu(menu);
        selected
            .checked_sub(1)
            .filter(|&index| index < labels.len())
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
                    if incoming.drag.internal
                        && let Some(source) = state.source.borrow().as_ref()
                    {
                        source.finished_here.set(true);
                    }
                    result = incoming
                        .finish(&state, epoch, data, &event)
                        .unwrap_or_default();
                }
            }
        }
        if let Some(mut incoming) = current {
            incoming.hover(&state, epoch, &event);
            if state.valid(epoch) {
                result = ole_effect(incoming.effect);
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

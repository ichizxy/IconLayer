use super::{
    EFFECTS, Hit, Host, Registration,
    files::{Native, Sources},
    image::Preview,
};
use crate::{model::Point, snapshot::Bound};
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

#[derive(Clone, Copy, PartialEq)]
enum Blank {
    Arrange,
    Copy,
    Link,
}

// Namespace icons only advertise LINK. For a *local* layout move this
// is an OLE handshake, never a request to create a shortcut.
fn layout_effect(files: bool, allowed: DROPEFFECT) -> DROPEFFECT {
    allowed
        & if files {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_LINK
        }
}

impl Blank {
    fn intent(keys: MODIFIERKEYS_FLAGS) -> Self {
        if keys.0 & MK_ALT != 0 || keys.contains(MK_CONTROL | MK_SHIFT) {
            Self::Link
        } else if keys.contains(MK_CONTROL) {
            Self::Copy
        } else {
            Self::Arrange
        }
    }

    fn effect(self, host: &dyn Host, files: bool, allowed: DROPEFFECT) -> DROPEFFECT {
        match self {
            Self::Arrange if host.can_arrange() => layout_effect(files, allowed),
            Self::Copy if files && host.can_create() => allowed & DROPEFFECT_COPY,
            Self::Link if files && host.can_create() => allowed & DROPEFFECT_LINK,
            _ => DROPEFFECT_NONE,
        }
    }

    fn label(self) -> PCWSTR {
        match self {
            Self::Arrange => w!("移动图标到此处"),
            Self::Copy => w!("复制到此处"),
            Self::Link => w!("在此处创建快捷方式"),
        }
    }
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
    external: Option<Vec<Bound>>,
    blank: Option<Blank>,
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
            external: None,
            blank: None,
            effect: DROPEFFECT_NONE,
            allowed,
            keys,
            preview: Preview::default(),
        })
    }

    pub(super) fn over_bin(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.bin)
    }

    fn bin_allowed(&self, host: &dyn Host, keys: MODIFIERKEYS_FLAGS) -> bool {
        keys.0 & (MK_CONTROL.0 | MK_ALT) == 0
            && (self.internal || self.external.is_some() && !keys.contains(MK_SHIFT))
            && host.can_recycle(self.external.as_deref(), keys.contains(MK_SHIFT))
    }

    fn hover(&mut self, state: &Registration, epoch: u64, event: &Event) {
        self.effect = DROPEFFECT_NONE;
        self.blank = None;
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
                    if !self.internal
                        && self.over_bin()
                        && self.external.is_none()
                        && state.valid(epoch)
                    {
                        self.external = sources.recycle_files(&self.data);
                    }
                }
            }
        }
        if let Some(sources) = &self.sources {
            allowed &= sources.allowed();
        }
        self.keys = event.keys;
        if allowed != DROPEFFECT_NONE && state.valid(epoch) {
            if self.internal && matches!(self.hit, Hit::Shelf { .. }) {
                // A shelf has no directory. Neither modifiers nor automatic
                // desktop arrangement can turn this into a file operation.
                if let Some(sources) = &self.sources {
                    self.effect = layout_effect(sources.allowed() == EFFECTS, allowed);
                }
            } else if self.hit == Hit::Layout && self.internal {
                let files = self
                    .sources
                    .as_ref()
                    .is_some_and(|s| s.allowed() == EFFECTS);
                let intent = Blank::intent(event.keys);
                // A right drag can offer copies even when auto-arrange
                // forbids moving icons. A left drag must never substitute.
                for choice in [intent, Blank::Copy, Blank::Link, Blank::Arrange] {
                    self.effect = choice.effect(host.as_ref(), files, allowed);
                    if self.effect != DROPEFFECT_NONE {
                        self.blank = Some(choice);
                        break;
                    }
                    if !self.right {
                        break;
                    }
                }
            } else if let Some(native) = &mut self.native {
                if native.current() {
                    self.effect = if native.bin && !self.internal {
                        // Never give the external object to the bin handler:
                        // it could signal TARGETCLSID=RecycleBin to the source.
                        allowed & DROPEFFECT_MOVE
                    } else {
                        native.hover(&self.data, event.keys, event.pt, allowed)
                    };
                    if native.bin
                        && (self.effect != DROPEFFECT_MOVE
                            || !self.bin_allowed(host.as_ref(), event.keys))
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
        let shelf = matches!(self.hit, Hit::Shelf { .. });
        let layout = accepted && (shelf || self.hit == Hit::Layout && host.can_arrange());
        state
            .layout
            .set(layout && (shelf || self.blank == Some(Blank::Arrange)));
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
        let files = sources.allowed() == EFFECTS;
        let mut choice = self.blank;
        if self.right
            && matches!(self.hit, Hit::Shelf { .. })
            && !confirm_layout(state.hwnd, screen(event.pt))
        {
            return None;
        }
        if self.right && choice.is_some() {
            let options = [Blank::Arrange, Blank::Copy, Blank::Link]
                .into_iter()
                .filter(|action| action.effect(host.as_ref(), files, allowed) != DROPEFFECT_NONE)
                .collect::<Vec<_>>();
            let labels = options.iter().map(|a| a.label()).collect::<Vec<_>>();
            choice = Some(*options.get(popup(state.hwnd, screen(event.pt), &labels)?)?);
        }
        let permanent = event.keys.contains(MK_SHIFT);
        if self.over_bin() {
            if self.effect != DROPEFFECT_MOVE
                || !self.bin_allowed(host.as_ref(), event.keys)
                || !state.can_commit(epoch)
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
            if let Some(items) = &self.external
                && (!sources.still_offered(data, items)
                    || !state.can_commit(epoch)
                    || !host.confirm_recycle(items))
            {
                return None;
            }
        }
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
            || host.hit(pos, self.internal) != self.hit
        {
            return None;
        }
        let effect = if self.internal && matches!(self.hit, Hit::Shelf { .. }) {
            if !state.can_commit(epoch) || !host.commit(pos, &self.hit, &sources.names()) {
                return None;
            }
            self.effect
        } else if self.internal && self.hit == Hit::Layout {
            let choice = choice?;
            let effect = choice.effect(host.as_ref(), files, allowed);
            if effect == DROPEFFECT_NONE || !state.can_commit(epoch) {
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
            effect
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
                let done = host.recycle(
                    &sources.names(),
                    self.external.as_deref(),
                    permanent,
                    &|| state.valid(epoch),
                );
                // Returning MOVE may authorize the external source to
                // delete a replacement. The backend already did all work.
                if !done {
                    return None;
                }
                if !self.internal {
                    // An unavailable feedback format cannot undo a committed
                    // recycle. Still report NONE and never retry the operation.
                    let _ = crate::operations::acknowledge_recycle(data);
                    return None;
                }
                DROPEFFECT_MOVE
            } else {
                let result = native.finish(data, event.keys, event.pt, allowed);
                if state.valid(epoch) {
                    host.shell_drop(result.is_some_and(|effect| {
                        sources.shell_changed(effect, self.effect == DROPEFFECT_MOVE)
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
            host.feedback(None, self.internal);
        }
    }
}

pub(crate) fn confirm_layout(hwnd: HWND, pt: POINT) -> bool {
    confirm(hwnd, pt, w!("移动图标到此处"))
}
fn confirm(hwnd: HWND, pt: POINT, label: PCWSTR) -> bool {
    popup(hwnd, pt, &[label]) == Some(0)
}
fn popup(hwnd: HWND, pt: POINT, labels: &[PCWSTR]) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let selected = if !labels.is_empty()
            && (!crate::check::isolated() || crate::check::operations::cancel_right(hwnd))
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
                    if incoming.internal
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

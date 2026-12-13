//! The app's OLE boundary. Callbacks and registrations belong to the UI STA.
//! The window owns layout changes. Windows Shell handlers own native drops.
mod data;
mod folder;
mod source;
mod source_witness;
#[cfg(test)]
mod tests;

pub(crate) use data::ShellItem;
pub(crate) use folder::{FolderDrag, NativeTarget};
pub(crate) use source::MoveIncomplete;
pub(crate) use source::{DisplayedSource, DragEnd, start_drag_button};
#[cfg(test)]
pub(crate) use source::{start_drag, with_native_loop};
pub(crate) use source_witness::{EntryWitness, PressWitness};

use crate::Result;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::{E_POINTER, HANDLE, HWND, POINT, POINTL},
        System::{
            Com::IDataObject,
            Ole::*,
            SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{Shell::IShellItem, WindowsAndMessaging::*},
    },
    core::{IUnknown, Interface, Ref, implement, w},
};

const WINDOW_TOKEN: windows::core::PCWSTR = w!("DesktopDrawing.OleRegistration.v1");
const TRANSFER: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);

#[cfg(test)]
pub(crate) fn explorer_file_data_for_test(window: HWND, path: &Path) -> Result<IDataObject> {
    tests::explorer_data(window, path)
}

#[cfg(test)]
pub(crate) fn explorer_selection_data_for_test(
    window: HWND,
    paths: &[std::path::PathBuf],
) -> Result<IDataObject> {
    let (parent, children, _pidls) = super::siblings(paths)?;
    Ok(unsafe { parent.GetUIObjectOf(window, &children, None)? })
}

pub(crate) fn resolve(path: &Path) -> Result<IShellItem> {
    super::item(path)
}

pub(crate) enum Destination {
    Placement,
    /// Hover only. The source cancels the native loop and commits locally at
    /// the actual peer release point. Never invoke a destination file handler.
    PeerPlacement,
    Native(NativeTarget),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeKind {
    ShellItem,
    RecycleBin,
}

#[derive(Clone, Copy)]
pub(crate) struct DropLocation {
    pub(crate) point: POINT,
    pub(crate) local: bool,
    pub(crate) origin: Option<HWND>,
    pub(crate) dropping: bool,
}

pub(crate) struct DropFeedback {
    pub(crate) location: DropLocation,
    pub(crate) effect: DROPEFFECT,
    pub(crate) physical: bool,
}

/// Revoke before the live layer restores Explorer. WM_DESTROY must also call
/// `window_destroying` for destruction not initiated by the owner.
pub(crate) struct Registration {
    lease: Lease,
    // OLE also holds a reference. Keep ours until after revocation completes.
    _target: IDropTarget,
    pub(crate) wallpaper: Option<(std::path::PathBuf, NativeTarget)>,
}

#[derive(Clone)]
pub(crate) struct Lease {
    window: HWND,
    token: Rc<u8>,
}

impl Lease {
    fn cookie(&self) -> HANDLE {
        HANDLE(Rc::as_ptr(&self.token).cast_mut().cast())
    }

    pub(crate) fn valid(&self) -> bool {
        unsafe { GetPropW(self.window, WINDOW_TOKEN) == self.cookie() }
    }
}

impl Registration {
    /// All points are physical screen coordinates. `local` means the payload
    /// belongs to a drag started by this exact registration; `origin`
    /// identifies the verified source even at another registration. Keep callback
    /// borrows short: data providers and the native folder can dispatch window
    /// messages. Return an owned folder object, not a borrow into the UI.
    pub(crate) fn new(
        window: HWND,
        locate: impl Fn(DropLocation) -> Option<Destination> + 'static,
        place: impl Fn(DropLocation, Vec<ShellItem>) -> Result<bool> + 'static,
        feedback: impl Fn(Option<DropFeedback>) + 'static,
    ) -> Result<Self> {
        let lease = Lease {
            window,
            token: Rc::new(0),
        };
        let target: IDropTarget = Target {
            lease: lease.clone(),
            locate: Box::new(locate),
            place: Box::new(place),
            feedback: Box::new(feedback),
            incoming: RefCell::new(None),
            processing: Cell::new(false),
        }
        .into();
        unsafe {
            RegisterDragDrop(window, &target)?;
            if let Err(error) = SetPropW(window, WINDOW_TOKEN, Some(lease.cookie())) {
                let _ = RevokeDragDrop(window);
                return Err(error.into());
            }
        }
        Ok(Self {
            lease,
            _target: target,
            wallpaper: None,
        })
    }

    pub(crate) fn lease(&self) -> Lease {
        self.lease.clone()
    }

    #[cfg(test)]
    pub(crate) fn registered_target_for_test(&self) -> IDropTarget {
        assert!(
            self.lease.valid(),
            "test must use the actual registered target"
        );
        self._target.clone()
    }
    pub(crate) fn revoke(&self) {
        if self.lease.valid() {
            window_destroying(self.lease.window);
            // Release a hovered directory/data object while the owner still
            // holds the HWND. The dead lease suppresses application callbacks.
            unsafe {
                let _ = self._target.DragLeave();
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.revoke();
    }
}

pub(crate) fn window_destroying(window: HWND) {
    unsafe {
        // Invalidate leases first. A nested loop sees cancellation even if
        // RevokeDragDrop causes reentrant window messages.
        if RemovePropW(window, WINDOW_TOKEN).is_ok() {
            let _ = RevokeDragDrop(window);
        }
    }
}

struct Incoming {
    data: IDataObject,
    local: bool,
    origin: Option<HWND>,
    offered: DROPEFFECT,
    buttons: MODIFIERKEYS_FLAGS,
    item_format: Option<data::ItemFormat>,
    hover: Option<(NativeTarget, folder::NativeHover)>,
    recycle_sources: Option<source::MoveSources>,
}

impl Incoming {
    fn new(
        lease: &Lease,
        data: &IDataObject,
        offered: DROPEFFECT,
        keys: MODIFIERKEYS_FLAGS,
    ) -> Self {
        let (local, origin) = source::origin(lease, data);
        Self {
            data: data.clone(),
            local,
            origin,
            offered,
            buttons: keys & (MK_LBUTTON | MK_RBUTTON | MK_MBUTTON),
            item_format: None,
            hover: None,
            recycle_sources: None,
        }
    }

    fn native_allowance(&mut self, kind: NativeKind, keys: MODIFIERKEYS_FLAGS) -> DROPEFFECT {
        if kind == NativeKind::RecycleBin {
            // Never forward Shift (permanent deletion), copy/link, or a
            // right-drag menu as a request to recycle.
            if !self.offered.contains(DROPEFFECT_MOVE)
                || (keys | self.buttons).0 & !(MK_LBUTTON.0) != 0
            {
                return DROPEFFECT_NONE;
            }
            if self.recycle_sources.is_none() {
                let items = self.item_format().read(&self.data);
                self.recycle_sources = Some(
                    items
                        .ok()
                        .and_then(|items| source::MoveSources::for_recycle(&items))
                        .unwrap_or_default(),
                );
            }
            return if self
                .recycle_sources
                .as_ref()
                .is_some_and(|rows| !rows.is_empty())
            {
                DROPEFFECT_MOVE
            } else {
                DROPEFFECT_NONE
            };
        }
        // Pass every source-offered effect and the actual key state. The
        // handler, not the desktop, chooses the default for this payload.
        self.offered
    }

    fn hover(&mut self, target: NativeTarget) -> &mut folder::NativeHover {
        if self
            .hover
            .as_ref()
            .is_none_or(|(old, _)| !old.same_handler(&target))
        {
            self.hover = None; // DragLeave before entering a different target.
            let hover = target.hover();
            self.hover = Some((target, hover));
        }
        &mut self.hover.as_mut().unwrap().1
    }

    fn item_format(&mut self) -> data::ItemFormat {
        *self
            .item_format
            .get_or_insert_with(|| data::ItemFormat::query(&self.data))
    }
}

// An optional presentation observer, installed only on the wallpaper. It cannot
// change the data object, choose an effect, or prevent the native operation.
pub(crate) type ObserveDrop = dyn Fn(POINT, Vec<ShellItem>) -> Option<Box<dyn FnOnce(DropReceipt)>>;
pub(crate) struct DropReceipt {
    object: IDataObject,
    asynchronous: Option<windows::Win32::UI::Shell::IDataObjectAsyncCapability>,
    immediate: DROPEFFECT,
    pub(crate) negotiated: DROPEFFECT,
    allowed: DROPEFFECT,
}
impl DropReceipt {
    #[cfg(test)]
    pub(crate) fn async_move_for_test(object: IDataObject) -> Self {
        Self {
            asynchronous: object.cast().ok(),
            object,
            immediate: DROPEFFECT_NONE,
            allowed: DROPEFFECT_MOVE,
            negotiated: DROPEFFECT_MOVE,
        }
    }
    pub(crate) fn pending(&self) -> bool {
        self.asynchronous
            .as_ref()
            .is_some_and(|a| unsafe { a.InOperation() }.is_ok_and(|v| v.as_bool()))
    }
    pub(crate) fn performed(&self) -> DROPEFFECT {
        use windows::Win32::UI::Shell::{
            CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT,
        };
        // Ask after EndOperation: an asynchronous target need not have
        // published either receipt at the instant IDropTarget::Drop returns.
        data::effect(&self.object, CFSTR_LOGICALPERFORMEDDROPEFFECT)
            .or_else(|| data::effect(&self.object, CFSTR_PERFORMEDDROPEFFECT))
            .unwrap_or(self.immediate)
            & self.allowed
    }
}
// Opt-in diagnostic for live Explorer/OLE verification. No file names or data.
pub(crate) fn placement_tracing() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("DESKTOP_DRAW_TRACE_DROP").is_some())
}
pub(crate) fn placement_trace(message: std::fmt::Arguments<'_>) {
    if placement_tracing() {
        eprintln!("desktop-drop {message}");
    }
}
type Locate = dyn Fn(DropLocation) -> Option<Destination>;
type Placement = dyn Fn(DropLocation, Vec<ShellItem>) -> Result<bool>;
type Feedback = dyn Fn(Option<DropFeedback>);

#[implement(IDropTarget)]
struct Target {
    lease: Lease,
    locate: Box<Locate>,
    place: Box<Placement>,
    feedback: Box<Feedback>,
    incoming: RefCell<Option<Incoming>>,
    processing: Cell<bool>,
}

impl Target {
    fn begin(&self) -> Option<Processing<'_>> {
        if self.lease.valid() && !self.processing.replace(true) {
            Some(Processing(&self.processing))
        } else {
            None
        }
    }

    fn motion(
        &self,
        incoming: &mut Incoming,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
        destination: Option<Destination>,
    ) -> Result<DROPEFFECT> {
        match destination {
            Some(Destination::Native(target)) if self.lease.valid() => {
                let kind = target.kind;
                let allowed = incoming.native_allowance(kind, keys);
                if allowed == DROPEFFECT_NONE {
                    incoming.hover = None;
                    return Ok(DROPEFFECT_NONE);
                }
                let data = incoming.data.clone();
                incoming.hover(target).update(&data, point, keys, allowed)
            }
            Some(Destination::Placement | Destination::PeerPlacement) if self.lease.valid() => {
                incoming.hover = None;
                Ok(placement_effect(incoming))
            }
            _ => {
                incoming.hover = None;
                Ok(DROPEFFECT_NONE)
            }
        }
    }

    fn track(
        &self,
        mut incoming: Incoming,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
        effect: &mut DROPEFFECT,
    ) {
        let location = DropLocation {
            point: screen(point),
            local: incoming.local,
            origin: incoming.origin,
            dropping: false,
        };
        let destination = (self.locate)(location);
        let physical = matches!(destination, Some(Destination::Native(..)));
        let result = self.motion(&mut incoming, point, keys, destination);
        if result.is_err() {
            incoming.hover = None;
        }
        if self.lease.valid() {
            *effect = result.unwrap_or(DROPEFFECT_NONE);
            (self.feedback)(Some(DropFeedback {
                location,
                effect: *effect,
                physical,
            }));
            if self.lease.valid() {
                self.incoming.replace(Some(incoming));
            } else {
                *effect = DROPEFFECT_NONE;
            }
        }
    }

    fn finish(
        &self,
        mut incoming: Incoming,
        point: POINTL,
        keys: MODIFIERKEYS_FLAGS,
    ) -> Result<DROPEFFECT> {
        let location = DropLocation {
            point: screen(point),
            local: incoming.local,
            origin: incoming.origin,
            dropping: true,
        };
        match (self.locate)(DropLocation {
            dropping: false,
            ..location
        }) {
            Some(Destination::Native(target)) if self.lease.valid() => {
                let kind = target.kind;
                // Recheck the final key state even if no DragOver was
                // delivered after Ctrl or Shift was released.
                if kind == NativeKind::RecycleBin
                    && !incoming
                        .hover
                        .as_ref()
                        .is_some_and(|(hover, _)| hover.same_handler(&target))
                {
                    return Ok(DROPEFFECT_NONE); // never recycle an unpreviewed drop
                }
                let allowed = incoming.native_allowance(kind, keys);
                if allowed == DROPEFFECT_NONE {
                    return Ok(DROPEFFECT_NONE);
                }
                let data = incoming.data.clone();
                let pressed = keys | incoming.buttons;
                let hover = incoming.hover(target.clone());
                // DragOver previews the final modifiers while the gesture is
                // still down. Shell may otherwise treat the synthetic hover
                // as a different mouse gesture and pop a drop-command menu.
                let negotiated = hover.update(&data, point, pressed, allowed)?;
                if negotiated == DROPEFFECT_NONE || !self.lease.valid() {
                    return Ok(DROPEFFECT_NONE);
                }
                // Only the native target communicates transfer receipts to
                // Explorer. Its immediate effect may intentionally be NONE
                // after an optimized move; do not substitute logical MOVE.
                if kind == NativeKind::RecycleBin {
                    // The same IDataObject can serve a different list at release.
                    // Recheck the entire batch, not merely its first item.
                    let items = incoming.item_format().read(&data)?;
                    if !incoming
                        .recycle_sources
                        .as_ref()
                        .is_some_and(|sources| sources.matches_files(&items))
                    {
                        return Ok(DROPEFFECT_NONE);
                    }
                }
                placement_trace(format_args!(
                    "release screen=({}, {}) wallpaper={} allowed={} negotiated={}",
                    point.x,
                    point.y,
                    target.observe.is_some(),
                    allowed.0,
                    negotiated.0
                ));
                let completion = target.observe.as_ref().and_then(|observe| {
                    let items = incoming
                        .item_format()
                        .read(&data)
                        .inspect_err(|_| placement_trace(format_args!("identity-read failed")))
                        .ok()?;
                    observe(location.point, items)
                });
                // DragOver and the data provider can dispatch messages.
                // Recheck the source witnesses and displayed target after both.
                if (incoming.local || target.observe.is_some() || kind == NativeKind::RecycleBin)
                    && !matches!((self.locate)(location), Some(Destination::Native(ref again)) if again.same_handler(&target))
                    || !self.lease.valid()
                {
                    return Ok(DROPEFFECT_NONE);
                }
                let Some(effect) = incoming
                    .hover(target)
                    .finish_accepted(&data, point, keys, allowed)?
                else {
                    return Ok(DROPEFFECT_NONE);
                };
                placement_trace(format_args!(
                    "post-drop lease={} observer={}",
                    self.lease.valid(),
                    completion.is_some()
                ));
                if self.lease.valid()
                    && let Some(done) = completion
                {
                    done(DropReceipt {
                        asynchronous: data.cast().ok(),
                        object: data,
                        immediate: effect,
                        negotiated,
                        allowed,
                    });
                }
                Ok(effect)
            }
            Some(Destination::Placement) if self.lease.valid() => {
                incoming.hover = None;
                let effect = placement_effect(&mut incoming);
                if effect == DROPEFFECT_NONE {
                    return Ok(DROPEFFECT_NONE);
                }
                let items = incoming.item_format().read(&incoming.data)?;
                if self.lease.valid() && (self.place)(location, items)? {
                    // No file operation and no performed/paste receipt.
                    return Ok(effect);
                }
                Ok(DROPEFFECT_NONE)
            }
            _ => Ok(DROPEFFECT_NONE),
        }
    }
}

struct Processing<'a>(&'a Cell<bool>);

impl Drop for Processing<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let (effect, offered) = unsafe { reset_effect(effect)? };
        let Some(_processing) = self.begin() else {
            return Ok(());
        };
        let stale = self.incoming.take();
        drop(stale);
        if let Some(data) = data.as_ref() {
            placement_trace(format_args!("enter screen=({}, {})", point.x, point.y));
            self.track(
                Incoming::new(&self.lease, data, offered, keys),
                *point,
                keys,
                effect,
            );
        }
        Ok(())
    }

    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let (effect, _) = unsafe { reset_effect(effect)? };
        let Some(_processing) = self.begin() else {
            return Ok(());
        };
        let incoming = self.incoming.take();
        if let Some(incoming) = incoming {
            self.track(incoming, *point, keys, effect);
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if !self.processing.replace(true) {
            let _processing = Processing(&self.processing);
            let incoming = self.incoming.take();
            drop(incoming);
            if self.lease.valid() {
                (self.feedback)(None);
            }
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let (effect, offered) = unsafe { reset_effect(effect)? };
        let Some(_processing) = self.begin() else {
            return Ok(());
        };
        let incoming = self.incoming.take();
        if let Some(mut incoming) = incoming
            && let Some(data) = data.as_ref()
        {
            // Refuse substitution after receiving hover authorization.
            let same = same_object(&incoming.data, data);
            placement_trace(format_args!(
                "drop screen=({}, {}) same_object={same}",
                point.x, point.y
            ));
            if same && self.lease.valid() {
                incoming.offered = offered;
                *effect = feedback_result(self.finish(incoming, *point, keys));
            }
        }
        (self.feedback)(None);
        Ok(())
    }
}

fn screen(point: POINTL) -> POINT {
    POINT {
        x: point.x,
        y: point.y,
    }
}

fn same_object(left: &IDataObject, right: &IDataObject) -> bool {
    left.as_raw() == right.as_raw()
        || matches!((left.cast::<IUnknown>(), right.cast::<IUnknown>()),
            (Ok(left), Ok(right)) if left.as_raw() == right.as_raw())
}

unsafe fn reset_effect<'a>(
    effect: *mut DROPEFFECT,
) -> windows::core::Result<(&'a mut DROPEFFECT, DROPEFFECT)> {
    // Each COM callback receives a writable, live, exclusive effect pointer.
    let effect = unsafe { effect.as_mut() }.ok_or(E_POINTER)?;
    let offered = *effect & TRANSFER;
    *effect = DROPEFFECT_NONE;
    Ok((effect, offered))
}

fn placement_effect(incoming: &mut Incoming) -> DROPEFFECT {
    if incoming.offered.contains(DROPEFFECT_LINK)
        && incoming.item_format() != data::ItemFormat::None
    {
        DROPEFFECT_LINK
    } else {
        DROPEFFECT_NONE
    }
}

fn feedback_result(result: Result<DROPEFFECT>) -> DROPEFFECT {
    match result {
        Ok(effect) => effect,
        Err(error) => {
            eprintln!("Shell 拖放未完成：{error}");
            DROPEFFECT_NONE
        }
    }
}

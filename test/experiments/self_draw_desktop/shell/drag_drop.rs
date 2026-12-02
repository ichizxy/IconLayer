//! The app's OLE boundary. Callbacks and registrations belong to the UI STA.
//! The window owns policy/model changes; only a native directory target may
//! turn a drag into filesystem I/O.
mod data;
mod folder;
mod source;
mod source_witness;
#[cfg(test)]
mod tests;

pub(crate) use data::ShellItem;
pub(crate) use folder::FolderDrag;
pub(crate) use source::MoveIncomplete;
pub(crate) use source::{DisplayedSource, start_drag};
#[cfg(test)]
pub(crate) use source::{with_drag_driver_for_test, with_local_payload_for_test};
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
            SystemServices::{
                MK_CONTROL, MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
            },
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

pub(crate) fn resolve(path: &Path) -> Result<IShellItem> {
    super::item(path)
}

pub(crate) enum Destination {
    Reference,
    Folder(IShellItem),
}

#[derive(Clone, Copy)]
pub(crate) struct DropLocation {
    pub(crate) point: POINT,
    pub(crate) local: bool,
    keys: MODIFIERKEYS_FLAGS,
}

impl DropLocation {
    pub(crate) fn explicit_folder(self) -> bool {
        self.keys.0 & (MK_CONTROL | MK_SHIFT).0 != 0
    }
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
    /// belongs to a drag started by this exact registration. Keep callback
    /// borrows short: data providers and the native folder can dispatch window
    /// messages. Return an owned folder object, not a borrow into the UI.
    pub(crate) fn new(
        window: HWND,
        locate: impl Fn(DropLocation) -> Option<Destination> + 'static,
        reference: impl Fn(DropLocation, Vec<ShellItem>) -> Result<bool> + 'static,
        feedback: impl Fn(Option<DropFeedback>) + 'static,
    ) -> Result<Self> {
        let lease = Lease {
            window,
            token: Rc::new(0),
        };
        let target: IDropTarget = Target {
            lease: lease.clone(),
            locate: Box::new(locate),
            reference: Box::new(reference),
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
    offered: DROPEFFECT,
    buttons: MODIFIERKEYS_FLAGS,
    references: Option<data::ItemFormat>,
    folder: Option<(IShellItem, folder::NativeFolder)>,
}

impl Incoming {
    fn new(
        lease: &Lease,
        data: &IDataObject,
        offered: DROPEFFECT,
        keys: MODIFIERKEYS_FLAGS,
    ) -> Self {
        Self {
            data: data.clone(),
            local: source::is_local(lease, data),
            offered,
            buttons: keys & (MK_LBUTTON | MK_RBUTTON | MK_MBUTTON),
            references: None,
            folder: None,
        }
    }

    fn folder_allowance(&self, keys: MODIFIERKEYS_FLAGS) -> DROPEFFECT {
        if !self.local {
            // Explorer and other sources retain Shell defaults and the
            // full list of native choices, including a right-button drop.
            return self.offered;
        }
        let explicit = match (keys.contains(MK_CONTROL), keys.contains(MK_SHIFT)) {
            (true, true) => DROPEFFECT_LINK,
            (true, false) => DROPEFFECT_COPY,
            (false, true) => DROPEFFECT_MOVE,
            (false, false) => DROPEFFECT_NONE,
        };
        self.offered & explicit
    }
    fn folder(&mut self, lease: &Lease, item: IShellItem) -> Result<&mut folder::NativeFolder> {
        if self
            .folder
            .as_ref()
            .is_none_or(|(old, _)| old.as_raw() != item.as_raw())
        {
            self.folder = None; // DragLeave before any other target enters.
            self.folder = Some((
                item.clone(),
                folder::NativeFolder::new(lease.window, &item)?,
            ));
        }
        Ok(&mut self.folder.as_mut().unwrap().1)
    }

    fn references(&mut self) -> data::ItemFormat {
        *self
            .references
            .get_or_insert_with(|| data::ItemFormat::query(&self.data))
    }
}

type Locate = dyn Fn(DropLocation) -> Option<Destination>;
type Reference = dyn Fn(DropLocation, Vec<ShellItem>) -> Result<bool>;
type Feedback = dyn Fn(Option<DropFeedback>);

#[implement(IDropTarget)]
struct Target {
    lease: Lease,
    locate: Box<Locate>,
    reference: Box<Reference>,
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
            Some(Destination::Folder(item)) if self.lease.valid() => {
                let allowed = incoming.folder_allowance(keys);
                if allowed == DROPEFFECT_NONE {
                    incoming.folder = None;
                    return Ok(DROPEFFECT_NONE);
                }
                let data = incoming.data.clone();
                incoming
                    .folder(&self.lease, item)?
                    .update(&data, point, keys, allowed)
            }
            Some(Destination::Reference) if self.lease.valid() => {
                incoming.folder = None;
                Ok(reference_effect(incoming))
            }
            _ => {
                incoming.folder = None;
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
            keys,
        };
        let destination = (self.locate)(location);
        let physical = matches!(destination, Some(Destination::Folder(_)));
        let result = self.motion(&mut incoming, point, keys, destination);
        if result.is_err() {
            incoming.folder = None;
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
            keys,
        };
        match (self.locate)(location) {
            Some(Destination::Folder(item)) if self.lease.valid() => {
                // Recheck the final key state even if no DragOver was
                // delivered after Ctrl or Shift was released.
                let allowed = incoming.folder_allowance(keys);
                if allowed == DROPEFFECT_NONE {
                    return Ok(DROPEFFECT_NONE);
                }
                let data = incoming.data.clone();
                let pressed = keys | incoming.buttons;
                let folder = incoming.folder(&self.lease, item)?;
                // DragOver previews the final modifiers while the gesture is
                // still down. Shell may otherwise treat the synthetic hover
                // as a different mouse gesture and pop a drop-command menu.
                let negotiated = folder.update(&data, point, pressed, allowed)?;
                if negotiated == DROPEFFECT_NONE || !self.lease.valid() {
                    return Ok(DROPEFFECT_NONE);
                }
                // Only the native target communicates transfer receipts to
                // Explorer. Its immediate effect may intentionally be NONE
                // after an optimized move; do not substitute logical MOVE.
                folder.finish(&data, point, keys, allowed)
            }
            Some(Destination::Reference) if self.lease.valid() => {
                incoming.folder = None;
                let effect = reference_effect(&mut incoming);
                if effect == DROPEFFECT_NONE {
                    return Ok(DROPEFFECT_NONE);
                }
                let items = incoming.references().read(&incoming.data)?;
                if self.lease.valid() && (self.reference)(location, items)? {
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
        (self.feedback)(None);
        if let Some(mut incoming) = incoming
            && let Some(data) = data.as_ref()
            && self.lease.valid()
        {
            // Refuse substitution after receiving hover authorization.
            if !same_object(&incoming.data, data) {
                return Ok(());
            }
            incoming.offered = offered;
            if self.lease.valid() {
                *effect = feedback_result(self.finish(incoming, *point, keys));
            }
        }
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

fn reference_effect(incoming: &mut Incoming) -> DROPEFFECT {
    if incoming.offered.contains(DROPEFFECT_LINK) && incoming.references() != data::ItemFormat::None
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

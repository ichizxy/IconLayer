//! A single OLE registration per surface. The apartment owns the session,
//! not the model: no RefCell borrow survives a callback or a COM operation.
mod checks;
mod data;
mod files;
mod image;
mod source;
mod target;
pub(crate) mod trial;

use crate::{AppResult, model::Point, pixels::Image, shell, snapshot::Bound};
pub use checks::check;
pub(crate) use checks::{desktop_folder_round_trip, set_paths};
pub(crate) use data::clipboard_outbound;
pub(crate) use files::clipboard_files;
pub(crate) use source::physical_button;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    rc::{Rc, Weak},
};
pub(crate) use target::confirm_layout;
use windows::Win32::{Foundation::HWND, System::Ole::*, UI::WindowsAndMessaging::MSG};

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Reject,
    Layout,
    // None releases collected items back to the desktop. Pin the exact
    // insertion gap: a different tab or slot at release is a different hit.
    Shelf {
        revision: u64,
        target: Option<crate::model::board::Insertion>,
    },
    Shell(OsString),
    // The desktop root has no icon to re-hit. Never resolve it from a path alone.
    Root(crate::snapshot::Bound),
}

/// All points delivered to the host are physical client coordinates.
pub trait Host {
    /// Cheap liveness check for hover. Recheck the physical desktop and
    /// recovery lease at the last possible instant with can_commit.
    fn available(&self) -> bool;
    fn can_commit(&self) -> bool {
        self.available()
    }
    fn hit(&self, client: Point, internal: bool) -> Hit;
    fn edge_drop_origin(&self, _client: Point) -> Option<crate::model::board::Insertion> {
        None
    }
    fn feedback(&self, client: Option<Point>, internal: bool);
    fn commit(&self, client: Point, expected: &Hit, names: &[OsString]) -> bool;
    fn can_arrange(&self) -> bool {
        true
    }
    fn can_create(&self) -> bool {
        false
    }
    fn create(
        &self,
        _names: &[OsString],
        _pos: Point,
        _link: bool,
        _alive: &dyn Fn() -> bool,
    ) -> bool {
        false
    }
    fn can_recycle(&self, external: Option<&[Bound]>, permanent: bool) -> bool;
    fn confirm_recycle(&self, _external: &[Bound]) -> bool {
        false
    }
    fn recycle(
        &self,
        _names: &[OsString],
        _external: Option<&[Bound]>,
        _permanent: bool,
        _alive: &dyn Fn() -> bool,
    ) -> bool {
        false
    }
    fn shell_drop(&self, changed: bool);
    /// Bitmap and original grab point relative to its upper-left corner.
    fn drag_image(&self) -> Option<(Image, Point)>;
}

#[derive(Clone)]
pub struct Controller(Rc<Registration>);

struct Registration {
    hwnd: HWND,
    // Coordinates and OLE registration belong to the surface. Native Shell
    // dialogs must not disable its Explorer parent while resolving conflicts.
    dialog_owner: HWND,
    host: Weak<dyn Host>,
    target: IDropTarget,
    registered: Cell<bool>,
    blocked: bool,
    epoch: Cell<u64>,
    starting: Cell<bool>,
    rejected_until: Cell<Option<(MSG, bool)>>,
    source: RefCell<Option<Rc<source::Outgoing>>>,
    receiving: Cell<bool>,
    incoming: RefCell<Option<target::Incoming>>,
    layout: Cell<bool>,
}

impl Controller {
    pub fn new(hwnd: HWND, host: Rc<dyn Host>) -> AppResult<Self> {
        Self::with_owner(hwnd, host, hwnd)
    }

    pub(crate) fn with_owner(
        hwnd: HWND,
        host: Rc<dyn Host>,
        dialog_owner: HWND,
    ) -> AppResult<Self> {
        Self::build(hwnd, host, dialog_owner, false, true)
    }

    // With no target, OLE can search ancestors of a mounted child. Install
    // an inert sink there, not on standalone sample previews. An empty Weak
    // makes dispatch return NONE before inspecting even IDataObject identity.
    pub(crate) fn restricted(hwnd: HWND, host: Rc<dyn Host>, mounted: bool) -> AppResult<Self> {
        Self::build(hwnd, host, hwnd, true, mounted)
    }

    fn build(
        hwnd: HWND,
        host: Rc<dyn Host>,
        dialog_owner: HWND,
        blocked: bool,
        register: bool,
    ) -> AppResult<Self> {
        let state = Rc::new_cyclic(|weak| Registration {
            hwnd,
            dialog_owner,
            host: Rc::downgrade(&host),
            target: target::new(if blocked { Weak::new() } else { weak.clone() }),
            registered: Cell::new(false),
            blocked,
            epoch: Cell::new(0),
            starting: Cell::new(false),
            rejected_until: Cell::new(None),
            source: RefCell::default(),
            receiving: Cell::new(false),
            incoming: RefCell::default(),
            layout: Cell::new(false),
        });
        if register {
            unsafe { RegisterDragDrop(hwnd, &state.target) }.map_err(shell::error)?;
            state.registered.set(true);
        }
        Ok(Self(state))
    }

    pub fn active(&self) -> bool {
        let state = &self.0;
        state.starting.get() || state.receiving.get() || state.incoming.borrow().is_some()
    }

    pub fn cancel(&self) {
        self.0.cancel();
    }

    pub fn revoke(&self) {
        self.0.revoke();
    }
}

impl Registration {
    fn valid(&self, epoch: u64) -> bool {
        !self.blocked
            && self.registered.get()
            && self.epoch.get() == epoch
            && self.host.upgrade().is_some_and(|host| host.available())
    }

    fn can_commit(&self, epoch: u64) -> bool {
        self.host.upgrade().is_some_and(|host| host.can_commit()) && self.valid(epoch)
    }

    fn cancel(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        self.leave();
    }

    fn leave(&self) {
        self.layout.set(false);
        if !self.receiving.replace(true) {
            // Taking the hover ends the borrow before DragLeave/Release can
            // pump. Keep a nested DragEnter from re-attaching to this epoch.
            drop(self.incoming.take());
            self.receiving.set(false);
        }
    }

    fn revoke(&self) {
        self.rejected_until.set(None);
        // A mounted child's parent may be a live Shell target. Keep the
        // deny-only registration through cancellation, nested callbacks,
        // WM_DESTROY and recovery, until the child's own visible bit clears.
        if self.blocked && self.registered.get() {
            use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetWindowLongW, WS_VISIBLE};
            if unsafe { GetWindowLongW(self.hwnd, GWL_STYLE) } as u32 & WS_VISIBLE.0 != 0 {
                return;
            }
        }
        if self.registered.replace(false) {
            self.cancel();
            if let Err(e) = unsafe { RevokeDragDrop(self.hwnd) } {
                crate::window::record_teardown(Err(format!("RevokeDragDrop: {e}")));
            }
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.revoke();
    }
}

const EFFECTS: DROPEFFECT = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);

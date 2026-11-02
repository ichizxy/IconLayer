//! OLE resources are confined to the message thread; no raw interface crosses threads.
pub(super) mod clipboard;
mod data;
pub(super) mod folders;
mod items;
mod native_source;
mod source;
pub(super) use data::{file_data, supports_paths};
pub(super) use items::{item_data, read_items, supports_items};
pub(super) use source::{drag, drag_folder, source_data};
use std::{marker::PhantomData, rc::Rc};
use windows::{
    Win32::{Foundation::*, System::Ole::*, UI::WindowsAndMessaging::*},
    core::w,
};

pub(super) struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: one matching uninitialize on this same, non-Send UI thread.
        unsafe {
            OleInitialize(None)?;
        }
        Ok(Self(PhantomData))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            OleUninitialize();
        }
    }
}

const REGISTRATION: windows::core::PCWSTR = w!("DesktopOrganizer.OleRegistration.v1");
/// Called by our own window procedure even during an external parent destruction.
pub(super) fn window_destroying(window: HWND) {
    unsafe {
        if !GetPropW(window, REGISTRATION).0.is_null() {
            let _ = RevokeDragDrop(window);
            let _ = RemovePropW(window, REGISTRATION);
        }
    }
}
pub(super) struct Registration {
    window: HWND,
    token: Rc<u8>,
    // Keep the COM object alive through RevokeDragDrop; OLE also holds its own ref.
    pub target: IDropTarget,
    _thread: PhantomData<Rc<()>>,
}
impl Registration {
    pub fn lease(&self) -> RegistrationLease {
        RegistrationLease {
            window: self.window,
            token: self.token.clone(),
        }
    }
    pub fn new(
        window: HWND,
        make: impl FnOnce(RegistrationLease) -> IDropTarget,
    ) -> windows::core::Result<Self> {
        let token = Rc::new(0);
        let target = make(RegistrationLease {
            window,
            token: token.clone(),
        });
        unsafe {
            // A per-window token prevents revoking a different registration if HWND is reused.
            RegisterDragDrop(window, &target)?;
            if let Err(error) = SetPropW(
                window,
                REGISTRATION,
                Some(HANDLE((&*token as *const u8).cast_mut().cast())),
            ) {
                let _ = RevokeDragDrop(window);
                return Err(error);
            }
        }
        Ok(Self {
            window,
            token,
            target,
            _thread: PhantomData,
        })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            if GetPropW(self.window, REGISTRATION).0
                == (&*self.token as *const u8).cast_mut().cast()
            {
                let _ = RevokeDragDrop(self.window);
                let _ = RemovePropW(self.window, REGISTRATION);
            }
        }
    }
}
/// Keeps the identity allocation alive through a nested drag loop. A rebuilt
/// or recycled HWND cannot validate an old source's registration cookie.
#[derive(Clone)]
pub(super) struct RegistrationLease {
    window: HWND,
    token: Rc<u8>,
}
impl RegistrationLease {
    pub fn valid(&self) -> bool {
        unsafe {
            GetPropW(self.window, REGISTRATION).0 == (&*self.token as *const u8).cast_mut().cast()
        }
    }
}

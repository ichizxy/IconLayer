//! A dedicated thread forwards ordinary input; only approved hidden-desktop
//! context pairs are captured. Shell/visibility work never runs in the hook.
mod checks;
mod feature;
pub(super) use checks::real_desktop as probe_real;
pub(super) use checks::run as probe;
mod observer;
pub(super) use feature::Feature;
pub(super) mod restore_surface;
mod scope;
pub(super) use observer::{Gesture, Observer};
pub(super) use scope::validate;
pub(super) const GESTURE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 41;
pub(super) const READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 42;
pub(super) const RESTORE: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 43;
pub(super) const RETRY: usize = 41;

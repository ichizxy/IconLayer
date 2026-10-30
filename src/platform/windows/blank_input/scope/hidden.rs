//! Prepare approved wallpaper process identities off the UI/hook threads.
use super::*;
use std::collections::BTreeSet;
#[derive(Default)]
pub(in crate::platform::windows::blank_input) struct HiddenScope {
    native: [usize; 3],
    explorer: u32,
    wallpaper: BTreeSet<u32>,
}
impl HiddenScope {
    pub fn wallpaper_count(&self) -> usize {
        self.wallpaper.len()
    }
    pub fn prepare() -> Self {
        let Some(host) = super::super::super::desktop::find_host() else {
            return Self::default();
        };
        let mut candidates: Vec<usize> = Vec::new();
        unsafe {
            EnumWindows(Some(root), &mut candidates as *mut _ as isize);
        }
        let wallpaper = candidates
            .into_iter()
            .filter_map(|window| {
                if !wallpaper_process(window as HWND) {
                    return None;
                }
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(window as HWND, &mut pid);
                }
                (pid != 0).then_some(pid)
            })
            .collect();
        let mut explorer = 0;
        unsafe {
            GetWindowThreadProcessId(host.icons, &mut explorer);
        }
        Self {
            explorer,
            native: [
                host.parent as usize,
                host.icons as usize,
                unsafe { GetParent(host.icons) } as usize,
            ],
            wallpaper,
        }
    }
    pub fn approved(&self, leaf: usize) -> bool {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(leaf as HWND, &mut pid);
        }
        pid != 0
            && ((pid == self.explorer && self.native.contains(&leaf))
                || self.wallpaper.contains(&pid))
    }
}
unsafe extern "system" fn root(window: HWND, data: LPARAM) -> windows_sys::core::BOOL {
    // SAFETY: both enumeration callbacks are synchronous and only append to
    // the bounded Vec borrowed by prepare. They never retain foreign handles.
    unsafe {
        let mut name = [0u16; 16];
        let n = GetClassNameW(window, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
        if name[..n] == [87, 111, 114, 107, 101, 114, 87]
            || name[..n] == [80, 114, 111, 103, 109, 97, 110]
        {
            let mut pid = 0;
            let mut explorer = 0;
            GetWindowThreadProcessId(window, &mut pid);
            GetWindowThreadProcessId(GetShellWindow(), &mut explorer);
            if pid != 0 && pid == explorer {
                EnumChildWindows(window, Some(child), data);
            }
        }
        1
    }
}
unsafe extern "system" fn child(window: HWND, data: LPARAM) -> windows_sys::core::BOOL {
    let candidates = unsafe { &mut *(data as *mut Vec<usize>) };
    if candidates.len() >= 512 {
        return 0;
    }
    // Keep one representative per process; an individual wallpaper child can
    // be recreated while its process and Explorer desktop ownership stay valid.
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
    }
    if !candidates.iter().any(|w| {
        let mut prior = 0;
        unsafe {
            GetWindowThreadProcessId(*w as HWND, &mut prior);
        }
        prior == pid
    }) {
        candidates.push(window as usize);
    }
    1
}

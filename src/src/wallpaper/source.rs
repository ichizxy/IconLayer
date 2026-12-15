//! Metadata only. Never substitute the shell window, icon tree or a monitor.
//! Call on a PMv2 thread. Recheck before opening a session and accepting frames.
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_SUCCESS, FILETIME, GetLastError, HWND, RECT, SetLastError,
            WAIT_TIMEOUT,
        },
        System::Threading::*,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, PWSTR, w},
};

mod provider;
use provider::{Class, Provider};

#[derive(Debug, PartialEq)]
pub(crate) struct Source {
    shell: usize,
    shell_pid: u32,
    worker: usize,
    bounds: RECT,
    provider: Provider,
    players: Vec<Player>,
    tiles: Vec<Tile>,
}

#[derive(Debug, PartialEq)]
struct Player {
    pid: u32,
    started: FILETIME,
}

#[derive(Debug, PartialEq)]
struct Tile {
    window: usize,
    class: Class,
    pid: u32,
    bounds: RECT,
}

impl Source {
    #[cfg(test)]
    pub(crate) fn label(&self) -> &'static str {
        self.provider.label()
    }

    /// Host metadata only. Request content from the verified leaves in tiles().
    pub(crate) fn hwnd(&self) -> HWND {
        HWND(self.worker as _)
    }

    /// Player leaves in host Z-order, with physical virtual-screen coordinates.
    pub(super) fn tiles(&self) -> impl Iterator<Item = (HWND, RECT)> + '_ {
        self.tiles
            .iter()
            .map(|tile| (HWND(tile.window as _), tile.bounds))
    }

    pub(crate) fn bounds(&self) -> RECT {
        self.bounds
    }

    pub(crate) fn is_current(&self) -> bool {
        snapshot().as_ref() == Some(self)
    }
}

pub(crate) fn select() -> Option<Source> {
    let source = snapshot()?;
    source.is_current().then_some(source)
}

fn pid(window: HWND) -> Option<u32> {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    (id != 0 && id != std::process::id()).then_some(id)
}

fn bounds(window: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        GetWindowRect(window, &mut r).ok()?;
    }
    Some(r)
}

// Query only candidate players after checking the entire window tree. Never
// retain a path in the session. A zero timeout checks liveness without waiting.
fn inspect_player(id: u32) -> Option<(FILETIME, String)> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let mut start = FILETIME::default();
    unsafe {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let h = OpenProcess(access, false, id).ok()?;
        let valid = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_FORMAT(0),
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
            && GetProcessTimes(
                h,
                &mut start,
                &mut FILETIME::default(),
                &mut FILETIME::default(),
                &mut FILETIME::default(),
            )
            .is_ok()
            && WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        valid.then_some(())?;
        Some((start, String::from_utf16(&path[..len as usize]).ok()?))
    }
}

// Distinguish an empty list from a stale HWND; cap walks during shell churn.
fn find(parent: Option<HWND>, class: PCWSTR) -> Option<Vec<HWND>> {
    let mut windows = Vec::new();
    loop {
        unsafe {
            SetLastError(ERROR_SUCCESS);
            match FindWindowExW(parent, windows.last().copied(), class, None) {
                Ok(h) if windows.len() < 64 && !windows.contains(&h) => windows.push(h),
                Err(e) if e.code().0 == 0 => return Some(windows),
                _ => return None,
            }
        }
    }
}

// Require an exact partition even if a child was replaced between walks.
// Consume each class match once and preserve the complete walk's Z-order.
fn partition(children: &[HWND], mut known: Vec<(HWND, Class)>) -> Option<Vec<Class>> {
    if children.is_empty() || children.len() != known.len() {
        return None;
    }
    children
        .iter()
        .map(|child| {
            let i = known.iter().position(|(window, _)| window == child)?;
            Some(known.swap_remove(i).1)
        })
        .collect()
}

fn snapshot() -> Option<Source> {
    let shell = unsafe { GetShellWindow() };
    let shell_pid = pid(shell)?;
    let desktop = unsafe {
        if !AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
        .as_bool()
        {
            return None;
        }
        // Lively WinDesktopCore.SetupDesktopLayer: raised desktops attach
        // under Progman. Don't select a leftover classic host during a switch.
        SetLastError(ERROR_SUCCESS);
        let style = GetWindowLongW(shell, GWL_EXSTYLE) as u32;
        if (style == 0 && GetLastError() != ERROR_SUCCESS)
            || style & WS_EX_NOREDIRECTIONBITMAP.0 != 0
        {
            return None;
        }
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT {
            left,
            top,
            right: left.checked_add(GetSystemMetrics(SM_CXVIRTUALSCREEN))?,
            bottom: top.checked_add(GetSystemMetrics(SM_CYVIRTUALSCREEN))?,
        }
    };
    let mut source = None;
    for worker in find(None, w!("WorkerW"))? {
        if worker == shell
            || pid(worker) != Some(shell_pid)
            || !find(Some(worker), w!("SHELLDLL_DefView"))?.is_empty()
        {
            continue;
        }
        let mut known = Vec::new();
        for (name, class) in provider::classes() {
            known.extend(find(Some(worker), name)?.into_iter().map(|h| (h, class)));
        }
        if known.is_empty() {
            continue;
        }
        if source.is_some()
            || unsafe { GetAncestor(worker, GA_ROOT) } != worker
            || bounds(worker)? != desktop
        {
            return None;
        }
        let children = find(Some(worker), PCWSTR::null())?;
        let classes = partition(&children, known)?;
        let mut tiles = Vec::new();
        for (child, class) in children.into_iter().zip(classes) {
            let pid = pid(child)?;
            if pid == shell_pid
                || unsafe { GetAncestor(child, GA_PARENT) } != worker
                || !find(Some(child), PCWSTR::null())?.is_empty()
            {
                return None;
            }
            tiles.push(Tile {
                window: child.0 as usize,
                class,
                pid,
                bounds: bounds(child)?,
            });
        }
        if !tiled(desktop, &tiles) {
            return None;
        }
        let (provider, players) = provider::identify(&tiles, inspect_player)?;
        source = Some(Source {
            shell: shell.0 as usize,
            shell_pid,
            worker: worker.0 as usize,
            bounds: desktop,
            provider,
            players,
            tiles,
        });
    }
    source
}

// A gap, overlap, or even one out-of-bounds edge invalidates the whole host.
fn tiled(desktop: RECT, tiles: &[Tile]) -> bool {
    fn area(r: RECT) -> Option<u64> {
        let w = r.right.checked_sub(r.left)?;
        let h = r.bottom.checked_sub(r.top)?;
        (w > 0 && h > 0).then(|| w as u64 * h as u64)
    }
    let Some(mut remaining) = area(desktop) else {
        return false;
    };
    for (i, tile) in tiles.iter().enumerate() {
        let r = tile.bounds;
        if r.left < desktop.left
            || r.top < desktop.top
            || r.right > desktop.right
            || r.bottom > desktop.bottom
            || tiles[..i].iter().any(|prior| {
                let p = prior.bounds;
                r.left < p.right && r.right > p.left && r.top < p.bottom && r.bottom > p.top
            })
        {
            return false;
        }
        let Some(rest) = area(r).and_then(|a| remaining.checked_sub(a)) else {
            return false;
        };
        remaining = rest;
    }
    remaining == 0
}

#[cfg(test)]
mod tests;

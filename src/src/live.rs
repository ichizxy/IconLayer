//! Only explicit takeover and read-only desktop review enumerate Shell items.
//! Timed trials still use their independently sealed, generated samples.
//! The guard and the off-screen fixtures never enumerate personal files.
#[cfg(test)]
mod expansion;
mod guard;
mod probe;
pub(crate) mod trial;

use crate::{
    AppResult, Item,
    model::Rect,
    snapshot::{self, Entry, Visibility},
};
use guard::{Signals, child, ended};
use std::{
    cell::OnceCell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    process::{Child, id},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::MapWindowPoints,
        System::{
            Com::CoTaskMemFree,
            SystemServices::{SFGAO_FILESYSTEM, SFGAO_HIDDEN, SFGAO_SYSTEM},
        },
        UI::{Input::KeyboardAndMouse::IsWindowEnabled, Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

pub use guard::{activate_existing, restore, watch};
pub(crate) use probe::capacity_host;
pub use probe::{check_recovery, modal_host};

fn error(e: windows::core::Error) -> String {
    e.to_string()
}

/// COM is initialized on the UI thread. Ask the desktop namespace for both
/// filesystem and virtual icons; don't traverse the user's Desktop directory.
pub fn desktop_items(settings: Visibility) -> AppResult<Vec<Entry>> {
    fn name(item: &IShellItem, kind: SIGDN) -> AppResult<OsString> {
        unsafe {
            let text = item.GetDisplayName(kind).map_err(error)?;
            let value = OsString::from_wide(text.as_wide());
            CoTaskMemFree(Some(text.0.cast()));
            Ok(value)
        }
    }
    let mut items = Vec::new();
    unsafe {
        let folder = SHGetDesktopFolder().map_err(error)?;
        let mut list = None;
        let mut flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32;
        if settings.hidden {
            flags |= SHCONTF_INCLUDEHIDDEN.0 as u32;
        }
        if settings.protected {
            flags |= SHCONTF_INCLUDESUPERHIDDEN.0 as u32;
        }
        folder
            .EnumObjects(HWND::default(), flags, &mut list)
            .ok()
            .map_err(error)?;
        if let Some(list) = list {
            loop {
                let mut pidl = [std::ptr::null_mut()];
                let result = list.Next(&mut pidl, None);
                if result == S_FALSE {
                    break;
                }
                result.ok().map_err(error)?;
                let item = SHCreateItemWithParent(None, &folder, pidl[0]);
                CoTaskMemFree(Some(pidl[0].cast()));
                let item: IShellItem = item.map_err(error)?;
                let flags = item
                    .GetAttributes(SFGAO_HIDDEN | SFGAO_SYSTEM | SFGAO_FILESYSTEM)
                    .map_err(error)?;
                if (!settings.hidden && flags.contains(SFGAO_HIDDEN))
                    || (!settings.protected && flags.contains(SFGAO_HIDDEN | SFGAO_SYSTEM))
                {
                    continue;
                }
                let (source, version) = if flags.contains(SFGAO_FILESYSTEM) {
                    let Ok(path) = name(&item, SIGDN_FILESYSPATH) else {
                        continue;
                    };
                    // Physical rows come from the independently verified
                    // roots. Do not ask a cloud provider to materialize one.
                    let Some(version) = snapshot::stamp(&path).filter(|v| v.local()) else {
                        continue;
                    };
                    (path, Some(version))
                } else {
                    (name(&item, SIGDN_DESKTOPABSOLUTEPARSING)?, None)
                };
                let parsing = name(&item, SIGDN_DESKTOPABSOLUTEPARSING)?;
                items.push(Entry {
                    item: Item {
                        name: name(&item, SIGDN_NORMALDISPLAY)?
                            .to_string_lossy()
                            .into_owned(),
                        source,
                    },
                    parsing,
                    version,
                });
            }
        }
    }
    Ok(items)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Desktop,
    // The PID refers to the process owning the fixture, not the layer.
    Probe(u32),
    // Private recovery worker: same synthetic host classes, actual surface.
    Mounted(u32),
}

impl Scope {
    fn tag(self) -> PCWSTR {
        match self {
            Self::Desktop => w!("RustIconLayer.Managed.v3"),
            Self::Probe(_) | Self::Mounted(_) => w!("RustIconLayer.Probe.Managed.v3"),
        }
    }
    fn old_tag(self) -> PCWSTR {
        match self {
            Self::Desktop => w!("RustIconLayer.Managed.v1"),
            Self::Probe(_) | Self::Mounted(_) => w!("RustIconLayer.Probe.Managed.v1"),
        }
    }
    fn cutover(self) -> PCWSTR {
        match self {
            Self::Desktop => w!("RustIconLayer.Cutover.v3"),
            Self::Probe(_) | Self::Mounted(_) => w!("RustIconLayer.Probe.Cutover.v3"),
        }
    }
    fn layer(self) -> PCWSTR {
        match self {
            Self::Desktop | Self::Mounted(_) => crate::LAYER_CLASS,
            Self::Probe(_) => probe::LAYER,
        }
    }
    fn native(self) -> PCWSTR {
        match self {
            Self::Desktop => w!("SysListView32"),
            Self::Probe(_) | Self::Mounted(_) => probe::LIST,
        }
    }
    fn view(self) -> PCWSTR {
        match self {
            Self::Desktop => w!("SHELLDLL_DefView"),
            Self::Probe(_) | Self::Mounted(_) => probe::VIEW,
        }
    }
}

fn pid(window: HWND) -> u32 {
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
    }
    process
}

fn is_class(window: HWND, class: PCWSTR) -> bool {
    let mut buffer = [0u16; 128];
    unsafe {
        let count = GetClassNameW(window, &mut buffer);
        count > 0 && &buffer[..count as usize] == class.as_wide()
    }
}

fn visible(window: HWND) -> bool {
    // Test this window's own state, not inherited visibility. A hidden fixture
    // root exercises the very same child-window transitions without ever flashing.
    unsafe { GetWindowLongW(window, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}

fn marker(window: HWND, scope: Scope) -> usize {
    unsafe { GetPropW(window, scope.tag()).0 as usize }
}

fn tag(window: HWND, scope: Scope) -> AppResult<()> {
    if marker(window, scope) != 0 {
        return Err("窗口已由其他会话标记".into());
    }
    unsafe { SetPropW(window, scope.tag(), Some(HANDLE(id() as _))).map_err(error) }
}

fn find_child(parent: HWND, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(Some(parent), None, class, None).ok() }
}

// A child can have a full-sized rect and WS_VISIBLE while almost entirely
// clipped by an ancestor. Intersect client rects in physical pixels. This
// runs on drag/input gates too; don't resolve display paths or allocate a
// full Layout just to check the work areas.
fn covers_work(windows: impl IntoIterator<Item = HWND>) -> bool {
    use windows::Win32::Graphics::Gdi::*;
    struct Coverage {
        rect: RECT,
        seen: bool,
    }
    unsafe extern "system" fn check(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        param: LPARAM,
    ) -> windows::core::BOOL {
        let coverage = unsafe { &mut *(param.0 as *mut Coverage) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            return false.into();
        }
        coverage.seen = true;
        let r = coverage.rect;
        let work = info.rcWork;
        (r.left <= work.left
            && r.top <= work.top
            && r.right >= work.right
            && r.bottom >= work.bottom)
            .into()
    }
    let mut coverage = Coverage {
        rect: RECT {
            left: i32::MIN,
            top: i32::MIN,
            right: i32::MAX,
            bottom: i32::MAX,
        },
        seen: false,
    };
    for hwnd in windows {
        let mut rect = RECT::default();
        if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
            return false;
        }
        let mut points = [
            POINT::default(),
            POINT {
                x: rect.right,
                y: rect.bottom,
            },
        ];
        unsafe {
            SetLastError(ERROR_SUCCESS);
            if MapWindowPoints(Some(hwnd), None, &mut points) == 0
                && GetLastError() != ERROR_SUCCESS
            {
                return false;
            }
        }
        let r = &mut coverage.rect;
        r.left = r.left.max(points[0].x);
        r.top = r.top.max(points[0].y);
        r.right = r.right.min(points[1].x);
        r.bottom = r.bottom.min(points[1].y);
    }
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(check),
            LPARAM((&raw mut coverage) as isize),
        )
    }
    .as_bool()
        && coverage.seen
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Host {
    scope: Scope,
    process: u32,
    root: HWND,
    view: HWND,
    native: HWND,
}

impl Host {
    fn find(scope: Scope) -> AppResult<Self> {
        let (process, classes) = match scope {
            Scope::Desktop => (
                pid(unsafe { GetShellWindow() }),
                &[w!("Progman"), w!("WorkerW")][..],
            ),
            Scope::Probe(p) | Scope::Mounted(p) => (p, &[probe::ROOT][..]),
        };
        if process == 0 {
            return Err("图标宿主进程不可用".into());
        }
        for &class in classes {
            let mut prev = None;
            while let Ok(root) = unsafe { FindWindowExW(None, prev, class, None) } {
                prev = Some(root);
                if pid(root) != process {
                    continue;
                }
                let Some(view) = find_child(root, scope.view()) else {
                    continue;
                };
                let Some(native) = find_child(view, scope.native()) else {
                    continue;
                };
                let host = Self {
                    scope,
                    process,
                    root,
                    view,
                    native,
                };
                if host.valid() {
                    return Ok(host);
                }
            }
        }
        Err("未找到匹配的图标宿主，未接管".into())
    }

    fn valid(self) -> bool {
        let owner = match self.scope {
            Scope::Desktop => {
                pid(unsafe { GetShellWindow() }) == self.process
                    && (is_class(self.root, w!("Progman")) || is_class(self.root, w!("WorkerW")))
            }
            Scope::Probe(p) | Scope::Mounted(p) => {
                self.process == p && is_class(self.root, probe::ROOT)
            }
        };
        owner
            && pid(self.root) == self.process
            && pid(self.view) == self.process
            && pid(self.native) == self.process
            && find_child(self.root, self.scope.view()) == Some(self.view)
            && find_child(self.view, self.scope.native()) == Some(self.native)
    }

    // The test root deliberately stays off screen. Its view and list must
    // still have their own visible bits, and the whole chain must be enabled.
    fn available(self) -> bool {
        self.available_with(None)
    }

    fn available_with(self, layer: Option<HWND>) -> bool {
        self.valid()
            && [self.root, self.view, self.native]
                .into_iter()
                .chain(layer)
                .all(|w| unsafe { IsWindowEnabled(w) }.as_bool())
            && match self.scope {
                Scope::Desktop | Scope::Mounted(_) => {
                    unsafe { IsWindowVisible(self.view) }.as_bool()
                        && !unsafe { IsIconic(self.root) }.as_bool()
                        && covers_work([self.root, self.view, self.native].into_iter().chain(layer))
                }
                Scope::Probe(_) => !visible(self.root) && visible(self.view),
            }
    }

    fn clean(self) -> bool {
        self.layers_idle(false)
    }

    fn confirmed(self) -> bool {
        self.unclaimed() && self.layers_idle(true)
    }

    fn layers_idle(self, retired: bool) -> bool {
        if !self.available() || !visible(self.native) {
            return false;
        }
        let mut previous = None;
        while let Ok(child) =
            unsafe { FindWindowExW(Some(self.view), previous, self.scope.layer(), None) }
        {
            if visible(child)
                || (retired && (marker(child, self.scope) != 0 || !Binding::input_released(child)))
            {
                return false;
            }
            previous = Some(child);
        }
        self.valid()
            && match self.scope {
                Scope::Desktop | Scope::Mounted(_) => {
                    unsafe { IsWindowVisible(self.native) }.as_bool()
                }
                Scope::Probe(_) => visible(self.native),
            }
    }

    fn cutover_mark(self) -> HANDLE {
        unsafe { GetPropW(self.native, self.scope.cutover()) }
    }

    // GetPropW uses NULL alone for absence. INVALID_HANDLE_VALUE is
    // unexpected property data, not permission to overwrite a claim.
    fn has_cutover(self) -> bool {
        !self.cutover_mark().0.is_null()
    }

    fn has_legacy_claim(self) -> bool {
        unsafe { !GetPropW(self.native, self.scope.old_tag()).0.is_null() }
    }

    fn image_owner(self) -> Option<u32> {
        let key = guard::owner_key(self.native).ok()?;
        u32::try_from(unsafe { GetPropW(self.native, &key) }.0 as usize).ok()
    }

    fn unclaimed(self) -> bool {
        marker(self.native, self.scope) == 0
            && !self.has_cutover()
            && self.image_owner() == Some(0)
            && !self.has_legacy_claim()
    }
}

#[derive(Clone, Copy)]
struct Binding {
    host: Host,
    layer: HWND,
    owner: u32,
}

impl Binding {
    // A replacement HWND (even under the same parent/PID) has no tag. Never
    // discover a new candidate during recovery or change an unrelated window.
    fn managed_native(self) -> bool {
        let h = self.host;
        pid(h.native) == h.process
            && is_class(h.native, h.scope.native())
            && marker(h.native, h.scope) == self.owner as usize
            && !h.has_legacy_claim()
    }

    // A reservation is not permission to reveal the list. Only arm the
    // rollback after the mounted frame, guard and initial visibility checks.
    // Bind it to the exact HWND; a stale PID on a replacement isn't enough.
    fn arm(self) -> AppResult<()> {
        let h = self.host;
        if !self.managed_native()
            || !h.clean()
            || h.has_cutover()
            || h.has_legacy_claim()
            || h.image_owner() != Some(0)
        {
            return Err("原图标层已变化，取消切换".into());
        }
        unsafe {
            let key = guard::owner_key(h.native)?;
            SetPropW(h.native, &key, Some(HANDLE(self.owner as _))).map_err(error)?;
            probe::interrupt("probe-crash-seal");
            if let Err(e) = SetPropW(h.native, h.scope.cutover(), Some(HANDLE(h.native.0))) {
                if self.sealed() {
                    let _ = RemovePropW(h.native, &key);
                }
                return Err(error(e));
            }
        }
        if !self.armed() {
            return Err("无法确认原图标层恢复标记，取消切换".into());
        }
        Ok(())
    }

    fn armed(self) -> bool {
        self.host.cutover_mark().0 == self.host.native.0 && self.sealed()
    }

    fn sealed(self) -> bool {
        self.host.image_owner() == Some(self.owner) && self.managed_native()
    }

    fn managed_layer(self) -> bool {
        let scope = self.host.scope;
        pid(self.layer) == self.owner
            && is_class(self.layer, scope.layer())
            && marker(self.layer, scope) == self.owner as usize
    }

    fn intact(self) -> bool {
        self.host.available_with(Some(self.layer))
            && self.managed_layer()
            && unsafe { GetParent(self.layer).ok() == Some(self.host.view) }
    }

    // Only the previously submitted surface can lag a growing desktop.
    // Explorer must already cover all *new* work areas. The child may have
    // moved with its parent when a monitor appeared on the left or above.
    // This is solely a repaint permission, never an input/operation gate.
    fn old_frame(self, old: Rect, now: Rect) -> bool {
        let mut client = RECT::default();
        !matches!(self.host.scope, Scope::Probe(_))
            && old.right > old.left
            && old.bottom > old.top
            && now.right > now.left
            && now.bottom > now.top
            && (now.left < old.left
                || now.top < old.top
                || now.right > old.right
                || now.bottom > old.bottom)
            && self.host.available()
            && self.armed()
            && !visible(self.host.native)
            && self.managed_layer()
            && unsafe {
                GetParent(self.layer).ok() == Some(self.host.view)
                    && IsWindowEnabled(self.layer).as_bool()
                    && IsWindowVisible(self.layer).as_bool()
                    && GetClientRect(self.layer, &mut client).is_ok()
            }
            && client.right == old.right - old.left
            && client.bottom == old.bottom - old.top
    }

    fn quiet(self) -> bool {
        self.host.clean()
            && (self.layer.is_invalid()
                || !unsafe { IsWindow(Some(self.layer)) }.as_bool()
                || (pid(self.layer) == self.owner
                    && is_class(self.layer, self.host.scope.layer())
                    && !visible(self.layer)
                    && Self::input_released(self.layer)))
    }

    // GetCapture only sees the calling thread. The guard also checks the
    // owner thread, without releasing anyone else's capture or cancelling
    // an unrelated menu on a shared input queue.
    fn input_released(layer: HWND) -> bool {
        let mut gui = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let tid = unsafe { GetWindowThreadProcessId(layer, None) };
        tid != 0
            && unsafe { GetGUIThreadInfo(tid, &mut gui) }.is_ok()
            && [gui.hwndCapture, gui.hwndMenuOwner]
                .into_iter()
                .all(|owner| owner != layer && !unsafe { IsChild(layer, owner) }.as_bool())
    }
    fn finished(self) -> bool {
        self.quiet() && !self.managed_layer() && self.host.confirmed()
    }

    // Resume cleanup at any boundary. A live owner/guard already knows
    // the original binding and may retire its bare reservation. A manual
    // orphan request must first verify the independent image+HWND seal.
    fn retire(self) {
        let h = self.host;
        unsafe {
            if self.armed() && visible(h.native) {
                let _ = RemovePropW(h.native, h.scope.cutover());
                probe::interrupt("probe-crash-clear");
            }
            if !h.has_cutover()
                && visible(h.native)
                && let Ok(key) = guard::owner_key(h.native)
                && self.sealed()
            {
                let _ = RemovePropW(h.native, &key);
                probe::interrupt("probe-crash-unseal");
            }
            if !h.has_cutover() && h.image_owner() == Some(0) && self.managed_native() {
                let _ = RemovePropW(h.native, h.scope.tag());
                probe::interrupt("probe-crash-retired");
            }
            if self.managed_layer()
                && !visible(self.layer)
                && Self::input_released(self.layer)
                && !h.has_legacy_claim()
            {
                let _ = RemovePropW(self.layer, h.scope.tag());
            }
        }
    }
}

/// The backing rectangle always uses virtual screen coordinates, but
/// UpdateLayeredWindow interprets its destination relative to a child's parent.
pub fn layer_destination(layer: HWND, mut point: POINT) -> AppResult<POINT> {
    unsafe {
        if GetWindowLongW(layer, GWL_STYLE) as u32 & WS_CHILD.0 != 0 {
            let parent = GetParent(layer).map_err(error)?;
            SetLastError(ERROR_SUCCESS);
            if MapWindowPoints(None, Some(parent), std::slice::from_mut(&mut point)) == 0
                && GetLastError() != ERROR_SUCCESS
            {
                return Err(error(windows::core::Error::from_thread()));
            }
        }
    }
    Ok(point)
}

// Only change the styles and parent of the hidden window we created.
fn mount(host: Host, layer: HWND) -> AppResult<()> {
    if pid(layer) != id() || !is_class(layer, host.scope.layer()) || visible(layer) {
        return Err("自绘图层须为本进程创建的隐藏窗口".into());
    }
    unsafe {
        let style = GetWindowLongW(layer, GWL_STYLE) as u32;
        let ex = GetWindowLongW(layer, GWL_EXSTYLE) as u32;
        if style & WS_POPUP.0 == 0 || ex & WS_EX_LAYERED.0 == 0 {
            return Err("自绘图层窗口样式不匹配".into());
        }
        let mut rect = RECT::default();
        GetWindowRect(layer, &mut rect).map_err(error)?;
        // Do not carry a popup's redirected bitmap into Explorer. Allocate
        // the layered surface in the child hierarchy and submit it there,
        // while both the window and the cutover are still hidden.
        SetWindowLongW(layer, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
        if GetWindowLongW(layer, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 != 0 {
            return Err("无法释放顶层窗口的分层表面".into());
        }
        SetWindowLongW(layer, GWL_STYLE, (style & !WS_POPUP.0 | WS_CHILD.0) as i32);
        // A formerly top-level window may return NULL as its previous parent.
        let _ = SetParent(layer, Some(host.view));
        SetWindowLongW(layer, GWL_EXSTYLE, ex as i32);
        if GetParent(layer).ok() != Some(host.view)
            || GetWindowLongW(layer, GWL_STYLE) as u32 & WS_CHILD.0 == 0
            || GetWindowLongW(layer, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 == 0
        {
            return Err("系统不支持在图标宿主中挂靠分层窗口".into());
        }
        let point = layer_destination(
            layer,
            POINT {
                x: rect.left,
                y: rect.top,
            },
        )?;
        SetWindowPos(
            layer,
            Some(HWND_TOP),
            point.x,
            point.y,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .map_err(error)?;
    }
    Ok(())
}

pub struct Session {
    binding: Binding,
    signals: Signals,
    guard: Option<Child>,
    shutdown: OnceCell<AppResult<()>>,
}

impl Session {
    pub fn attach(window: &crate::window::Window) -> AppResult<Self> {
        if crate::check::isolated() {
            return Err("隔离会话不能接管真实桌面".into());
        }
        Self::attach_in(Scope::Desktop, window)
    }

    fn attach_in(scope: Scope, window: &crate::window::Window) -> AppResult<Self> {
        Self::start_bound(
            scope,
            window.hwnd,
            reveal,
            window.trial.as_ref(),
            |session| window.prepare_mounted_frame(session.binding.host.view),
        )
    }

    fn start(
        scope: Scope,
        layer: HWND,
        show: impl FnOnce(HWND) -> AppResult<()>,
    ) -> AppResult<Self> {
        Self::start_with(scope, layer, show, |_| Ok(()))
    }

    fn start_with(
        scope: Scope,
        layer: HWND,
        show: impl FnOnce(HWND) -> AppResult<()>,
        before_hide: impl FnOnce(&Session) -> AppResult<()>,
    ) -> AppResult<Self> {
        Self::start_bound(scope, layer, show, None, before_hide)
    }

    fn start_bound(
        scope: Scope,
        layer: HWND,
        show: impl FnOnce(HWND) -> AppResult<()>,
        trial: Option<&trial::Permit>,
        before_hide: impl FnOnce(&Session) -> AppResult<()>,
    ) -> AppResult<Self> {
        let signals = Signals::create(scope)?;
        let host = Host::find(scope)?;
        if let Some(permit) = trial {
            permit.check_host(host)?;
        }
        if !host.confirmed() {
            return Err("原图标层已隐藏或被占用，未接管".into());
        }
        mount(host, layer)?;
        tag(layer, scope)?;
        // Every error from this point reports both startup and rollback.
        let binding = Binding {
            host,
            owner: id(),
            layer,
        };
        let mut session = Self {
            binding,
            signals,
            guard: None,
            shutdown: OnceCell::new(),
        };
        let cutover = || -> AppResult<()> {
            if let Some(permit) = trial {
                permit.mark(layer)?;
            }
            let guard = child()?
                .arg("guard")
                .arg(scope.name())
                .arg(id().to_string())
                .spawn()
                .map_err(|e| format!("启动恢复进程失败: {e}"))?;
            session.guard = Some(guard);
            session
                .signals
                .wait_ready(session.guard.as_ref().unwrap())?;
            if !binding.intact() || !host.clean() || session.stopping() {
                return Err("切换前宿主已变化或已请求恢复".into());
            }
            tag(host.native, scope)?;
            if !binding.intact() || !binding.managed_native() || !visible(host.native) {
                return Err("宿主已被替换，取消切换".into());
            }
            if session.stopping() {
                return Err("切换前已请求恢复".into());
            }
            before_hide(&session)?;
            if let Some(permit) = trial {
                permit.authorize(layer, session.guard.as_ref())?;
            }
            if session.stopping() || !binding.intact() || visible(layer) {
                return Err("挂靠后会话失效，未接管".into());
            }
            binding.arm()?;
            unsafe {
                let _ = ShowWindow(host.native, SW_HIDE);
            }
            if visible(host.native) || !binding.armed() || session.stopping() {
                return Err("原图标层切换失败，已请求恢复".into());
            }
            if let Some(permit) = trial {
                permit.after_hide();
            }
            show(layer)?;
            session.check()?;
            // A request can land between the final stop check and ShowWindow.
            // No startup path can hide the list or reveal the layer now.
            session.signals.settled.signal()
        };
        if let Err(reason) = cutover() {
            return Err(match session.shutdown() {
                Ok(()) => reason,
                Err(e) => format!("未能确认原图标层恢复：{e}。{reason}"),
            });
        }
        Ok(session)
    }

    fn stopping(&self) -> bool {
        self.signals.stop.set() || self.guard.as_ref().is_none_or(ended)
    }

    pub(crate) fn can_reframe(&self, old: Rect, now: Rect) -> bool {
        self.check().is_ok() || (!self.stopping() && self.binding.old_frame(old, now))
    }

    pub fn check(&self) -> AppResult<()> {
        let b = self.binding;
        if self.stopping()
            || !b.intact()
            || !b.armed()
            || visible(b.host.native)
            || !visible(b.layer)
            || (!matches!(b.host.scope, Scope::Probe(_))
                && !unsafe { IsWindowVisible(b.layer) }.as_bool())
        {
            return Err("已请求恢复，或宿主/恢复进程发生变化".into());
        }
        Ok(())
    }

    // A deliberate request ends the owner's message loop normally. All
    // operation gates still call check() and immediately refuse new work.
    pub fn exit_requested(&self) -> AppResult<bool> {
        let Err(fault) = self.check() else {
            return Ok(false);
        };
        if self.signals.requested.set()
            && self.signals.stop.set()
            && !self.signals.failed.set()
            && self.binding.host.available()
            && (self.signals.done.set() || self.guard.as_ref().is_some_and(|g| !ended(g)))
        {
            return Ok(true);
        }
        Err(fault)
    }

    pub fn shutdown(&self) -> AppResult<()> {
        self.shutdown
            .get_or_init(|| {
                let b = self.binding;
                unsafe {
                    if b.managed_layer() {
                        let _ = ShowWindow(b.layer, SW_HIDE);
                    }
                    if b.armed() && !visible(b.host.native) {
                        let _ = ShowWindow(b.host.native, SW_SHOWNOACTIVATE);
                    }
                }
                b.retire();
                let ok = b.finished() && !self.signals.failed.set();
                let result = if ok {
                    self.signals.done.signal()
                } else {
                    self.signals.failed.signal()
                };
                let _ = self.signals.stop.signal();
                // Also releases a guard waiting for an aborted startup.
                self.signals.settled.signal()?;
                if let Some(child) = &self.guard {
                    guard::wait_exit(child)?;
                }
                result?;
                if !ok || !b.finished() {
                    return Err("未能确认原图标宿主可见且自绘层已退出".into());
                }
                Ok(())
            })
            .clone()
    }
}

fn reveal(layer: HWND) -> AppResult<()> {
    unsafe {
        let _ = ShowWindow(layer, SW_SHOWNOACTIVATE);
    }
    if !visible(layer) {
        return Err("自绘层显示失败".into());
    }
    Ok(())
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod shellcost;

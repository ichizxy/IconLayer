//! Named events provide a single-session lock and an out-of-process restore
//! request. The guard receives no HWND; it must rediscover an already marked
//! layer belonging to the very same executable before it can signal readiness.
use super::*;
use std::{
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    thread::sleep,
    time::Duration,
};
use windows::{
    Win32::System::Threading::*,
    core::{HSTRING, PWSTR},
};

const TIMEOUT: u32 = 5_000;
const UNKNOWN_LEASE: &str =
    "无法确认接管标记归属，未更改窗口。请用原安装的 IconLayer.exe --restore 恢复。";

struct Image {
    identity: String,
}

fn image() -> AppResult<&'static Image> {
    static IMAGE: std::sync::OnceLock<AppResult<Image>> = std::sync::OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let exe = std::env::current_exe().map_err(|_| "无法定位恢复程序")?;
            let identity = snapshot::stamp(exe.as_os_str())
                .filter(|stamp| stamp.local() && !stamp.is_directory())
                .ok_or("无法核实恢复程序的文件身份")?
                .recovery_identity();
            Ok(Image { identity })
        })
        .as_ref()
        .map_err(Clone::clone)
}

// The image/owner seal remains specific to the original window even
// between writing (or clearing) it and the separate permission to show.
pub(super) fn owner_key(native: HWND) -> AppResult<HSTRING> {
    Ok(HSTRING::from(format!(
        "RustIconLayer.Owner.v3.{}.{:x}",
        image()?.identity,
        native.0 as usize
    )))
}

impl Scope {
    pub(super) fn name(self) -> String {
        match self {
            Scope::Desktop => "desktop".into(),
            Scope::Probe(p) => format!("probe-{p}"),
            Scope::Mounted(p) => format!("mounted-{p}"),
        }
    }
}

pub(super) struct Kernel(HANDLE);

impl Drop for Kernel {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

impl Kernel {
    pub(super) fn event(scope: Scope, key: &str, create: bool) -> AppResult<Self> {
        // Hold the v1 lock for mutual exclusion, but never wait on or signal
        // it. Every command and acknowledgement uses the executable identity.
        let name = HSTRING::from(if key == "interlock" {
            format!("Local\\RustIconLayer.v1.{}.restore", scope.name())
        } else {
            format!(
                "Local\\RustIconLayer.v3.{}.{}.{key}",
                scope.name(),
                image()?.identity
            )
        });
        unsafe {
            if create {
                SetLastError(ERROR_SUCCESS);
                let event = Self(CreateEventW(None, true, false, &name).map_err(error)?);
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    return Err("已有接管会话或正在恢复".into());
                }
                Ok(event)
            } else {
                OpenEventW(EVENT_ALL_ACCESS, false, &name)
                    .map(Self)
                    .map_err(error)
            }
        }
    }

    pub(super) fn idle(scope: Scope) -> bool {
        let name = HSTRING::from(format!("Local\\RustIconLayer.v1.{}.restore", scope.name()));
        unsafe {
            match OpenEventW(EVENT_ALL_ACCESS, false, &name) {
                Ok(handle) => {
                    let _ = CloseHandle(handle);
                    false
                }
                Err(e) => e.code() == ERROR_FILE_NOT_FOUND.to_hresult(),
            }
        }
    }

    pub(super) fn sibling(process: u32) -> AppResult<Self> {
        unsafe {
            let handle = Self(
                OpenProcess(
                    PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    process,
                )
                .map_err(error)?,
            );
            let mut path = vec![0u16; 32_768];
            let mut size = path.len() as u32;
            QueryFullProcessImageNameW(
                handle.0,
                PROCESS_NAME_FORMAT(0),
                PWSTR(path.as_mut_ptr()),
                &mut size,
            )
            .map_err(error)?;
            let image = OsString::from_wide(&path[..size as usize]);
            if image
                != std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .as_os_str()
            {
                return Err("恢复目标不是同一应用程序".into());
            }
            Ok(handle)
        }
    }

    pub(super) fn signal(&self) -> AppResult<()> {
        unsafe { SetEvent(self.0).map_err(error) }
    }
    pub(super) fn set(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
    pub(super) fn wait_alive(&self, ms: u32) -> AppResult<()> {
        // Let COM deliver callbacks while the hidden owner waits for icons.
        use windows::Win32::System::Com::CoWaitForMultipleHandles;
        match unsafe { CoWaitForMultipleHandles(0, ms, &[self.0]) } {
            Err(e) if e.code() == RPC_S_CALLPENDING => Ok(()),
            Err(e) => Err(error(e)),
            Ok(_) => Err("独立值守已退出".into()),
        }
    }
    pub(super) fn exit_code(&self) -> AppResult<u32> {
        let mut code = 0;
        unsafe { GetExitCodeProcess(self.0, &mut code) }.map_err(error)?;
        Ok(code)
    }
}

pub(super) struct Signals {
    pub stop: Kernel,
    ready: Kernel,
    pub requested: Kernel,
    pub stopping: Kernel,
    pub settled: Kernel,
    pub done: Kernel,
    pub failed: Kernel,
    _interlock: Kernel,
}

impl Signals {
    pub(super) fn ready(&self) -> bool {
        self.ready.set() && !self.stop.set() && !self.failed.set()
    }

    pub(super) fn create(scope: Scope) -> AppResult<Self> {
        Ok(Self {
            _interlock: Kernel::event(scope, "interlock", true)?,
            stop: Kernel::event(scope, "restore", true)?,
            ready: Kernel::event(scope, "ready", true)?,
            requested: Kernel::event(scope, "requested", true)?,
            stopping: Kernel::event(scope, "stopping", true)?,
            settled: Kernel::event(scope, "settled", true)?,
            done: Kernel::event(scope, "done", true)?,
            failed: Kernel::event(scope, "failed", true)?,
        })
    }

    pub(super) fn open(scope: Scope) -> AppResult<Self> {
        Ok(Self {
            _interlock: Kernel::event(scope, "interlock", false)?,
            stop: Kernel::event(scope, "restore", false)?,
            ready: Kernel::event(scope, "ready", false)?,
            requested: Kernel::event(scope, "requested", false)?,
            stopping: Kernel::event(scope, "stopping", false)?,
            settled: Kernel::event(scope, "settled", false)?,
            done: Kernel::event(scope, "done", false)?,
            failed: Kernel::event(scope, "failed", false)?,
        })
    }

    pub(super) fn wait_ready(&self, guard: &Child) -> AppResult<()> {
        let handles = [self.ready.0, self.stop.0, HANDLE(guard.as_raw_handle())];
        if unsafe { WaitForMultipleObjects(&handles, false, TIMEOUT) } != WAIT_OBJECT_0 {
            return Err("独立恢复进程没有就绪，未隐藏原图标层".into());
        }
        Ok(())
    }
}

pub(super) fn child() -> AppResult<Command> {
    let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
    command
        .arg("--watch")
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    Ok(command)
}

pub(super) fn ended(guard: &Child) -> bool {
    unsafe { WaitForSingleObject(HANDLE(guard.as_raw_handle()), 0) != WAIT_TIMEOUT }
}

pub(super) fn wait_exit(guard: &Child) -> AppResult<()> {
    let handle = HANDLE(guard.as_raw_handle());
    if unsafe { WaitForSingleObject(handle, TIMEOUT) } != WAIT_OBJECT_0 {
        return Err("恢复哨兵未按时退出".into());
    }
    let mut code = 0;
    unsafe { GetExitCodeProcess(handle, &mut code) }.map_err(error)?;
    if code != 0 {
        return Err(format!("恢复哨兵异常退出：{code}"));
    }
    Ok(())
}

fn virtual_bounds() -> Rect {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        Rect {
            left,
            top,
            right: left + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: top + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

// The guard ticks every 200 ms; the owner polls every 250 ms and may be
// submitting the new bitmap. A stalled owner cannot extend this deadline
// with another display change. Startup, trials and stop requests bypass it.
pub(super) struct Coverage {
    pub(super) bounds: Rect,
    pub(super) since: Option<std::time::Instant>,
}

impl Coverage {
    pub(super) fn check(
        &mut self,
        b: Binding,
        daily: bool,
        bounds: Rect,
        now: std::time::Instant,
    ) -> bool {
        if !b.intact() {
            if daily && b.old_frame(self.bounds, bounds) {
                return now.duration_since(*self.since.get_or_insert(now))
                    < Duration::from_millis(800);
            }
            // An in-progress UpdateLayeredWindow may have just finished.
            if !daily || !b.intact() {
                return false;
            }
        }
        self.bounds = bounds;
        self.since = None;
        true
    }
}

fn guard(scope: Scope, owner: u32) -> AppResult<()> {
    let signals = Signals::open(scope)?;
    let host = Host::find(scope)?;
    let layer = find_child(host.view, scope.layer()).ok_or("找不到已挂靠的自绘层")?;
    let b = Binding { host, owner, layer };
    let mut coverage = Coverage {
        bounds: virtual_bounds(),
        since: None,
    };
    if !b.intact()
        || signals.ready.set()
        || signals.stop.set()
        || visible(layer)
        || !visible(host.native)
        || marker(host.native, scope) != 0
    {
        return Err("恢复会话身份或窗口初始状态不匹配".into());
    }
    let process = Kernel::sibling(owner)?;
    if process.set() {
        return Err("自绘会话在准备期间退出".into());
    }
    if matches!(scope, Scope::Probe(_)) && probe::abandon_guard(host) {
        return Ok(());
    }
    let watcher = trial::watcher_process(layer)?;
    let started = std::time::Instant::now();
    signals.ready.signal()?;
    while unsafe { WaitForMultipleObjects(&[process.0, signals.stop.0], false, 200) }
        == WAIT_TIMEOUT
    {
        if matches!(scope, Scope::Probe(_)) && probe::abandon_guard(host) {
            return Ok(());
        }
        let settled = signals.settled.set();
        if watcher.as_ref().is_some_and(|w| w.lost(started.elapsed()))
            || (settled && (!b.armed() || !visible(layer) || visible(host.native)))
            || !coverage.check(
                b,
                settled && watcher.is_none(),
                virtual_bounds(),
                std::time::Instant::now(),
            )
        {
            break;
        }
    }
    signals.stop.signal()?;
    signals.stopping.signal()?;
    // A still-visible native list during startup is not a recovery. Only
    // the end of cutover, an owner rollback or process death closes that race.
    let mut deadline = None;
    let mut hide_sent = false;
    let mut show_sent = false;
    loop {
        let settled = signals.settled.set() || process.set();
        if settled && (signals.done.set() || signals.failed.set() || b.quiet()) {
            b.retire();
            if signals.failed.set() {
                return Err("会话未能确认原图标层恢复".into());
            }
            if b.finished() {
                return signals.done.signal();
            }
        }
        // Post at most once per window, only while bearing this lease.
        // Do not block a UI thread waiting for this process on normal exit.
        unsafe {
            if !hide_sent && b.managed_layer() && visible(layer) {
                hide_sent = ShowWindowAsync(layer, SW_HIDE).as_bool();
            }
            if !show_sent && b.armed() && !visible(host.native) {
                show_sent = ShowWindowAsync(host.native, SW_SHOWNOACTIVATE).as_bool();
            }
        }
        if !settled {
            // Requesters have a deadline; ownership does not. A suspended
            // owner could still resume inside ShowWindow. Keep watching it
            // and keep both tags until cutover, rollback or process death.
            unsafe {
                WaitForMultipleObjects(&[process.0, signals.settled.0], false, 100);
            }
            continue;
        }
        let until = *deadline.get_or_insert_with(|| {
            std::time::Instant::now() + Duration::from_millis((TIMEOUT - 500).into())
        });
        // A replacement list or lost tag cannot be repaired by showing
        // another window. Allow posted work for the marked original to land.
        let invalid = (!b.managed_native() || !host.available())
            && (!b.managed_layer() || !visible(layer))
            && (!b.managed_native() || visible(host.native));
        if std::time::Instant::now() >= until || invalid {
            b.retire();
            if !signals.failed.set() && b.finished() {
                return signals.done.signal();
            }
            signals.failed.signal()?;
            return Err("哨兵未能确认原图标层恢复".into());
        }
        sleep(Duration::from_millis(15));
    }
}

pub fn watch(args: &[OsString]) -> AppResult<()> {
    let parse = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|p| *p != 0)
            .ok_or("无效的进程标识")
    };
    match args {
        [role, scope, owner] if role == "guard" => {
            let scope = match scope.to_str() {
                Some("desktop") => Scope::Desktop,
                Some(name) if name.starts_with("probe-") => Scope::Probe(parse(&name[6..])?),
                Some(name) if name.starts_with("mounted-") => {
                    let p = parse(&name[8..])?;
                    let _worker = Kernel::sibling(p)?;
                    Scope::Mounted(p)
                }
                _ => return Err("无效恢复域".into()),
            };
            guard(scope, parse(&owner.to_string_lossy())?)
        }
        [role, owner] if role.to_str().is_some_and(|s| s.starts_with("probe-")) => {
            let owner = parse(&owner.to_string_lossy())?;
            let _harness = Kernel::sibling(owner)?;
            let scope = Scope::Probe(owner);
            let host = Host::find(scope)?;
            if visible(host.root) || marker(host.root, scope) != owner as usize {
                return Err("缺少隔离宿主授权".into());
            }
            match role.to_str() {
                Some("probe-restore") => {
                    request_restore(scope).map_err(|e| format!("probe_restore_unconfirmed: {e}"))
                }
                Some("probe-loop") => probe::owner_loop(scope),
                Some(role) if probe::INTERRUPTS.contains(&role) => probe::crash(scope, role),
                Some(role @ ("probe-crash" | "probe-crash-start" | "probe-crash-timeout")) => {
                    probe::crash(scope, role)
                }
                _ => Err("未知的隔离检查".into()),
            }
        }
        _ => Err("内部恢复入口需要由本程序启动".into()),
    }
}

/// A second launch of this exact executable opens its existing editor. Do
/// this before enumerating desktop items or opening any per-user stores.
pub fn activate_existing() -> AppResult<bool> {
    if cfg!(test) || crate::check::isolated() || std::env::var_os("ICON_LAYER_TEST_ROOT").is_some()
    {
        return Err("隔离环境不能接管真实桌面。".into());
    }
    activate_in(Scope::Desktop)
}

pub(super) fn activate_in(scope: Scope) -> AppResult<bool> {
    let host = Host::find(scope)?;
    let owner = u32::try_from(marker(host.native, scope)).map_err(|_| UNKNOWN_LEASE)?;
    if Kernel::idle(scope) {
        // If both processes died, retire only a matching orphan. Never use
        // request_restore here: a concurrent launch must not be stopped.
        if owner != 0 {
            restore_orphan(scope)?;
        } else if !host.unclaimed() {
            return Err(UNKNOWN_LEASE.into());
        }
        if !visible(host.native) {
            return Err(
                "请先在系统桌面右键菜单的「查看」中勾选「显示桌面图标」，再启动 IconLayer。".into(),
            );
        }
        return Ok(false);
    }
    let signals = Signals::open(scope)
        .map_err(|_| "其他版本正在管理桌面。请先在托盘选择「退出并恢复桌面」，再启动此版本。")?;
    const BUSY: &str = "桌面正在切换，请稍后再试。";
    let binding = Binding {
        host,
        layer: find_child(host.view, scope.layer()).ok_or(BUSY)?,
        owner,
    };
    if !signals.ready()
        || !signals.settled.set()
        || !binding.armed()
        || !binding.intact()
        || !visible(binding.layer)
        || visible(host.native)
    {
        return Err(BUSY.into());
    }
    let _owner = Kernel::sibling(owner)?;
    unsafe {
        if scope == Scope::Desktop {
            let _ = AllowSetForegroundWindow(owner);
        }
        PostMessageW(
            Some(binding.layer),
            trial::tray::OPEN_SETTINGS,
            WPARAM(0),
            LPARAM(0),
        )
        .map_err(error)?;
    }
    Ok(true)
}

pub(super) fn request_restore(scope: Scope) -> AppResult<()> {
    if let Ok(signals) = Signals::open(scope) {
        signals.requested.signal()?;
        signals.stop.signal()?;
        let host = Host::find(scope)?;
        let terminal = [signals.done.0, signals.failed.0];
        if unsafe { WaitForMultipleObjects(&terminal, false, TIMEOUT) } == WAIT_OBJECT_0
            && !signals.failed.set()
            && host.confirmed()
        {
            return Ok(());
        }
        return Err("已请求恢复，尚未确认原图标层可见".into());
    }
    restore_orphan(scope)
}

fn restore_orphan(scope: Scope) -> AppResult<()> {
    // Both processes may have gone away. Acquire the same lock before acting
    // on a stale, specifically tagged list; an unmarked hidden list stays hidden.
    let _exclusive = Signals::create(scope)?;
    let host = Host::find(scope)?;
    // A concurrent legacy claim makes even a valid v3 seal ambiguous.
    // Check before showing the list or retiring any part of the seal.
    if host.has_legacy_claim() {
        return Err("原图标层仍有旧版接管标记，未更改窗口。请用原版本恢复桌面。".into());
    }
    let owner = u32::try_from(marker(host.native, scope)).map_err(|_| UNKNOWN_LEASE)?;
    if owner != 0 {
        let b = Binding {
            host,
            owner,
            layer: HWND::default(),
        };
        // A matching half-written or half-retired seal on an already
        // visible original permits cleanup only, never an extra ShowWindow.
        let partial = visible(host.native) && b.sealed() && !host.has_cutover();
        if !b.armed() && !partial {
            return Err(UNKNOWN_LEASE.into());
        }
        if !visible(host.native) {
            if !b.armed() || !unsafe { ShowWindowAsync(host.native, SW_SHOWNOACTIVATE) }.as_bool() {
                return Err("未确认本会话隐藏过原图标层，未执行恢复".into());
            }
            let deadline = std::time::Instant::now() + Duration::from_millis(TIMEOUT.into());
            while b.armed() && !visible(host.native) && std::time::Instant::now() < deadline {
                sleep(Duration::from_millis(15));
            }
        }
        if !b.quiet() || !b.sealed() {
            return Err("未能恢复标记过的原图标层".into());
        }
        b.retire();
    }
    if !host.confirmed() {
        return Err("未确认原图标层可用；未操作未标记的窗口".into());
    }
    Ok(())
}

pub fn restore() -> AppResult<()> {
    request_restore(Scope::Desktop)
}

//! The guard owns the exact original window only. Recreated Explorer windows
//! carry no tag and are never shown/hidden on behalf of a previous session.
use crate::Result;
use std::{
    io::{Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND as OwnerWindow;
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType, SYNCHRONIZE},
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const CONTROL_CLASS: &str = "DesktopOrganizer.SelfDrawDesktop.Control.v1";
const FIXTURE_CLASS: &str = "DesktopOrganizer.SelfDrawDesktop.RecoveryFixture.v1";
const TIMEOUT: u32 = 2_000;
const HOTKEY: i32 = 1;

fn tag_property(fixture: bool) -> *const u16 {
    if fixture {
        // Offscreen checks may run alongside an existing real (or older)
        // session. Neither scanner should see the other namespace's marks.
        windows_sys::w!("DesktopDrawing.RecoveryFixture.NativeGuard.v1")
    } else {
        windows_sys::w!("DesktopOrganizer.SelfDrawDesktop.NativeGuard.v1")
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn system_error() -> Box<dyn std::error::Error> {
    std::io::Error::last_os_error().into()
}

struct Handle(HANDLE);
impl Handle {
    fn checked(raw: HANDLE) -> Result<Self> {
        if raw.is_null() {
            Err(system_error())
        } else {
            Ok(Self(raw))
        }
    }
    fn signaled(&self) -> bool {
        (unsafe { WaitForSingleObject(self.0, 0) }) == WAIT_OBJECT_0
    }
    fn wait(&self, ms: u32) -> bool {
        (unsafe { WaitForSingleObject(self.0, ms) }) == WAIT_OBJECT_0
    }
    fn signal(&self) -> Result<()> {
        if unsafe { SetEvent(self.0) } == 0 {
            Err(system_error())
        } else {
            Ok(())
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Copy)]
struct Names {
    fixture: bool,
    pid: u32,
}
impl Names {
    fn label(self, item: &str) -> Vec<u16> {
        let kind = if self.fixture {
            "RecoveryFixture"
        } else {
            "Takeover"
        };
        let suffix = if matches!(item, "Hide" | "Hidden" | "Restore") {
            self.pid.to_string()
        } else {
            String::new()
        };
        wide(&format!(
            "Local\\DesktopOrganizer.SelfDrawDesktop.{kind}.v1.{item}{suffix}"
        ))
    }
    fn event(self, label: &str, create: bool) -> Result<Handle> {
        let name = self.label(label);
        let raw = unsafe {
            if create {
                CreateEventW(null(), 1, 0, name.as_ptr())
            } else {
                OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZE, 0, name.as_ptr())
            }
        };
        let existing =
            create && !raw.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = Handle::checked(raw)?;
        if existing {
            return Err("接管守护事件已存在；请先结束原会话".into());
        }
        Ok(handle)
    }
    fn lock(self) -> Result<Handle> {
        let raw = unsafe { CreateMutexW(null(), 0, self.label("Instance").as_ptr()) };
        let exists = !raw.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = Handle::checked(raw)?;
        if exists {
            return Err("已有桌面接管或正在恢复".into());
        }
        Ok(handle)
    }
    fn locked(self) -> bool {
        Handle::checked(unsafe { OpenMutexW(SYNCHRONIZE, 0, self.label("Instance").as_ptr()) })
            .is_ok()
    }
}

struct Events {
    hide: Handle,
    hidden: Handle,
    restore: Handle,
    stop: Handle,
    done: Handle,
}
impl Events {
    fn new(names: Names, create: bool) -> Result<Self> {
        let get = |n| names.event(n, create);
        Ok(Self {
            hide: get("Hide")?,
            hidden: get("Hidden")?,
            restore: get("Restore")?,
            stop: get("Stop")?,
            done: get("Done")?,
        })
    }
}

fn class(window: HWND) -> String {
    let mut value = [0u16; 128];
    let count = unsafe { GetClassNameW(window, value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..count.max(0) as usize])
}
fn owner(window: HWND) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(window, &mut pid) };
    (pid, tid)
}
fn own_image(process: &Handle) -> Result<()> {
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.0, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return Err(system_error());
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let this = std::env::current_exe()?;
    if !path
        .trim_start_matches(r"\\?\")
        .eq_ignore_ascii_case(this.to_string_lossy().trim_start_matches(r"\\?\"))
    {
        return Err("守护进程与发起者不是同一可执行文件".into());
    }
    Ok(())
}
fn process(pid: u32, flags: u32) -> Result<Handle> {
    Handle::checked(unsafe {
        OpenProcess(
            flags | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
            0,
            pid,
        )
    })
}
fn is_visible(window: HWND) -> bool {
    (unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32) & WS_VISIBLE != 0
}

#[derive(Clone, Copy)]
struct Native {
    window: HWND,
    parent: HWND,
    root: HWND,
    pid: u32,
    tid: u32,
    original: bool,
    fixture: bool,
}
impl Native {
    fn get(window: HWND, fixture: bool) -> Result<Self> {
        let native = Self::candidate(window, fixture)?;
        if !fixture
            && (class(native.parent) != "SHELLDLL_DefView"
                || !matches!(class(native.root).as_str(), "Progman" | "WorkerW")
                || owner(native.parent).0 != native.pid
                || owner(native.root).0 != native.pid)
        {
            return Err("找不到属于当前 Explorer 的确切原生桌面列表".into());
        }
        Ok(native)
    }
    fn candidate(window: HWND, fixture: bool) -> Result<Self> {
        let parent = unsafe { GetAncestor(window, GA_PARENT) };
        let root = unsafe { GetAncestor(window, GA_ROOT) };
        let (pid, tid) = owner(window);
        let allowed = if fixture {
            class(window) == FIXTURE_CLASS
        } else {
            class(window) == "SysListView32" && owner(unsafe { GetShellWindow() }).0 == pid
        };
        if pid == 0 || tid == 0 || !allowed {
            return Err("找不到属于当前 Explorer 的确切原生桌面列表".into());
        }
        Ok(Self {
            window,
            parent,
            root,
            pid,
            tid,
            original: is_visible(window),
            fixture,
        })
    }
    fn same(self) -> bool {
        Self::get(self.window, self.fixture).is_ok_and(|n| {
            n.pid == self.pid && n.tid == self.tid && n.parent == self.parent && n.root == self.root
        })
    }
    fn same_object(self) -> bool {
        owner(self.window) == (self.pid, self.tid)
            && class(self.window)
                == if self.fixture {
                    FIXTURE_CLASS
                } else {
                    "SysListView32"
                }
    }
    fn owns_tag(self, marker: usize) -> bool {
        self.same_object()
            && unsafe { GetPropW(self.window, tag_property(self.fixture)) } as usize == marker
    }
    fn tagged_in_host(self, marker: usize) -> bool {
        self.owns_tag(marker) && self.same()
    }
    fn mark(self, marker: usize) -> Result<()> {
        if !self.same()
            || !unsafe { GetPropW(self.window, tag_property(self.fixture)) }.is_null()
            || is_visible(self.window) != self.original
        {
            return Err("原生窗口身份或可见状态已变化；不会隐藏图标".into());
        }
        if unsafe { SetPropW(self.window, tag_property(self.fixture), marker as HANDLE) } == 0 {
            return Err(system_error());
        }
        Ok(())
    }
    fn hide(self, marker: usize) -> Result<()> {
        if !self.tagged_in_host(marker) {
            return Err("原生窗口或宿主已更换；不会隐藏图标".into());
        }
        self.set_visible(marker, false)
    }
    fn set_visible(self, marker: usize, visible: bool) -> Result<()> {
        if !self.owns_tag(marker) {
            return Err("无法验证带接管标记的原生窗口；不会操作窗口".into());
        }
        // Always queue restoration, even if the style currently equals the
        // original: an earlier asynchronous hide may not have run yet.
        if unsafe {
            ShowWindowAsync(
                self.window,
                if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
            )
        } == 0
        {
            return Err(system_error());
        }
        let until = Instant::now() + Duration::from_millis(650);
        while Instant::now() < until {
            if !self.owns_tag(marker) {
                return Err("显隐期间无法验证带接管标记的原生窗口".into());
            }
            if is_visible(self.window) == visible {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        Err("未观察到请求的原生窗口显隐状态".into())
    }
    fn restore(self, marker: usize) -> Result<()> {
        if !self.owns_tag(marker) {
            if self.same_object() && is_visible(self.window) != self.original {
                return Err("原生窗口的恢复标记已丢失，无法确认原可见状态".into());
            }
            return Ok(());
        }
        // A host change ends takeover but does not destroy the tagged ListView.
        // Restore the exact object even if Explorer moved it to another host.
        self.set_visible(marker, self.original)?;
        if self.owns_tag(marker) {
            unsafe {
                RemovePropW(self.window, tag_property(self.fixture));
            }
        }
        Ok(())
    }
}

fn marker(pid: u32, visible: bool) -> usize {
    ((pid as usize) << 2) | 2 | usize::from(visible)
}
fn controller(window: HWND, pid: u32) -> bool {
    if owner(window).0 != pid || class(window) != CONTROL_CLASS {
        return false;
    }
    let name = wide(CONTROL_CLASS);
    let mut previous = null_mut();
    loop {
        let candidate = unsafe { FindWindowExW(HWND_MESSAGE, previous, name.as_ptr(), null()) };
        if candidate.is_null() {
            return false;
        }
        if candidate == window {
            return true;
        }
        previous = candidate;
    }
}

fn controller_for(pid: u32) -> Option<HWND> {
    let name = wide(CONTROL_CLASS);
    let mut previous = null_mut();
    loop {
        let candidate = unsafe { FindWindowExW(HWND_MESSAGE, previous, name.as_ptr(), null()) };
        if candidate.is_null() {
            return None;
        }
        if owner(candidate).0 == pid {
            return Some(candidate);
        }
        previous = candidate;
    }
}

pub(crate) struct Recovery {
    guard: Child,
    events: Events,
    native: Native,
    marker: usize,
    finished: bool,
}
impl Recovery {
    pub(crate) fn arm(native: OwnerWindow, host: OwnerWindow) -> Result<Self> {
        Self::start(native.0, host.0, false)
    }
    fn start(list: HWND, host: HWND, fixture: bool) -> Result<Self> {
        let pid = std::process::id();
        if !controller(host, pid) {
            return Err("接管控制窗口的身份无效".into());
        }
        let native = Native::get(list, fixture)?;
        let names = Names { fixture, pid };
        let mut guard = Command::new(std::env::current_exe()?)
            .arg("--internal-takeover-guard")
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut input = guard.stdin.take().ok_or("守护握手管道缺失")?;
        let mut output = guard.stdout.take().ok_or("守护握手管道缺失")?;
        let mark = marker(pid, native.original);
        let data = [
            list as u64,
            host as u64,
            pid as u64,
            native.pid as u64,
            native.tid as u64,
            u64::from(native.original),
            u64::from(fixture),
        ];
        for value in data {
            input.write_all(&value.to_le_bytes())?;
        }
        drop(input);
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut ready = [0];
            let _ = tx.send(output.read_exact(&mut ready).map(|_| ready[0]));
        });
        match rx.recv_timeout(Duration::from_millis(TIMEOUT.into())) {
            Ok(Ok(1)) => {}
            _ => return Err("恢复守护未就绪；不会隐藏原生图标（检查已有会话或热键冲突）".into()),
        }
        let events = Events::new(names, false)?;
        Ok(Self {
            guard,
            events,
            native,
            marker: mark,
            finished: false,
        })
    }
    pub(crate) fn hide(&self) -> Result<()> {
        if !self.healthy() {
            return Err("接管守护不可用；未授权隐藏".into());
        }
        self.events.hide.signal()?;
        if !self.events.hidden.wait(TIMEOUT) || !self.healthy() || is_visible(self.native.window) {
            return Err("未确认原生图标已隐藏，接管未完成".into());
        }
        Ok(())
    }
    pub(crate) fn healthy(&self) -> bool {
        !self.finished
            && self.native.tagged_in_host(self.marker)
            && unsafe { WaitForSingleObject(self.guard.as_raw_handle(), 0) } == WAIT_TIMEOUT
    }
    pub(crate) fn restore(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.events.restore.signal()?;
        if !self.events.done.wait(TIMEOUT) {
            if unsafe { WaitForSingleObject(self.guard.as_raw_handle(), 0) } != WAIT_OBJECT_0 {
                return Err("守护仍在等待原生窗口恢复".into());
            }
            // Watchdog itself died. The caller has already removed the custom
            // surface; use the same immutable identity and tag, never rediscover.
            self.native.restore(self.marker)?;
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for Recovery {
    fn drop(&mut self) {
        // Destructor ordering on panic cannot guarantee that overlay HWNDs
        // are already gone. Ask the guard to stop the owner before restoring.
        if !self.finished
            && let Err(error) = self.events.stop.signal()
        {
            eprintln!("桌面恢复请求：{error}");
        }
    }
}

struct HotKey(bool);
impl HotKey {
    fn new(fixture: bool) -> Result<Self> {
        if fixture {
            return Ok(Self(false));
        }
        if unsafe {
            RegisterHotKey(
                null_mut(),
                HOTKEY,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(b'D'),
            )
        } == 0
        {
            return Err("无法注册 Ctrl+Alt+Shift+D 恢复热键；未接管".into());
        }
        Ok(Self(true))
    }
    fn requested(&self) -> bool {
        if !self.0 {
            return false;
        }
        unsafe {
            let mut m = MSG::default();
            PeekMessageW(&mut m, null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) != 0
                && m.wParam == HOTKEY as usize
        }
    }
}
impl Drop for HotKey {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                UnregisterHotKey(null_mut(), HOTKEY);
            }
        }
    }
}

fn pipe() -> Result<()> {
    if unsafe { GetFileType(std::io::stdin().as_raw_handle()) } != FILE_TYPE_PIPE
        || unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE
    {
        return Err("该内部命令需要同一程序的专用管道".into());
    }
    Ok(())
}

pub(crate) fn run_helper() -> Result<()> {
    pipe()?;
    let mut input = std::io::stdin().lock();
    let mut data = [0u64; 7];
    for value in &mut data {
        let mut word = [0; 8];
        input.read_exact(&mut word)?;
        *value = u64::from_le_bytes(word);
    }
    let [list, host, pid, native_pid, tid, visible, fixture] = data;
    let (list, host, pid) = (list as HWND, host as HWND, u32::try_from(pid)?);
    if visible > 1 || fixture > 1 || pid == std::process::id() || !controller(host, pid) {
        return Err("守护握手身份无效".into());
    }
    let fixture = fixture == 1;
    let parent = process(pid, PROCESS_TERMINATE)?;
    own_image(&parent)?;
    let native = Native::get(list, fixture)?;
    if u64::from(native.pid) != native_pid
        || u64::from(native.tid) != tid
        || native.original != (visible == 1)
    {
        return Err("原生窗口在守护交接期间已变化".into());
    }
    let explorer = process(native.pid, 0)?;
    if fixture {
        own_image(&explorer)?;
    }
    let names = Names { fixture, pid };
    let _lock = names.lock()?;
    let events = Events::new(names, true)?;
    let hot = HotKey::new(fixture)?;
    let mark = marker(pid, native.original);
    native.mark(mark)?;
    let mut hide_requested = false;
    let mut hidden = false;
    let active = (|| -> Result<()> {
        std::io::stdout().lock().write_all(&[1])?;
        std::io::stdout().lock().flush()?;
        loop {
            if events.restore.signaled() || parent.signaled() {
                break;
            }
            let stop = events.stop.signaled()
                || hot.requested()
                || explorer.signaled()
                || !native.tagged_in_host(mark)
                || !controller(host, pid)
                || (hidden && is_visible(list));
            if stop {
                if controller(host, pid) {
                    unsafe {
                        PostMessageW(host, WM_CLOSE, 0, 0);
                    }
                }
                let wait = [events.restore.0, parent.0];
                let status = unsafe { WaitForMultipleObjects(2, wait.as_ptr(), 0, TIMEOUT) };
                if status != WAIT_OBJECT_0 && status != WAIT_OBJECT_0 + 1 && !parent.signaled() {
                    // Never kill by a rediscovered PID. The verified image and
                    // controller were bound to this process handle before hide.
                    if unsafe { TerminateProcess(parent.0, 1) } == 0 || !parent.wait(TIMEOUT) {
                        return Err("接管窗口未退出；无法安全恢复原生显示".into());
                    }
                }
                break;
            }
            if !hide_requested && events.hide.signaled() {
                hide_requested = true;
                if native.original {
                    native.hide(mark)?;
                }
                hidden = true;
                events.hidden.signal()?;
            }
            let handles = [
                parent.0,
                explorer.0,
                events.stop.0,
                events.restore.0,
                if hide_requested {
                    events.hidden.0
                } else {
                    events.hide.0
                },
            ];
            // Once Hidden is acknowledged, omit its permanently set event.
            let count = if hide_requested { 4 } else { 5 };
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    count,
                    handles.as_ptr(),
                    140,
                    QS_HOTKEY,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
        Ok(())
    })();
    if active.is_err() && hide_requested && !parent.signaled() && !events.restore.signaled() {
        if controller(host, pid) {
            unsafe {
                PostMessageW(host, WM_CLOSE, 0, 0);
            }
        }
        let handles = [events.restore.0, parent.0];
        if unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, TIMEOUT) } == WAIT_TIMEOUT
            && !parent.signaled()
            && (unsafe { TerminateProcess(parent.0, 1) } == 0 || !parent.wait(TIMEOUT))
        {
            return active;
        }
    }
    let mut settled = Ok(());
    for _ in 0..15 {
        settled = if hide_requested {
            native.restore(mark)
        } else {
            if native.owns_tag(mark) {
                unsafe {
                    RemovePropW(list, tag_property(fixture));
                }
            }
            Ok(())
        };
        if settled.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    settled?;
    events.done.signal()?;
    active
}

pub(crate) fn is_armed() -> bool {
    let names = Names {
        fixture: false,
        pid: 0,
    };
    names.locked() && names.event("Stop", false).is_ok()
}
pub(crate) fn request_restore() -> Result<()> {
    if !request_restore_for(false)? {
        println!("没有需要恢复的桌面接管会话。");
    }
    Ok(())
}

fn request_restore_for(fixture: bool) -> Result<bool> {
    let names = Names { fixture, pid: 0 };
    if names.locked() && names.event("Stop", false).is_ok() {
        let stop = request_stop(fixture);
        if stop.is_ok() || names.locked() {
            return stop.map(|()| true);
        }
    }
    let _lock = names.lock()?;
    if let Some((native, tag)) = find_orphan(fixture)? {
        restore_orphan(native, tag)?;
        return Ok(true);
    }
    Ok(false)
}

fn find_orphan(fixture: bool) -> Result<Option<(Native, usize)>> {
    struct Found {
        fixture: bool,
        candidates: Vec<(Native, usize)>,
        unverified: bool,
    }
    // EnumWindows starts on this thread's desktop; never switch or open
    // another desktop. Enumeration reads properties only. A new same-class
    // object is not a candidate unless it has the original session's marker.
    unsafe extern "system" fn inspect(window: HWND, data: LPARAM) -> i32 {
        let found = unsafe { &mut *(data as *mut Found) };
        let tag = unsafe { GetPropW(window, tag_property(found.fixture)) } as usize;
        if tag != 0 {
            match Native::candidate(window, found.fixture) {
                Ok(native)
                    if tag & 2 != 0 && (!found.fixture || native.pid == std::process::id()) =>
                {
                    found.candidates.push((native, tag))
                }
                _ => found.unverified = true,
            }
        }
        1
    }
    unsafe extern "system" fn visit(root: HWND, data: LPARAM) -> i32 {
        unsafe {
            inspect(root, data);
            EnumChildWindows(root, Some(inspect), data);
        }
        1
    }
    if !fixture && owner(unsafe { GetShellWindow() }).0 == 0 {
        return Err("无法验证当前桌面的 Explorer；未恢复原生图标".into());
    }
    let mut found = Found {
        fixture,
        candidates: Vec::new(),
        unverified: false,
    };
    if unsafe { EnumWindows(Some(visit), (&mut found as *mut Found) as LPARAM) } == 0 {
        return Err(system_error());
    }
    if found.unverified || found.candidates.len() > 1 {
        return Err("存在残留恢复标记，但无法唯一验证原生桌面窗口；未修改窗口".into());
    }
    Ok(found.candidates.pop())
}

fn restore_orphan(mut native: Native, tag: usize) -> Result<()> {
    if tag & 2 == 0 || !native.owns_tag(tag) {
        return Err("恢复标记无效；不会操作窗口".into());
    }
    let pid = u32::try_from(tag >> 2)?;
    if pid == 0 || pid == std::process::id() {
        return Err("恢复标记的接管进程身份无效".into());
    }
    // A dead watchdog leaves the marker on only the original native HWND.
    // Never infer ownership of an unrelated process from a reused PID.
    let raw = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE,
            0,
            pid,
        )
    };
    if raw.is_null() {
        if unsafe { GetLastError() } != ERROR_INVALID_PARAMETER {
            return Err(system_error());
        }
    } else {
        let parent = Handle(raw);
        if !parent.signaled() {
            own_image(&parent)?;
            let host = controller_for(pid).ok_or("原接管进程仍在，但无法验证其控制窗口")?;
            if !controller(host, pid) {
                return Err("接管控制窗口在恢复前已改变".into());
            }
            unsafe {
                PostMessageW(host, WM_CLOSE, 0, 0);
            }
            if !parent.wait(TIMEOUT)
                && (unsafe { TerminateProcess(parent.0, 1) } == 0 || !parent.wait(TIMEOUT))
            {
                return Err("没有确认原接管进程已退出；不会显示重复图标".into());
            }
        }
    }
    native.original = tag & 1 != 0;
    native.restore(tag)
}
fn request_stop(fixture: bool) -> Result<()> {
    let names = Names { fixture, pid: 0 };
    let stop = names
        .event("Stop", false)
        .map_err(|_| "没有正在运行的桌面接管守护")?;
    let done = names.event("Done", false)?;
    stop.signal()?;
    if !done.wait(8_000) {
        return Err("已请求恢复，但未收到恢复确认；请检查 Explorer 状态".into());
    }
    Ok(())
}

#[path = "takeover_recovery/checks.rs"]
mod checks;
pub(crate) use checks::{run_checks, run_probe_parent};

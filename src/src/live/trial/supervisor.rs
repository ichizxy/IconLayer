//! Owns the exact child process handle, never reopens a PID to stop it.
//! No UI pump, shell callbacks or owner-thread round trips run the timer.
use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
use windows::Win32::System::{Com::CoCreateGuid, LibraryLoader::GetModuleHandleW};

pub(super) const CLASS: PCWSTR = w!("RustIconLayer.Trial.Watcher.v1");

struct Mailbox(HWND);

impl Drop for Mailbox {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Mailbox {
    fn create(class_name: PCWSTR) -> AppResult<Self> {
        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        unsafe {
            let instance = GetModuleHandleW(None).map_err(error)?.into();
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(proc),
                lpszClassName: class_name,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("无法初始化独立值守".into());
            }
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class_name,
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .map(Self)
            .map_err(error)
        }
    }
    fn seal(&self, key: &str, pid: u32) -> AppResult<()> {
        unsafe { SetPropW(self.0, &HSTRING::from(key), Some(HANDLE(pid as _))) }.map_err(error)
    }
}

struct Watch {
    case: Case,
    token: String,
    host: Option<Host>,
    points: Option<Witness>,
    samples: Option<Samples>,
    mailbox: Mailbox,
    gate: Gate,
}

impl Watch {
    fn prepare(case: Case) -> AppResult<Self> {
        if case.private() != crate::session::isolated() {
            return Err("试验域不匹配".into());
        }
        desktop_matches(case.private())?;
        let scope = case.scope(id());
        let host = case.layered().then(|| initial(scope)).transpose()?;
        if let Some(h) = host {
            host_observation(h, "before", Duration::ZERO)?;
        }
        let token = if matches!(case, Case::Lost | Case::Dual) {
            private::token()?
        } else {
            format!("{:?}", unsafe { CoCreateGuid() }.map_err(error)?)
        };
        Ok(Self {
            host,
            // Only the authenticated owner enumerates the real desktop. Its
            // witness travels back to us before release, not the other way.
            points: host
                .filter(|_| case != Case::Review)
                .map(Witness::plan)
                .transpose()?,
            samples: case.samples(&token, true)?,
            mailbox: Mailbox::create(case.mailbox_class())?,
            gate: Gate::open(scope, &token, true)?,
            case,
            token,
        })
    }

    fn spawn(&self) -> AppResult<Child> {
        let key = format!(
            "{}:{}:{}",
            self.mailbox.0.0 as usize,
            self.case.name(),
            self.token
        );
        Command::new(std::env::current_exe().map_err(|_| "无法定位试验程序")?)
            .arg("--trial-owner")
            .env(LAUNCH, key)
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .spawn()
            .map_err(|_| "未能启动受限进程".into())
    }

    fn wait_ready(&mut self, child: &Child) -> AppResult<HWND> {
        let owner = child.id();
        let _sibling = Kernel::sibling(owner)?;
        self.mailbox
            .seal(&format!("{}.{}", self.case.name(), self.token), owner)?;
        if let Some(h) = self.host {
            self.mailbox.seal(&host_seal(h), owner)?;
        }
        if let Some(points) = self.points {
            points.publish(self.mailbox.0)?;
        }
        let timeout = if let Some(samples) = &self.samples {
            for s in samples.seals()? {
                self.mailbox.seal(&s, owner)?;
            }
            START
        } else {
            review::pulse(self.mailbox.0)?;
            START + review::LOAD
        };
        self.gate.granted.signal()?;
        let start = Instant::now();
        while !self.gate.prepared.set() {
            if self.case == Case::Review {
                review::pulse(self.mailbox.0)?;
                if self.gate.missed.set() {
                    return Err(review::BLOCKED.into());
                }
            }
            if ended(child) || start.elapsed() > timeout {
                return Err("试验首帧或独立哨兵没有就绪".into());
            }
            sleep(POLL);
        }
        desktop_matches(self.case.private())?;
        if let Some(samples) = &self.samples {
            samples.verify()?;
        } else {
            self.points = Some(Witness::read(self.mailbox.0)?);
        }
        let layer = HWND(unsafe { GetPropW(self.mailbox.0, SURFACE) }.0);
        if let Some(host) = self.host {
            let pair = self.points.ok_or("缺少试验命中点")?;
            if self.case == Case::Review {
                pair.log_review("before", host, host.native)?;
            } else {
                pair.log("before", host.native)?;
            }
            let b = Binding { host, layer, owner };
            if !b.intact()
                || find_child(host.view, host.scope.layer()) != Some(layer)
                || unsafe { GetPropW(layer, WATCHER) }.0 != self.mailbox.0.0
                || !b.managed_native()
                || !host.clean()
                || !responsive(host)
                || host.has_cutover()
                || host.has_legacy_claim()
                || host.image_owner() != Some(0)
                || !Binding::input_released(layer)
                || unsafe { FindWindowExW(Some(host.view), Some(layer), host.scope.layer(), None) }
                    .is_ok()
            {
                return Err("挂靠层与原宿主或会话不符".into());
            }
        } else if pid(layer) != owner || !is_class(layer, w!("RustIconLayer.Preview")) {
            return Err("未确认本次受限预览".into());
        }
        if visible(layer) || ended(child) || self.gate.active.set() || self.gate.release.set() {
            return Err("试验交接时序不符".into());
        }
        Ok(layer)
    }

    fn supervise(&mut self, child: &Child, run: &mut Run) -> AppResult<()> {
        let layer = self.wait_ready(child)?;
        run.layer = Some(layer);
        if let Some(host) = self.host {
            let signals = Signals::open(host.scope)?;
            let guard_pid = unsafe { GetPropW(self.mailbox.0, GUARD) }.0 as u32;
            let guard = Kernel::sibling(guard_pid)?;
            if !signals.ready()
                || signals.settled.set()
                || guard.set()
                || [id(), child.id()].contains(&guard_pid)
            {
                return Err("独立恢复哨兵不可用".into());
            }
            run.guard = Some(guard);
            run.signals = Some(signals);
        }
        if self.case == Case::NoGrant {
            self.gate.denied.signal()?;
            return Ok(());
        }
        let start = Instant::now();
        run.release_at = Some(run.ms());
        self.gate.release.signal()?;
        let mut cover = None;
        while !ended(child) {
            run.sample(child);
            let elapsed = start.elapsed();
            if self.case.limit().is_some_and(|limit| elapsed >= limit) {
                run.expired = true;
                break;
            }
            if !self.gate.active.set() && elapsed > Duration::from_secs(3) {
                return Err("挂靠后试验窗口未就绪".into());
            }
            if self.gate.active.set() && crate::session::isolated() {
                match self.case {
                    Case::Emergency => {
                        run.request_at = Some(run.ms());
                        private::emergency(self.host.unwrap())?;
                        run.emergency = true;
                        break;
                    }
                    Case::Obscured if cover.is_none() => {
                        let p = self.points.unwrap().icon;
                        cover = Some(probe::cover(crate::model::Rect {
                            left: p.x - 20,
                            top: p.y - 20,
                            right: p.x + 20,
                            bottom: p.y + 20,
                        })?);
                    }
                    Case::Lost | Case::Dual => {
                        let guard_pid = unsafe { GetPropW(self.mailbox.0, GUARD) }.0 as u32;
                        return private::exit_watcher(self.host.unwrap(), guard_pid);
                    }
                    Case::Paused => {
                        sleep(Duration::from_secs(20));
                        run.paused = ended(child) && run.guard.as_ref().is_some_and(Kernel::set);
                        break;
                    }
                    _ => {}
                }
            }
            if let Some(s) = &run.signals
                && s.stop.set()
            {
                break;
            }
            if self.case == Case::Review {
                review::pulse(self.mailbox.0)?;
                if !review::alive(layer) {
                    return Err("桌面审阅窗口失去响应".into());
                }
            }
            if run.guard.as_ref().is_some_and(Kernel::set) {
                return Err("独立恢复哨兵提前退出".into());
            }
            desktop_matches(self.case.private())?;
            sleep(POLL);
        }
        Ok(())
    }

    fn stop(&self, child: &mut Child, run: &mut Run) -> AppResult<i32> {
        // Let the owner release capture and shut down in order. If its
        // queue is stalled, end only the exact child; the guard then posts
        // the restore on the detached host queue, never the hung one.
        if !ended(child) {
            if !self.gate.release.set() {
                let _ = self.gate.denied.signal();
            } else if let Some(hwnd) = run.layer
                && pid(hwnd) == child.id()
                && !run.signals.as_ref().is_some_and(|s| s.stop.set())
                && self.host.map_or_else(
                    || is_class(hwnd, w!("RustIconLayer.Preview")),
                    |host| {
                        Binding {
                            host,
                            layer: hwnd,
                            owner: child.id(),
                        }
                        .managed_layer()
                    },
                )
            {
                run.request_at = Some(run.ms());
                run.posted =
                    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
            }
        }
        let stop = Instant::now();
        while !ended(child) && stop.elapsed() < Duration::from_millis(1800) {
            run.sample(child);
            sleep(POLL);
        }
        if !ended(child) {
            run.forced = true;
            child.kill().map_err(|_| "受限子进程无法按时结束")?;
        }
        child
            .wait()
            .map_err(|_| "未确认受限子进程退出")?
            .code()
            .ok_or_else(|| "子进程退出码未知".into())
    }
}

struct Run {
    layer: Option<HWND>,
    guard: Option<Kernel>,
    signals: Option<Signals>,
    expired: bool,
    forced: bool,
    emergency: bool,
    posted: bool,
    paused: bool,
    start: Instant,
    start_tick: u64,
    release_at: Option<u128>,
    request_at: Option<u128>,
    withdrawn: Option<u128>,
    owner_exit: Option<u128>,
    guard_exit: Option<u128>,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            layer: None,
            guard: None,
            signals: None,
            expired: false,
            forced: false,
            emergency: false,
            posted: false,
            paused: false,
            start: Instant::now(),
            start_tick: tick(),
            release_at: None,
            request_at: None,
            withdrawn: None,
            owner_exit: None,
            guard_exit: None,
        }
    }
}

impl Run {
    fn ms(&self) -> u128 {
        self.start.elapsed().as_millis()
    }
    fn sample(&mut self, child: &Child) {
        let now = self.ms();
        if self.release_at.is_some() && self.layer.is_some_and(visible) {
            self.withdrawn = None;
        } else if self.release_at.is_some()
            && (ended(child) || self.signals.as_ref().is_some_and(|s| s.settled.set()))
        {
            self.withdrawn.get_or_insert(now);
        }
        if ended(child) {
            self.owner_exit.get_or_insert(now);
        }
        if self.guard.as_ref().is_some_and(Kernel::set) {
            self.guard_exit.get_or_insert(now);
        }
    }
    fn log(&self, case: &str, confirmed: bool) {
        let time = |v: Option<u128>| v.map_or("null".into(), |m| m.to_string());
        println!(
            r#"{{"trial":"observed_ms","case":"{case}","start_tick":{},"release":{},"request":{},"posted":{},"withdrawn":{},"owner_exit":{},"guard_exit":{},"verified":{},"watcher_finishing":{}}}"#,
            self.start_tick,
            time(self.release_at),
            time(self.request_at),
            self.posted,
            time(self.withdrawn),
            time(self.owner_exit),
            time(self.guard_exit),
            time(confirmed.then(|| self.ms())),
            self.ms()
        );
    }
}

pub(super) fn restored(host: Host, layer: Option<HWND>, owner: u32) -> AppResult<()> {
    let started = Instant::now();
    while !Kernel::idle(host.scope) && started.elapsed() < Duration::from_secs(6) {
        sleep(POLL);
    }
    if !Kernel::idle(host.scope)
        || !host.valid()
        || layer.is_some_and(|w| unsafe { IsWindow(Some(w)) }.as_bool())
        || find_child(host.view, host.scope.layer()).is_some()
    {
        return Err("哨兵仍在恢复或原窗口已变化，未能确认恢复".into());
    }
    if let Some(layer) = layer {
        let b = Binding { host, layer, owner };
        if b.managed_native() {
            // Last resort after *both* processes have exited. No global
            // request or stale discovery can target a successor session.
            let _lock = Signals::create(host.scope)?;
            if b.armed() && !visible(host.native) && host.valid() {
                unsafe { ShowWindowAsync(host.native, SW_SHOWNOACTIVATE) }
                    .ok()
                    .map_err(error)?;
                let start = Instant::now();
                while b.armed() && !visible(host.native) && start.elapsed() < Duration::from_secs(2)
                {
                    sleep(POLL);
                }
            }
            if host.valid() && visible(host.native) {
                b.retire();
            }
        }
    }
    let input_timeout = if host.scope == Scope::Desktop {
        Duration::from_millis(750)
    } else {
        Duration::ZERO
    };
    host_observation(host, "after", input_timeout)
}

pub(super) fn run(case: Case) -> AppResult<()> {
    let _pin = samples::executable()?;
    let mut watch = Watch::prepare(case)?;
    let label = case.name();
    if let Some(limit) = case.limit() {
        println!(
            r#"{{"trial":"listening","case":"{label}","watcher":{},"samples":"target/trial-{}","limit_ms":{}}}"#,
            id(),
            watch.token,
            limit.as_millis()
        );
    } else {
        println!(
            r#"{{"trial":"listening","case":"{label}","watcher":{},"source":"desktop","read_only":true,"limit_ms":null}}"#,
            id()
        );
    }
    let mut run = Run::default();
    let mut child = watch.spawn()?;
    // Always join our child and check recovery, including handshake failures.
    let supervised = watch.supervise(&child, &mut run);
    let stopped = watch.stop(&mut child, &mut run);
    run.sample(&child);
    // Owner exit is not guard exit. Keep the *same* handles until the
    // independent process has terminated, including on abrupt owner loss.
    let guard_exit = if let Some(guard) = &run.guard {
        let start = Instant::now();
        while !guard.set() && start.elapsed() < Duration::from_secs(6) {
            sleep(POLL);
        }
        guard.exit_code().unwrap_or(u32::MAX)
    } else {
        0
    };
    run.sample(&child);
    let failed = guard_exit != 0
        || run
            .signals
            .as_ref()
            .is_some_and(|s| s.failed.set() || !s.done.set());
    drop(run.signals.take());
    let recovery = if let Some(host) = watch.host {
        restored(host, run.layer, child.id()).and_then(|_| {
            if case == Case::Review {
                // A failed icon load can abort before points were published.
                if let Some(pair) = watch.points {
                    pair.log_review("after", host, host.native)?;
                }
                return Ok(());
            }
            watch.points.unwrap().log("after", host.native)
        })
    } else if run
        .layer
        .is_some_and(|w| unsafe { IsWindow(Some(w)) }.as_bool())
    {
        Err("样本预览尚未退出".into())
    } else {
        Ok(())
    };
    let files = watch.samples.as_ref().map(Samples::verify).transpose();
    let intact = if watch.samples.is_some() {
        files.is_ok().to_string()
    } else {
        "null".into()
    };
    run.log(label, recovery.is_ok());
    let active = watch.gate.active.set();
    let code = stopped.as_ref().copied().unwrap_or(-1);
    let expected = match case {
        Case::NoGrant => 1,
        Case::Crash => 91,
        Case::Interrupted => 92,
        Case::Stalled | Case::Obscured | Case::Paused => 1,
        _ => 0,
    };
    let ok = expected == code
        && active != matches!(case, Case::NoGrant | Case::Interrupted)
        && run.forced == (case == Case::Stalled)
        && run.emergency == (case == Case::Emergency)
        && run.paused == (case == Case::Paused)
        && watch.gate.missed.set() == (case == Case::Obscured)
        && (!run.expired || run.posted)
        && (!active || run.withdrawn.is_some())
        && (!matches!(case, Case::Deadline | Case::PrivatePreview | Case::Stalled) || run.expired)
        && !failed
        && supervised.is_ok()
        && stopped.is_ok()
        && recovery.is_ok()
        && files.is_ok();
    let status = if ok {
        "pass"
    } else if case == Case::Review
        && !active
        && recovery.is_ok()
        && supervised.as_ref().is_err_and(|e| e == review::BLOCKED)
    {
        "blocked"
    } else {
        "fail"
    };
    println!(
        r#"{{"case":"{label}","owner":{},"expected_exit":{expected},"exit":{code},"active":{active},"timer":{},"missed":{},"forced":{},"guard_exit":{guard_exit},"guard_fault":{failed},"confirmed":{},"samples_intact":{},"status":"{status}"}}"#,
        child.id(),
        run.expired,
        watch.gate.missed.set(),
        run.forced,
        recovery.is_ok(),
        intact
    );
    recovery?;
    stopped?;
    supervised?;
    files?;
    if !ok {
        return Err(format!("试验结果不符：{label}"));
    }
    Ok(())
}

#[test]
fn postflight_only_retries_transient_input_and_rechecks_ownership() {
    use NativeStatus::*;
    let timeout = Duration::from_millis(750);
    let mut input = [Capture, Menu, NoQueue, Ready].into_iter();
    assert_eq!(
        settle_input(|| input.next().unwrap(), timeout),
        (Capture, Ready)
    );
    for terminal in [Unconfirmed, LayerPresent, Interlocked, Hung] {
        let mut changed = [Capture, terminal].into_iter();
        assert_eq!(
            settle_input(|| changed.next().unwrap(), timeout),
            (Capture, terminal)
        );
    }
    let mut before = [Menu].into_iter();
    assert_eq!(
        settle_input(|| before.next().unwrap(), Duration::ZERO),
        (Menu, Menu)
    );
    assert_eq!(settle_input(|| Capture, POLL), (Capture, Capture));
}

#[test]
fn review_watchdog_requires_both_pulses_not_a_fixed_deadline() -> AppResult<()> {
    // Message-only windows owned by this test, never Explorer.
    let watcher = Mailbox::create(review::CLASS)?;
    let layer = Mailbox::create(CLASS)?;
    unsafe { SetPropW(layer.0, WATCHER, Some(HANDLE(watcher.0.0))) }.map_err(error)?;
    let guard = watcher_process(layer.0)?.unwrap();
    review::pulse(watcher.0)?;
    assert!(guard.lost(Duration::ZERO));
    review::pulse(layer.0)?;
    assert!(!guard.lost(Duration::from_secs(86_400)));
    drop(watcher);
    assert!(guard.lost(Duration::ZERO));
    Ok(())
}

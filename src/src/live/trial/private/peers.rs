//! Private fixture process -> real supervisor -> owner -> guard. The fixture
//! survives loss of the supervisor. It can observe, but never touch Desktop.
use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

const FIXTURE: &str = "ICON_LAYER_TRIAL_PRIVATE_PID";
const TOKEN: &str = "ICON_LAYER_TRIAL_PRIVATE_NONCE";
const ROLE: &str = "ICON_LAYER_TRIAL_PRIVATE_CASE";
const ACK: PCWSTR = w!("IconLayer.Trial.Private.Ack");

pub(in crate::live::trial) fn fixture_pid() -> Option<u32> {
    std::env::var(FIXTURE).ok()?.parse().ok()
}

pub(in crate::live::trial) fn token() -> AppResult<String> {
    let value = std::env::var(TOKEN).map_err(|_| "缺少夹具标识")?;
    require!(value.len() == 36 && value.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-'));
    Ok(value)
}

pub(crate) fn peer() -> AppResult<()> {
    desktop_matches(true)?;
    crate::session::isolate();
    let _pin = samples::executable()?;
    let fixture = fixture_pid().filter(|&p| p != id()).ok_or("缺少隔离进程")?;
    let parent = Kernel::sibling(fixture)?;
    let scope = Scope::Mounted(fixture);
    let host = Host::find(scope)?;
    let name = std::env::var(ROLE).map_err(|_| "缺少夹具角色")?;
    let case = [Case::Emergency, Case::Lost, Case::Dual]
        .into_iter()
        .find(|c| c.name() == name)
        .ok_or("未知夹具角色")?;
    let key = HSTRING::from(format!("{}.{}", name, token()?));
    let start = Instant::now();
    while unsafe { GetPropW(host.root, &key) }.0 as u32 != id() {
        require!(!parent.set() && start.elapsed() < START);
        sleep(POLL);
    }
    require!(host.valid() && !parent.set());
    if case == Case::Emergency {
        // Independent same-image requester. Never use the orphan fallback
        // on a different fixture or a new/unmarked list.
        let _signals = Signals::open(scope)?;
        let layer = find_child(host.view, scope.layer()).ok_or("缺少试验图层")?;
        let binding = Binding {
            host,
            layer,
            owner: pid(layer),
        };
        require!(binding.intact() && binding.armed() && _signals.ready());
        guard::request_restore(scope)
    } else {
        supervisor::run(case)
    }
}

fn launch(host: Host, case: Case) -> AppResult<(Child, String)> {
    desktop_matches(true)?;
    require!(
        crate::session::isolated()
            && host.process == id()
            && host.scope == Scope::Mounted(id())
            && host.valid()
    );
    let token = format!("{:?}", unsafe { CoCreateGuid() }.map_err(error)?);
    let mut child = Command::new(std::env::current_exe().map_err(|_| "无法定位检查程序")?)
        .arg("--check-trial-peer")
        .env(FIXTURE, id().to_string())
        .env(TOKEN, &token)
        .env(ROLE, case.name())
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|_| "辅助进程未启动")?;
    let key = HSTRING::from(format!("{}.{}", case.name(), token));
    if let Err(e) = unsafe { SetPropW(host.root, &key, Some(HANDLE(child.id() as _))) } {
        let _ = child.wait();
        return Err(error(e));
    }
    Ok((child, token))
}

pub(in crate::live::trial) fn emergency(host: Host) -> AppResult<()> {
    let (mut peer, _) = launch(host, Case::Emergency)?;
    let code = peer.wait().map_err(|_| "应急进程未退出")?.code();
    require!(code == Some(0));
    println!(
        r#"{{"case":"independent_emergency","requester":{},"exit":0,"scope":"private","status":"pass"}}"#,
        peer.id()
    );
    Ok(())
}

pub(in crate::live::trial) fn exit_watcher(host: Host, guard: u32) -> AppResult<()> {
    require!(crate::session::isolated() && host.scope == Scope::Mounted(host.process));
    unsafe { SetPropW(host.root, GUARD, Some(HANDLE(guard as _))) }.map_err(error)?;
    let start = Instant::now();
    while unsafe { GetPropW(host.root, ACK) }.0 as u32 != id() {
        require!(start.elapsed() < START);
        sleep(POLL);
    }
    std::process::exit(93)
}

pub(super) fn lost(host: Host, case: Case) -> AppResult<()> {
    let plan = Witness::plan(host)?;
    plan.log("before_watcher", host.native)?;
    let start = Instant::now();
    let (mut watcher, nonce) = launch(host, case)?;
    let inspect = (|| {
        let guard_pid = loop {
            let pid = unsafe { GetPropW(host.root, GUARD) }.0 as u32;
            if pid != 0 {
                break pid;
            }
            require!(start.elapsed() < START && !ended(&watcher));
            sleep(POLL);
        };
        let guard = Kernel::sibling(guard_pid)?;
        let layer = find_child(host.view, host.scope.layer()).ok_or("缺少试验窗口")?;
        let b = Binding {
            host,
            layer,
            owner: pid(layer),
        };
        let owner = Kernel::sibling(b.owner)?;
        let signals = Signals::open(host.scope)?;
        require!(b.armed() && b.intact() && signals.ready() && signals.settled.set());
        plan.log("active_watcher", layer)?;
        let files = Samples::bind(&nonce, false)?;
        unsafe { SetPropW(host.root, ACK, Some(HANDLE(watcher.id() as _))) }.map_err(error)?;
        Ok::<_, String>((guard, owner, b, signals, files))
    })();
    let status = watcher.wait().map_err(|_| "值守进程未退出")?;
    let watcher_ms = start.elapsed().as_millis();
    unsafe {
        let _ = RemovePropW(host.root, GUARD);
        let _ = RemovePropW(host.root, ACK);
    }
    let (guard, owner, b, signals, files) = inspect?;
    let recovery = Instant::now();
    while !(owner.set() && guard.set()) && recovery.elapsed() < START {
        sleep(POLL);
    }
    let complete = signals.done.set() && !signals.failed.set();
    drop(signals);
    supervisor::restored(host, Some(b.layer), b.owner)?;
    plan.log("after_watcher", host.native)?;
    files.verify()?;
    let owner_exit = owner.exit_code()?;
    let expected = if case == Case::Dual { 94 } else { 1 };
    let guard_exit = guard.exit_code()?;
    let ok = status.code() == Some(93) && complete && owner_exit == expected && guard_exit == 0;
    let result = if ok { "pass" } else { "fail" };
    println!(
        r#"{{"case":"{}","watcher":{},"watcher_exit":{},"watcher_exited_ms":{watcher_ms},"owner":{},"expected_owner":{expected},"owner_exit":{owner_exit},"guard_exit":{guard_exit},"done":{complete},"restored_observed_ms":{},"sample_identity":true,"status":"{result}"}}"#,
        case.name(),
        watcher.id(),
        status.code().unwrap_or(-1),
        b.owner,
        start.elapsed().as_millis()
    );
    require!(ok);
    Ok(())
}

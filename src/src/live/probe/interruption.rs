//! The harness holds the exact guard process handle before letting the
//! throw-away owner exit at a specific point in the real lease transition.
use super::*;
use std::cell::{Cell, RefCell};

pub(in crate::live) const INTERRUPTS: [&str; 5] = [
    "probe-crash-reserved",
    "probe-crash-seal",
    "probe-crash-clear",
    "probe-crash-unseal",
    "probe-crash-retired",
];
pub(super) const OBSERVE: u32 = WM_APP + 114;

thread_local! {
    static STAGE: Cell<Option<&'static str>> = const { Cell::new(None) };
    static GUARD: RefCell<Option<guard::Kernel>> = const { RefCell::new(None) };
}

pub(super) fn observe(pid: u32) -> LRESULT {
    if crate::session::isolated()
        && let Ok(handle) = guard::Kernel::sibling(pid)
    {
        GUARD.set(Some(handle));
        return LRESULT(1);
    }
    LRESULT(0)
}

pub(in crate::live) fn interrupt(stage: &str) {
    if STAGE.get() == Some(stage) {
        std::process::exit(CRASH_CODE);
    }
}

pub(super) fn exit_at(scope: Scope, layer: HWND, stage: &'static str) -> AppResult<()> {
    let session = Session::start_with(scope, layer, reveal, |s| {
        let pid = s.guard.as_ref().ok_or("缺少哨兵")?.id();
        let ack =
            unsafe { SendMessageW(s.binding.host.root, OBSERVE, Some(WPARAM(pid as _)), None) };
        require!(ack.0 == 1);
        STAGE.set(Some(stage));
        interrupt("probe-crash-reserved");
        Ok(())
    })?;
    session.shutdown()?;
    Err("未命中指定中断点".into())
}

pub(super) fn copy_and_retry(scope: Scope) -> AppResult<()> {
    use std::{
        fs::File,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };
    use windows::Win32::System::Threading::{CREATE_NO_WINDOW, EVENT_MODIFY_STATE, OpenEventW};
    let dir = crate::fixture::fresh_dir("sync-recovery-copy")?;
    let _lock = crate::snapshot::Bound::directory(&dir)?.lock_directory()?;
    let copy = dir.join("icon-layer.exe");
    let io = |_: std::io::Error| "无法建立映像副本夹具";
    let mut src = File::open(std::env::current_exe().map_err(io)?).map_err(io)?;
    let mut dst = File::create_new(&copy).map_err(io)?;
    std::io::copy(&mut src, &mut dst).map_err(io)?;
    drop(dst);
    let identity = snapshot::stamp(copy.as_os_str())
        .ok_or("无法核实副本身份")?
        .recovery_identity();
    let layer = window(LAYER, None)?;
    let session = Session::start(scope, layer.0, reveal)?;
    // Check both gates: the other file's v3 request event does not exist;
    // its actual isolated helper also refuses the harness path mismatch.
    let name = windows::core::HSTRING::from(format!(
        "Local\\RustIconLayer.v3.{}.{identity}.restore",
        scope.name()
    ));
    if let Ok(event) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &name) } {
        let _ = unsafe { CloseHandle(event) };
        return Err("映像副本可访问会话请求".into());
    }
    let helper = Command::new(&copy)
        .creation_flags(CREATE_NO_WINDOW.0)
        .args(["--watch", "probe-restore"])
        .arg(id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(io)?;
    pump_until(|| ended(&helper), "copied requester")?;
    let result = helper.wait_with_output().map_err(io)?;
    require!(
        result.status.code() == Some(1)
            && String::from_utf8_lossy(&result.stderr).contains("不是同一应用程序")
    );
    session.check()?;
    println!(r#"{{"case":"copied_requester","exit":1,"event_absent":true,"active":true}}"#);
    request("original_requester", 0)?;
    session.shutdown()?;
    drop(session);
    drop(layer);

    // A surviving image seal does not authorize ShowWindow after losing
    // the cutover marker. Simulate the host returning to visible on its own.
    let layer = window(LAYER, None)?;
    let session = Session::start(scope, layer.0, reveal)?;
    let h = session.binding.host;
    unsafe { RemovePropW(h.native, scope.cutover()) }.map_err(error)?;
    require!(session.shutdown().is_err());
    drop(session);
    request("partial_hidden", 1)?;
    require!(
        !visible(h.native)
            && h.image_owner() == Some(id())
            && marker(h.native, scope) == id() as usize
    );
    unsafe {
        let _ = ShowWindow(h.native, SW_SHOWNOACTIVATE);
        SetPropW(h.native, scope.tag(), Some(HANDLE((id() ^ 1) as _))).map_err(error)?;
    }
    request("partial_foreign", 1)?;
    require!(
        visible(h.native)
            && h.image_owner() == Some(id())
            && marker(h.native, scope) == id() as usize ^ 1
    );
    unsafe { SetPropW(h.native, scope.tag(), Some(HANDLE(id() as _))) }.map_err(error)?;
    request("partial_visible", 0)?;
    require!(h.confirmed());
    drop(layer);
    active_conflict(scope)?;
    #[cfg(target_pointer_width = "64")]
    oversized_properties(h)?;
    restart_with_markers(h)
}

fn active_conflict(scope: Scope) -> AppResult<()> {
    let layer = window(LAYER, None)?;
    let session = Session::start(scope, layer.0, reveal)?;
    let binding = session.binding;
    let h = binding.host;
    let intact = || {
        h.has_legacy_claim()
            && marker(h.native, scope) == id() as usize
            && h.image_owner() == Some(id())
            && h.cutover_mark().0 == h.native.0
            && binding.managed_layer()
    };
    unsafe { SetPropW(h.native, scope.old_tag(), Some(HANDLE(id() as _))) }.map_err(error)?;
    request("active_legacy_claim", 1)?;
    require!(intact() && !visible(h.native));
    require!(session.shutdown().is_err());
    drop(session);
    require!(intact() && !visible(h.native));
    // Even if the other claimant reveals the original, do not retire our tags.
    unsafe {
        let _ = ShowWindow(h.native, SW_SHOWNOACTIVATE);
    }
    binding.retire();
    require!(intact() && visible(h.native));
    unsafe { RemovePropW(h.native, scope.old_tag()) }.map_err(error)?;
    drop(layer);
    request("active_conflict_removed", 0)?;
    require!(h.confirmed());
    Ok(())
}

#[cfg(target_pointer_width = "64")]
fn oversized_properties(h: Host) -> AppResult<()> {
    let scope = h.scope;
    let key = guard::owner_key(h.native)?;
    let owner = HANDLE(id() as _);
    for low in [0, id()] {
        let raw = (1usize << 32) | low as usize;
        let malformed = HANDLE(raw as _);
        unsafe { SetPropW(h.native, scope.tag(), Some(malformed)) }.map_err(error)?;
        require!(guard::activate_in(scope).is_err() && marker(h.native, scope) == raw);
        unsafe {
            RemovePropW(h.native, scope.tag()).map_err(error)?;
            SetPropW(h.native, &key, Some(malformed)).map_err(error)?;
            if low != 0 {
                SetPropW(h.native, scope.tag(), Some(owner)).map_err(error)?;
            }
        }
        require!(guard::activate_in(scope).is_err() && h.image_owner().is_none());
        unsafe {
            require!(RemovePropW(h.native, &key).map_err(error)? == malformed);
            if low != 0 {
                require!(RemovePropW(h.native, scope.tag()).map_err(error)? == owner);
            }
        }
        require!(h.confirmed());
    }
    println!(r#"{{"case":"oversized_properties","zero_and_owner_refused":true}}"#);
    Ok(())
}

fn restart_with_markers(h: Host) -> AppResult<()> {
    let scope = h.scope;
    let key = guard::owner_key(h.native)?;
    let owner = HANDLE(id() as _);
    // Without the native reservation, neither remaining property proves
    // ownership. Reject before startup opens the user's stores.
    unsafe { SetPropW(h.native, &key, Some(owner)) }.map_err(error)?;
    require!(guard::activate_in(scope).is_err() && h.image_owner() == Some(id()));
    unsafe {
        RemovePropW(h.native, &key).map_err(error)?;
        SetPropW(h.native, scope.cutover(), Some(HANDLE((-1isize) as _))).map_err(error)?;
    }
    require!(guard::activate_in(scope).is_err() && h.cutover_mark().0 as isize == -1);
    unsafe {
        SetPropW(h.native, scope.cutover(), Some(HANDLE(h.native.0))).map_err(error)?;
    }
    require!(guard::activate_in(scope).is_err() && h.cutover_mark().0 == h.native.0);

    // A different installation sees the native and cutover marks but
    // cannot resolve this installation's seal, even on a visible list.
    tag(h.native, scope)?;
    require!(
        guard::activate_in(scope).is_err()
            && visible(h.native)
            && marker(h.native, scope) == id() as usize
            && h.cutover_mark().0 == h.native.0
    );
    unsafe {
        SetPropW(h.native, &key, Some(owner)).map_err(error)?;
        SetPropW(h.native, scope.old_tag(), Some(owner)).map_err(error)?;
        let _ = ShowWindow(h.native, SW_HIDE);
    }
    request("conflicting_legacy_claim", 1)?;
    require!(
        !visible(h.native)
            && marker(h.native, scope) == id() as usize
            && h.image_owner() == Some(id())
            && h.cutover_mark().0 == h.native.0
    );
    unsafe {
        RemovePropW(h.native, scope.old_tag()).map_err(error)?;
        let _ = ShowWindow(h.native, SW_SHOWNOACTIVATE);
    }
    require!(!guard::activate_in(scope)? && h.confirmed());
    println!(
        r#"{{"case":"visible_orphan_restart","unverified_refused":true,"verified_retired":true}}"#
    );
    Ok(())
}

pub(super) fn run() -> AppResult<bool> {
    let scope = Scope::Probe(id());
    let mut safe = true;
    for stage in INTERRUPTS {
        let root = window(ROOT, None)?;
        let view = window(VIEW, Some(root.0))?;
        let _native = window(LIST, Some(view.0))?;
        tag(root.0, scope)?;
        let host = Host::find(scope)?;
        let mut owner = child()?
            .arg(stage)
            .arg(id().to_string())
            .spawn()
            .map_err(|e| e.to_string())?;
        pump_until(|| ended(&owner), "interrupted owner")?;
        require!(owner.wait().map_err(|e| e.to_string())?.code() == Some(CRASH_CODE));
        let guard = GUARD.take().ok_or("未见证独立哨兵")?;
        pump_until(|| guard.set(), "interrupted guard")?;
        let guard_exit = guard.exit_code()?;
        let visible = visible(host.native);
        let retired = host.unclaimed();
        let gone = Signals::open(scope).is_err();
        let first = request("interrupted_first", 0).is_ok();
        let repeat = request("interrupted_retry", 0).is_ok();
        let layer = window(LAYER, None)?;
        submit(layer.0)?;
        let next = Session::start(scope, layer.0, reveal)
            .and_then(|s| s.shutdown())
            .is_ok();
        println!(
            r#"{{"case":"{stage}","owner_exit":{CRASH_CODE},"guard_exit":{guard_exit},"visible":{visible},"retired":{retired},"gone":{gone},"first":{first},"repeat":{repeat},"next":{next}}}"#
        );
        safe &= guard_exit == 0
            && visible
            && retired
            && gone
            && first
            && repeat
            && next
            && host.unclaimed()
            && host.clean();
    }
    Ok(safe)
}

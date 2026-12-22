//! Safe recovery exercise. Off-screen roots stay hidden; the only visible bits
//! changed belong to our test children. No Shell discovery or user data here.
use super::*;
use crate::pixels::Dib;
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Graphics::Gdi::{AC_SRC_ALPHA, BLENDFUNCTION},
    System::LibraryLoader::GetModuleHandleW,
};

pub(super) const ROOT: PCWSTR = w!("RustIconLayer.Probe.Root");
pub(super) const VIEW: PCWSTR = w!("RustIconLayer.Probe.View");
pub(super) const LIST: PCWSTR = w!("RustIconLayer.Probe.List");
pub(super) const LAYER: PCWSTR = w!("RustIconLayer.Probe.Surface");
const CRASH_CODE: i32 = 91;
const ABANDON: PCWSTR = w!("RustIconLayer.Probe.AbandonGuard");
thread_local! {
    static PARENT_MENU: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// Fault injection is a property on the private, hidden fixture only. The
// spawned test guard returns voluntarily; no process is terminated externally.
pub(super) fn abandon_guard(host: Host) -> bool {
    is_class(host.root, ROOT) && unsafe { GetPropW(host.root, ABANDON).0 as u32 == host.process }
}

fn interrupt_guard(root: HWND) -> AppResult<()> {
    unsafe { SetPropW(root, ABANDON, Some(HANDLE(id() as _))).map_err(error) }
}

fn register(classes: &[PCWSTR]) -> AppResult<()> {
    unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == interruption::OBSERVE && is_class(hwnd, ROOT) {
            return interruption::observe(w.0 as u32);
        }
        if msg == WM_CONTEXTMENU && is_class(hwnd, VIEW) {
            PARENT_MENU.set(PARENT_MENU.get() + 1);
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    unsafe {
        for &class in classes {
            let wc = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                lpfnWndProc: Some(procedure),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(error(windows::core::Error::from_thread()));
            }
        }
    }
    Ok(())
}

pub(super) struct Window(HWND);

pub(super) fn cover(rect: crate::model::Rect) -> AppResult<Window> {
    if !crate::session::isolated() {
        return Err("遮挡仅限私有夹具".into());
    }
    let popup = window(ROOT, None)?;
    unsafe {
        SetWindowPos(
            popup.0,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        )
    }
    .map_err(error)?;
    Ok(popup)
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

fn window(class: PCWSTR, parent: Option<HWND>) -> AppResult<Window> {
    let (style, pos) = if parent.is_some() {
        (WS_CHILD | WS_VISIBLE, 0)
    } else {
        (WS_POPUP, -32_000)
    };
    // PCWSTR constants in different codegen units need not share storage.
    let ex = if unsafe { class.as_wide() == LAYER.as_wide() } {
        WS_EX_LAYERED | WS_EX_TOOLWINDOW
    } else {
        WINDOW_EX_STYLE(0)
    };
    unsafe {
        CreateWindowExW(
            ex,
            class,
            None,
            style,
            pos,
            pos,
            64,
            64,
            parent,
            None,
            Some(GetModuleHandleW(None).map_err(error)?.into()),
            None,
        )
        .map(Window)
        .map_err(error)
    }
}

fn submit(layer: HWND) -> AppResult<()> {
    let mut dib = Dib::new(64, 64)?;
    dib.pixels().fill(0x01000000);
    let blend = BLENDFUNCTION {
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    unsafe {
        UpdateLayeredWindow(
            layer,
            None,
            Some(&layer_destination(
                layer,
                POINT {
                    x: -32_000,
                    y: -32_000,
                },
            )?),
            Some(&SIZE { cx: 64, cy: 64 }),
            Some(dib.dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
        .map_err(error)?;
        let mut rect = RECT::default();
        GetWindowRect(layer, &mut rect).map_err(error)?;
        if (rect.left, rect.top) != (-32_000, -32_000) {
            return Err(format!(
                "ULW destination moved: {}, {}",
                rect.left, rect.top
            ));
        }
        Ok(())
    }
}

fn pump_until(done: impl Fn() -> bool, reason: &str) -> AppResult<()> {
    let limit = Instant::now() + Duration::from_secs(10);
    while !done() {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        if Instant::now() > limit {
            return Err(format!("隔离检查超时: {reason}"));
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

// This process alone exits, without running Rust destructors. Its test host
// survives in the harness and can therefore observe the guard's actual work.
pub(super) fn crash(scope: Scope, role: &str) -> AppResult<()> {
    register(&[LAYER])?;
    let layer = window(LAYER, None)?;
    submit(layer.0)?;
    if let Some(stage) = INTERRUPTS.iter().find(|&&s| s == role) {
        return interruption::exit_at(scope, layer.0, stage);
    }
    if role == "probe-crash-timeout" {
        // After hiding the list, the UI thread stops before completing
        // cutover and eventually exits without dropping the session.
        Session::start(scope, layer.0, |_| {
            let signals = Signals::open(scope)?;
            let start = Instant::now();
            if guard::request_restore(scope).is_err()
                && start.elapsed() >= Duration::from_millis(4900)
                && !signals.done.set()
                && !signals.failed.set()
            {
                std::process::exit(CRASH_CODE);
            }
            Err("不应在就绪前确认恢复或撤销保护".into())
        })?;
        return Err("预期进程中断".into());
    }
    let show: fn(HWND) -> AppResult<()> = if role == "probe-crash-start" {
        |_| std::process::exit(CRASH_CODE)
    } else {
        reveal
    };
    let session = Session::start(scope, layer.0, show)?;
    submit(layer.0)?;
    session.check()?;
    std::process::exit(CRASH_CODE);
}

pub(super) fn owner_loop(scope: Scope) -> AppResult<()> {
    crate::session::isolate();
    register(&[LAYER])?;
    let layer = window(LAYER, None)?;
    submit(layer.0)?;
    // The real timer, GetMessage and shutdown paths live on an owned hidden
    // preview. Its data source never points to a desktop directory.
    let (_samples, items) = crate::fixture::Samples::create()?;
    let carrier = crate::window::Window::new(items, false)?;
    let session = Session::start(scope, layer.0, reveal)?;
    carrier
        .run_session(Some(session))
        .map_err(|e| format!("probe_owner_error: {e}"))
}

macro_rules! require {
    ($test:expr) => {
        if !$test {
            return Err(format!("{}:{}: {}", file!(), line!(), stringify!($test)));
        }
    };
}

// Run the same request as --restore, but the child can only discover
// this executable's hidden probe class and the explicitly tagged root.
fn start_request() -> AppResult<Child> {
    child()?
        .arg("probe-restore")
        .arg(id().to_string())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())
}

fn request(case: &str, expected: i32) -> AppResult<()> {
    finish_request(start_request()?, case, expected)
}

fn finish_request(mut helper: Child, case: &str, expected: i32) -> AppResult<()> {
    use std::io::Read;
    pump_until(|| ended(&helper), case)?;
    let status = helper.wait().map_err(|e| e.to_string())?;
    let mut diagnostics = String::new();
    helper
        .stderr
        .take()
        .ok_or("缺少子进程回执")?
        .read_to_string(&mut diagnostics)
        .map_err(|e| e.to_string())?;
    let actual = status.code().ok_or("缺少恢复退出码")?;
    println!(
        r#"{{"scope":"hidden_probe","case":"{case}","expected_exit":{expected},"actual_exit":{actual}}}"#
    );
    require!(actual == expected);
    require!(if expected == 0 {
        diagnostics.is_empty()
    } else {
        diagnostics.contains("probe_restore_unconfirmed:")
    });
    Ok(())
}

fn loop_outcomes(scope: Scope, host: Host) -> AppResult<()> {
    use std::io::Read;
    for (case, expected) in [
        ("external_stop", 0),
        ("guard_abandoned", 1),
        ("host_hidden", 1),
    ] {
        let mut worker = child()?
            .arg("probe-loop")
            .arg(id().to_string())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        pump_until(
            || ended(&worker) || Signals::open(scope).is_ok_and(|s| s.settled.set()),
            "message loop startup",
        )?;
        require!(!ended(&worker) && !visible(host.native));
        require!(marker(host.native, scope) == worker.id() as usize);
        match case {
            "external_stop" => request("external_stop_requester", 0)?,
            "guard_abandoned" => interrupt_guard(host.root)?,
            "host_hidden" => unsafe {
                let _ = ShowWindow(host.view, SW_HIDE);
            },
            _ => unreachable!(),
        }
        pump_until(|| ended(&worker), case)?;
        let status = worker.wait().map_err(|e| e.to_string())?;
        let actual = status.code().ok_or("缺少消息循环退出码")?;
        let mut diagnostics = String::new();
        worker
            .stderr
            .take()
            .ok_or("缺少消息循环结果")?
            .read_to_string(&mut diagnostics)
            .map_err(|e| e.to_string())?;
        println!(
            r#"{{"scope":"owner_message_loop","case":"{case}","expected_exit":{expected},"actual_exit":{actual},"native_visible":{}}}"#,
            visible(host.native)
        );
        require!(actual == expected && visible(host.native));
        require!(diagnostics.contains("probe_owner_error:") == (expected != 0));
        require!(marker(host.native, scope) == 0);
        require!(find_child(host.view, LAYER).is_none());
        if case == "guard_abandoned" {
            unsafe {
                RemovePropW(host.root, ABANDON).map_err(error)?;
            }
        }
        if case == "host_hidden" {
            require!(!visible(host.view));
            unsafe {
                let _ = ShowWindow(host.view, SW_SHOWNOACTIVATE);
            }
        }
        require!(host.clean());
        drop(Signals::create(scope)?);
    }
    Ok(())
}

// The simulated shell needs its own pumping UI thread. The supervisor
// itself must stay responsive even when an attached owner stops dispatching.
pub(super) fn trial_host(cases: fn() -> AppResult<()>) -> AppResult<()> {
    if !crate::session::isolated() {
        return Err("需要隔离宿主".into());
    }
    register(&[ROOT, VIEW, LIST])?;
    let root = window(ROOT, None)?;
    let view = window(VIEW, Some(root.0))?;
    let native = window(LIST, Some(view.0))?;
    let r = crate::screens::Layout::physical()?.bounds;
    for hwnd in [native.0, view.0, root.0] {
        let (x, y) = if hwnd == root.0 {
            (r.left, r.top)
        } else {
            (0, 0)
        };
        unsafe {
            SetWindowPos(
                hwnd,
                Some(HWND_TOP),
                x,
                y,
                r.right - r.left,
                r.bottom - r.top,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )
        }
        .map_err(error)?;
    }
    let worker = thread::spawn(move || {
        crate::session::isolate();
        cases()
    });
    while !worker.is_finished() {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
    let result = worker.join().map_err(|_| "试验值守线程异常")?;
    if PARENT_MENU.take() != 0 {
        return Err("菜单被转发给模拟宿主".into());
    }
    result
}

pub fn check_recovery() -> AppResult<()> {
    register(&[ROOT, VIEW, LIST, LAYER])?;
    let scope = Scope::Probe(id());
    let root = window(ROOT, None)?;
    let view = window(VIEW, Some(root.0))?;
    let native = window(LIST, Some(view.0))?;
    require!(!visible(root.0) && visible(native.0));
    tag(root.0, scope)?;
    require!(!guard::activate_in(scope)?);
    {
        let _other_build = guard::Kernel::event(scope, "interlock", true)?;
        require!(guard::activate_in(scope).is_err() && visible(native.0));
    }
    request("already_visible", 0)?;
    let mut safe = true;
    {
        use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        let name = windows::core::HSTRING::from(format!(
            "Local\\RustIconLayer.v1.{}.restore",
            scope.name()
        ));
        unsafe {
            let legacy = OpenEventW(EVENT_MODIFY_STATE, false, &name).map_err(error)?;
            SetEvent(legacy).map_err(error)?;
            CloseHandle(legacy).map_err(error)?;
        }
        let ignored = session.check().is_ok();
        println!(
            r#"{{"case":"legacy_signal","expected_ignored":true,"actual_ignored":{ignored}}}"#
        );
        safe &= ignored;
        session.shutdown()?;
    }
    request("legacy_finished", 0)?;
    interruption::copy_and_retry(scope)?;
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        let foreign = id() ^ 1;
        unsafe { SetPropW(native.0, scope.tag(), Some(HANDLE(foreign as _))) }.map_err(error)?;
        require!(guard::activate_in(scope).is_err());
        request("foreign_owner_active", 1)?;
        let failed = session.shutdown().is_err();
        let still_hidden = !visible(native.0);
        println!(
            r#"{{"case":"foreign_owner_active_state","failed":{failed},"still_hidden":{still_hidden}}}"#
        );
        safe &= failed && still_hidden;
        drop(session);
        let refused = request("foreign_owner_orphan", 1).is_ok();
        let untouched = !visible(native.0)
            && marker(native.0, scope) == foreign as usize
            && Host::find(scope)?.cutover_mark().0 == native.0.0;
        println!(
            r#"{{"case":"foreign_owner_retry","expected_untouched":true,"actual_untouched":{untouched}}}"#
        );
        safe &= refused && untouched;
        if untouched {
            unsafe { SetPropW(native.0, scope.tag(), Some(HANDLE(id() as _))) }.map_err(error)?;
            let key = guard::owner_key(native.0)?;
            let owner = unsafe { RemovePropW(native.0, &key) }.map_err(error)?;
            require!(owner.0 as u32 == id());
            request("orphan_without_image_seal", 1)?;
            require!(
                !visible(native.0)
                    && marker(native.0, scope) == id() as usize
                    && Host::find(scope)?.cutover_mark().0 == native.0.0
            );
            unsafe { SetPropW(native.0, &key, Some(owner)) }.map_err(error)?;
            request("original_owner_orphan", 0)?;
        }
        require!(visible(native.0) && marker(native.0, scope) == 0);
    }
    {
        let layer = window(LAYER, None)?;
        let attempt = Session::start_with(scope, layer.0, reveal, |_| {
            unsafe {
                let _ = ShowWindow(view.0, SW_HIDE);
            }
            Err("injected frame abort".into())
        });
        let reason = attempt.err().ok_or("未中断首帧")?;
        let message = reason.to_string();
        let both = matches!(reason, Stop::Unconfirmed { cause: Some(_), .. })
            && message.contains("injected frame abort")
            && message.contains("未能确认原图标层恢复");
        println!(r#"{{"case":"startup_two_faults","expected_both":true,"actual_both":{both}}}"#);
        safe &= both;
        require!(!visible(view.0) && visible(native.0) && !visible(layer.0));
        unsafe {
            let _ = ShowWindow(view.0, SW_SHOWNOACTIVATE);
        }
    }
    {
        let layer = window(LAYER, None)?;
        submit(layer.0)?;
        let attempt = Session::start_with(scope, layer.0, reveal, |_| {
            // External hide between the initial eligibility check and cutover.
            unsafe {
                let _ = ShowWindow(native.0, SW_HIDE);
            }
            Err("pre-cutover abort".into())
        });
        let hidden = !visible(native.0);
        println!(
            r#"{{"case":"external_hide_before_cutover","expected_hidden":true,"actual_hidden":{hidden}}}"#
        );
        require!(attempt.is_err() && hidden && !visible(layer.0) && marker(native.0, scope) == 0);
        unsafe {
            let _ = ShowWindow(native.0, SW_SHOWNOACTIVATE);
        }
    }
    {
        let layer = window(LAYER, None)?;
        let mut observed = false;
        let mut pending = None;
        let attempt = Session::start_with(scope, layer.0, reveal, |owner| {
            let signals = &owner.signals;
            pending = Some(start_request()?);
            pump_until(|| signals.stopping.set(), "guard stop acknowledgement")?;
            observed = !signals.settled.set()
                && !signals.done.set()
                && !signals.failed.set()
                && pending.as_ref().is_some_and(|child| !ended(child));
            Ok(())
        });
        finish_request(pending.ok_or("未进入切换窗口")?, "stop_during_start", 0)?;
        println!(
            r#"{{"case":"stop_before_hide","premature_success":{},"native_visible":{},"layer_visible":{}}}"#,
            !observed,
            visible(native.0),
            visible(layer.0)
        );
        require!(attempt.is_err() && observed);
        require!(visible(native.0) && !visible(layer.0) && marker(native.0, scope) == 0);
        request("startup_aborted", 0)?;
    }
    {
        // Let the first requester actually time out after the last stop
        // check. Then resume the owner at the original SW_HIDE call.
        let layer = window(LAYER, None)?;
        let mut pinned = false;
        let attempt = Session::start_with(scope, layer.0, reveal, |owner| {
            let started = Instant::now();
            request("requester_timeout", 1)?;
            let alive = owner.guard.as_ref().is_some_and(|child| !ended(child));
            let tagged = owner.binding.managed_native();
            let elapsed = started.elapsed().as_millis();
            let signals = &owner.signals;
            pinned = alive
                && tagged
                && elapsed >= 4_900
                && signals.stopping.set()
                && !signals.settled.set()
                && !signals.done.set()
                && !signals.failed.set();
            println!(
                r#"{{"case":"pause_before_hide","elapsed_ms":{elapsed},"guard_alive":{alive},"native_tagged":{tagged}}}"#
            );
            Ok(())
        });
        println!(
            r#"{{"case":"resume_before_hide","native_visible":{},"layer_visible":{}}}"#,
            visible(native.0),
            visible(layer.0)
        );
        require!(attempt.is_err() && pinned);
        require!(visible(native.0) && !visible(layer.0) && marker(native.0, scope) == 0);
        require!(Signals::open(scope).is_err());
        request("retry_after_timeout", 0)?;
        drop(Signals::create(scope)?);
    }
    {
        let layer = window(LAYER, None)?;
        unsafe {
            let _ = ShowWindow(native.0, SW_HIDE);
        }
        require!(Session::start(scope, layer.0, reveal).is_err());
        require!(guard::activate_in(scope).is_err());
        request("unmarked_prehidden", 1)?;
        require!(!visible(native.0) && !visible(layer.0) && marker(native.0, scope) == 0);
        unsafe {
            let _ = ShowWindow(native.0, SW_SHOWNOACTIVATE);
        }
    }
    println!("PASS recovery: refuse pre-hidden native list; restore ignores unmarked windows");
    {
        let layer = window(LAYER, None)?;
        interrupt_guard(root.0)?;
        require!(Session::start(scope, layer.0, reveal).is_err());
        unsafe {
            RemovePropW(root.0, ABANDON).map_err(error)?;
        }
        require!(visible(native.0) && marker(native.0, scope) == 0 && !visible(layer.0));
    }
    println!("PASS recovery: guard exited before ready; original layer retained");
    {
        let layer = window(LAYER, None)?;
        submit(layer.0)?;
        let attempt = Session::start(scope, layer.0, |_| Err("injected reveal failure".into()));
        require!(attempt.err().as_deref() == Some("injected reveal failure"));
        require!(visible(native.0) && marker(native.0, scope) == 0 && !visible(layer.0));
    }
    println!("PASS recovery: after-hide startup failure rolled back");
    {
        let layer = window(LAYER, None)?;
        submit(layer.0)?;
        let session = Session::start(scope, layer.0, reveal)?;
        submit(layer.0)?;
        require!(visible(layer.0) && !visible(native.0) && !visible(root.0));
        require!(Signals::create(scope).is_err());
        require!(guard::activate_in(scope)?);
        let mut msg = MSG::default();
        let open = trial::tray::OPEN_SETTINGS;
        require!(unsafe { PeekMessageW(&mut msg, Some(layer.0), open, open, PM_REMOVE) }.as_bool());
        require!(msg.hwnd == layer.0 && msg.message == open);
        session.check()?;
        println!(r#"{{"case":"second_launch","settings":true,"same_session":true}}"#);
        let duplicate = window(LAYER, None)?;
        require!(Session::start(scope, duplicate.0, reveal).is_err() && !visible(duplicate.0));
        session.shutdown()?;
        session.shutdown()?;
        {
            use windows::Win32::UI::Input::KeyboardAndMouse::{
                GetCapture, ReleaseCapture, SetCapture,
            };
            // A hidden window is not necessarily an idle window. Inject a
            // leftover capture on our own thread and query the guard's gate.
            unsafe {
                SetCapture(layer.0);
            }
            require!(unsafe { GetCapture() } == layer.0 && !session.binding.quiet());
            safe &= request("retry_while_hidden_capture", 1).is_ok();
            unsafe { ReleaseCapture() }.map_err(error)?;
            require!(session.binding.quiet());
            request("retry_after_hidden_capture", 0)?;
            println!(
                r#"{{"case":"hidden_capture","confirmed_while_captured":false,"confirmed_after_release":true}}"#
            );
        }
        drop(session);
        require!(visible(native.0) && marker(native.0, scope) == 0 && !visible(layer.0));
    }
    println!("PASS recovery: layered child ULW at (-32000,-32000), exclusive session, normal exit");
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        request("while_active", 0)?;
        require!(session.check().is_err() && visible(native.0) && !visible(layer.0));
        request("repeat_while_owner_alive", 0)?;
        session.shutdown()?;
    }
    request("repeat_after_owner_exit", 0)?;
    println!("PASS recovery: out-of-band restore while owner session still alive");
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        interrupt_guard(root.0)?;
        pump_until(|| session.guard.as_ref().is_some_and(ended), "guard exit")?;
        unsafe {
            RemovePropW(root.0, ABANDON).map_err(error)?;
        }
        require!(session.check().is_err() && !visible(native.0) && visible(layer.0));
        drop(session);
        require!(visible(native.0) && marker(native.0, scope) == 0 && !visible(layer.0));
    }
    println!("PASS recovery: guard lost after cutover; owner restored native list");
    loop_outcomes(scope, Host::find(scope)?)?;
    for role in ["probe-crash-start", "probe-crash", "probe-crash-timeout"] {
        let mut owner = child()?
            .arg(role)
            .arg(id().to_string())
            .spawn()
            .map_err(|e| e.to_string())?;
        pump_until(|| ended(&owner), "crash owner")?;
        require!(owner.wait().map_err(|e| e.to_string())?.code() == Some(CRASH_CODE));
        pump_until(
            || visible(native.0) && marker(native.0, scope) == 0 && Signals::open(scope).is_err(),
            "orphan restore",
        )?;
        println!(
            r#"{{"case":"{role}","owner_exit":{CRASH_CODE},"native_visible":true,"guard_gone":true}}"#
        );
        request("after_abrupt_exit", 0)?;
    }
    println!("PASS recovery: process exit without Drop; independent guard restored surviving host");
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        unsafe {
            let _ = ShowWindow(view.0, SW_HIDE);
        }
        request("hidden_parent", 1)?;
        let reason = session.shutdown().err().ok_or("原宿主隐藏时报告恢复成功")?;
        require!(reason == "恢复哨兵异常退出：1");
        println!(r#"{{"case":"guard_unconfirmed","expected_exit":1,"actual_exit":1}}"#);
        require!(!visible(view.0) && visible(native.0) && !visible(layer.0));
        require!(marker(native.0, scope) == 0);
        unsafe {
            let _ = ShowWindow(view.0, SW_SHOWNOACTIVATE);
        }
    }
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        unsafe {
            RemovePropW(native.0, scope.tag()).map_err(error)?;
        }
        request("lost_native_mark", 1)?;
        require!(session.shutdown().is_err() && !visible(native.0) && !visible(layer.0));
        unsafe {
            RemovePropW(native.0, scope.cutover()).map_err(error)?;
            RemovePropW(native.0, &guard::owner_key(native.0)?).map_err(error)?;
            let _ = ShowWindow(native.0, SW_SHOWNOACTIVATE);
        }
    }
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        unsafe {
            SetParent(native.0, Some(root.0)).map_err(error)?;
        }
        let replacement = window(LIST, Some(view.0))?;
        unsafe {
            let _ = ShowWindow(replacement.0, SW_HIDE);
        }
        require!(session.check().is_err());
        pump_until(
            || !visible(layer.0) && visible(native.0),
            "surviving old list",
        )?;
        require!(session.shutdown().is_err());
        drop(session);
        require!(marker(native.0, scope) == 0 && !visible(replacement.0));
        drop(replacement);
        unsafe {
            SetParent(native.0, Some(view.0)).map_err(error)?;
        }
    }
    println!("PASS recovery: moved original list restored without exposing its replacement");
    {
        let layer = window(LAYER, None)?;
        let session = Session::start(scope, layer.0, reveal)?;
        drop(native);
        let replacement = window(LIST, Some(view.0))?;
        unsafe {
            let _ = ShowWindow(replacement.0, SW_HIDE);
        }
        require!(session.check().is_err());
        pump_until(|| !visible(layer.0), "host replacement")?;
        request("replacement_hidden", 1)?;
        require!(session.shutdown().is_err());
        drop(session);
        require!(!visible(replacement.0) && marker(replacement.0, scope) == 0);
        tag(replacement.0, scope)?;
        request("stale_owner_without_cutover", 1)?;
        require!(!visible(replacement.0) && marker(replacement.0, scope) == id() as usize);
        unsafe {
            let _ = ShowWindow(replacement.0, SW_SHOWNOACTIVATE);
        }
        let orphan = Binding {
            host: Host::find(scope)?,
            owner: id(),
            layer: HWND::default(),
        };
        orphan.arm()?;
        unsafe {
            let _ = ShowWindow(replacement.0, SW_HIDE);
        }
        request("tagged_orphan", 0)?;
        require!(visible(replacement.0) && marker(replacement.0, scope) == 0);
        request("repeat_orphan", 0)?;
        tag(replacement.0, scope)?;
        orphan.arm()?;
        unsafe {
            let _ = ShowWindow(replacement.0, SW_HIDE);
        }
        // Explorer normally owns the list on a different thread. Keep the
        // fixture owner pumping so the asynchronous reveal can be delivered.
        let restart = thread::spawn(move || guard::activate_in(scope));
        pump_until(|| restart.is_finished(), "restart after orphan")?;
        require!(!restart.join().map_err(|_| "重新启动检查失败")?? && orphan.host.confirmed());
        println!(r#"{{"case":"restart_after_orphan","native":true,"ready":true}}"#);
    }
    println!("PASS recovery: replaced host ignored; stale tagged list restored");
    drop(Signals::create(scope)?);
    println!(r#"{{"scope":"hidden_probe","real_desktop":false,"session_lock_released":true}}"#);
    drop(view);
    drop(root);
    safe &= interruption::run()?;
    mounted::run()?;
    require!(safe);
    Ok(())
}

mod interruption;
mod mounted;
pub(super) use interruption::{INTERRUPTS, interrupt};

/// Exercise startup refusal and the real shutdown lease without ever using
/// the desktop scope. The carrier is a separate, file-backed preview HWND.
pub(crate) fn capacity_host<T>(
    before: impl FnOnce() -> AppResult<T>,
    exercise: impl FnOnce(Session, T) -> AppResult<()>,
) -> AppResult<()> {
    register(&[ROOT, VIEW, LIST, LAYER])?;
    let scope = Scope::Probe(id());
    let root = window(ROOT, None)?;
    let view = window(VIEW, Some(root.0))?;
    let native = window(LIST, Some(view.0))?;
    let layer = window(LAYER, None)?;
    let clean = || {
        !visible(root.0)
            && visible(native.0)
            && !visible(layer.0)
            && marker(native.0, scope) == 0
            && marker(layer.0, scope) == 0
    };
    require!(clean());
    let carrier = before()?;
    require!(clean());
    submit(layer.0)?;
    let session = Session::start(scope, layer.0, reveal)?;
    require!(!visible(native.0) && visible(layer.0));
    let result = exercise(session, carrier);
    require!(clean());
    println!(r#"{{"capacity":"probe_host","native":true,"layer":false,"tags":0}}"#);
    result
}

/// Join a test popup to a real recovery lease on a private hidden host.
/// The modal probe hides only this layer and must abort without a command.
pub fn modal_host(
    exercise: impl FnOnce(std::rc::Rc<Session>, HWND) -> AppResult<()>,
) -> AppResult<()> {
    register(&[ROOT, VIEW, LIST, LAYER])?;
    let root = window(ROOT, None)?;
    let view = window(VIEW, Some(root.0))?;
    let native = window(LIST, Some(view.0))?;
    let layer = window(LAYER, None)?;
    let session = std::rc::Rc::new(Session::start(Scope::Probe(id()), layer.0, reveal)?);
    exercise(session.clone(), layer.0)?;
    require!(session.check().is_err() && !visible(layer.0));
    drop(session);
    require!(visible(native.0) && marker(native.0, Scope::Probe(id())) == 0);
    println!(
        "PASS modal: hidden probe layer interrupted the menu, restored only the simulated host"
    );
    Ok(())
}

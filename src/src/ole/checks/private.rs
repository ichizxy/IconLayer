//! Run modal OLE/menu probes away from the input desktop. CreateDesktop is
//! confined to a new STA. No SwitchDesktop, cursor movement or global input.
use super::*;
use windows::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::core::{BOOL, HRESULT, implement};

// Inject the host fault from *inside* the system DoDragDrop loop, not
// before it. Test the production IDropSource with a held button and release;
// the wrapper itself never authorizes delivery, even on a regression.
#[implement(IDropSource)]
struct RecoveryDrag {
    inner: IDropSource,
    native: HWND,
    held: bool,
    observed: Rc<Cell<Option<HRESULT>>>,
}

impl IDropSource_Impl for RecoveryDrag_Impl {
    fn QueryContinueDrag(&self, _: BOOL, _: MODIFIERKEYS_FLAGS) -> HRESULT {
        unsafe {
            let _ = ShowWindow(self.native, SW_SHOWNOACTIVATE);
            let buttons = if self.held { MK_LBUTTON } else { NONE };
            self.observed
                .set(Some(self.inner.QueryContinueDrag(false, buttons)));
        }
        DRAGDROP_S_CANCEL
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

impl Controller {
    pub(crate) fn check_recovery_drag(
        &self,
        name: OsString,
        native: HWND,
        held: bool,
    ) -> AppResult<()> {
        require!(crate::session::isolated());
        let observed = Rc::new(Cell::new(None));
        let drag = self.prepare(&[name], false)?;
        let source: IDropSource = RecoveryDrag {
            inner: drag.source.clone(),
            native,
            held,
            observed: observed.clone(),
        }
        .into();
        let mut effect = DROPEFFECT_NONE;
        // No physical input arrives on this desktop. Wake the OLE loop
        // through this STA's queue. The adapter explicitly passes false
        // for Escape to both production checks, so Escape cannot pass them.
        unsafe {
            PostThreadMessageW(
                GetCurrentThreadId(),
                WM_KEYDOWN,
                WPARAM(VK_ESCAPE.0 as usize),
                LPARAM(0),
            )
        }
        .map_err(shell::error)?;
        println!(
            r#"{{"case":"nested_DoDragDrop","event":"enter","wake":"sta_queue","source_escape":false}}"#
        );
        let status = unsafe { DoDragDrop(&drag.data, &source, drag.allowed, &mut effect) };
        drop(source);
        drop(drag);
        let first = observed.get().ok_or("未进入 OLE 源回调")?;
        println!(
            r#"{{"case":"nested_DoDragDrop","expected":"cancel","status_hr":{},"first_held":{held},"first_hr":{},"effect":{}}}"#,
            status.0, first.0, effect.0
        );
        require!(status == DRAGDROP_S_CANCEL && effect == DROPEFFECT_NONE);
        require!(first == DRAGDROP_S_CANCEL && !self.active());
        Ok(())
    }
}

pub(super) fn run(paths: &[OsString], root: &Path, log: &mut File) -> AppResult<()> {
    let paths = paths.to_vec();
    let dest = folder(root, "right-cancel")?;
    let worker = std::thread::spawn(move || -> AppResult<_> {
        let name = HSTRING::from(format!(
            "OleFixture-{:?}",
            unsafe { CoCreateGuid() }.map_err(shell::error)?
        ));
        let flags = DESKTOP_CREATEWINDOW.0
            | DESKTOP_CREATEMENU.0
            | DESKTOP_READOBJECTS.0
            | DESKTOP_WRITEOBJECTS.0
            | DESKTOP_ENUMERATE.0;
        let desktop =
            unsafe { CreateDesktopW(&name, None, None, DESKTOP_CONTROL_FLAGS(0), flags, None) }
                .map_err(shell::error)?;
        let result = unsafe { SetThreadDesktop(desktop) }
            .map_err(shell::error)
            .and_then(|()| exercise(&paths, &dest));
        // CloseDesktop requires this thread to have detached first.
        Ok((desktop.0 as usize, result))
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    while !worker.is_finished() {
        if Instant::now() > deadline {
            return Err("私有 OLE 消息循环超时".into());
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let (desktop, result) = worker.join().map_err(|_| "私有 OLE 线程失败")??;
    unsafe { CloseDesktop(HDESK(desktop as _)) }.map_err(shell::error)?;
    result?;
    record(
        log,
        "right-drag",
        "private STA: native menu observed, cancelled; destination empty",
    )?;
    record(
        log,
        "queued-release",
        "private STA queue: start MOVE -> UP, one layout commit; other window, key and gesture preserved",
    )?;
    record(
        log,
        "queued-cancel",
        "private STA queue: MOVE -> [Shift/system key ->] Esc -> UP, prefix retained, cancellation contained, fresh Escape preserved",
    )?;
    record(
        log,
        "button-up-binding",
        "private STA: queued key prefix delivered in order, Esc cancelled, Ctrl/Shift controls copied once",
    )?;
    record(
        log,
        "DoDragDrop",
        "private STA: registered surface, coalesced release, OLE Esc + capture released",
    )
}

thread_local! {
    static CANCELLED: Cell<bool> = const { Cell::new(false) };
    static KEYS: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn observe_keys(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
        KEYS.with_borrow_mut(|keys| keys.push((msg, w.0)));
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

unsafe extern "system" fn cancel_menu(_: HWND, _: u32, _: usize, _: u32) {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut gui).is_ok()
            && gui.flags.contains(GUI_INMENUMODE)
            && EndMenu().is_ok()
        {
            CANCELLED.set(true);
        }
    }
}

fn exercise(paths: &[OsString], dest: &Path) -> AppResult<()> {
    let _apartment = shell::Apartment::enter()?;
    let probe = Probe::new()?;
    let c = &probe.controller;
    let hwnd = c.0.hwnd;
    let drag = c.prepare(paths, true)?;
    require!(probe.enter(dest, &drag.data, MK_RBUTTON)? != DROPEFFECT_NONE);
    require!(probe.over(MK_RBUTTON)? != DROPEFFECT_NONE);
    let timer = unsafe { SetTimer(Some(hwnd), 19, 25, Some(cancel_menu)) };
    require!(timer != 0);
    let effect = probe.release(&drag.data, NONE);
    unsafe { KillTimer(Some(hwnd), timer) }.map_err(shell::error)?;
    println!(
        "private menu cancelled={}, result={effect:?}",
        CANCELLED.get()
    );
    require!(effect? == DROPEFFECT_NONE && CANCELLED.get());
    require!(fs::read_dir(dest).map_err(io)?.next().is_none());
    drop(drag);

    probe.site.layout_only.set(true);
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        )
        .map_err(shell::error)?;
        require!(WindowFromPoint(POINT::default()) == hwnd);
        let cursor = GetCursorPos(&mut POINT::default()).map_err(|error| error.code());
        println!("private GetCursorPos={cursor:?}; no physical pointer injection");
        let top_left = Point {
            x: -GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: -GetSystemMetrics(SM_YVIRTUALSCREEN),
        };
        c.release_here(paths, false, top_left, NONE)?;
        require!(probe.site.commits.get() == 1);

        queued_release(&probe, paths, dest)?;
        release_during_binding(&probe, paths, top_left, dest)?;
        probe.site.layout_only.set(true);
        // On this non-input desktop the loop has no physical input. Only
        // post Escape to this fixture's own queue; never simulate a mouse.
        let drag = c.prepare(paths, false)?;
        PostThreadMessageW(
            GetCurrentThreadId(),
            WM_KEYDOWN,
            WPARAM(VK_ESCAPE.0 as usize),
            LPARAM(0),
        )
        .map_err(shell::error)?;
        let mut effect = DROPEFFECT_NONE;
        let status = DoDragDrop(&drag.data, &drag.source, drag.allowed, &mut effect);
        println!("private DoDragDrop Escape: {status:?}");
        require!(status == DRAGDROP_S_CANCEL && probe.site.commits.get() == 2);
        require!(windows::Win32::UI::Input::KeyboardAndMouse::GetCapture().is_invalid());
    }
    Ok(())
}

// Exercise the other entry: no pending mouse-up, because the gesture
// crossed the threshold in the button-up handler itself.
fn release_during_binding(
    probe: &Probe,
    paths: &[OsString],
    point: Point,
    dest: &Path,
) -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, VK_A, VK_CONTROL, VK_SHIFT};
    let c = &probe.controller;
    let hwnd = c.0.hwnd;
    let initial = probe.site.commits.get();
    let stamps = || paths.iter().map(|p| snapshot::stamp(p)).collect::<Vec<_>>();
    let before = stamps();
    let root = dest.parent().ok_or("缺少快速投放夹具")?;
    probe.site.layout_only.set(false);
    let other = Probe::new()?;
    let other_hwnd = other.controller.0.hwnd;
    require!(unsafe { SetWindowSubclass(hwnd, Some(observe_keys), 1, 0) }.as_bool());
    for (label, down, up, lead, cancel) in [
        ("direct-esc", WM_KEYDOWN, WM_KEYUP, None, true),
        ("shift-esc", WM_KEYDOWN, WM_KEYUP, Some(VK_SHIFT), true),
        ("sys-esc", WM_SYSKEYDOWN, WM_SYSKEYUP, Some(VK_A), true),
        ("ctrl-only", WM_KEYDOWN, WM_KEYUP, Some(VK_CONTROL), false),
        ("shift-only", WM_KEYDOWN, WM_KEYUP, Some(VK_SHIFT), false),
        ("coalesced", WM_KEYDOWN, WM_KEYUP, None, false),
    ] {
        let directory = folder(root, label)?;
        probe
            .site
            .item
            .replace(Hit::Shell(directory.clone().into()));
        let esc = VK_ESCAPE.0 as usize;
        let ordered = lead
            .map(|key| vec![(down, key.0 as usize), (up, key.0 as usize)])
            .unwrap_or_default();
        let keys = ordered.clone();
        probe
            .site
            .before_bind
            .replace(Some(Box::new(move || unsafe {
                if cancel {
                    let _ = PostMessageW(Some(other_hwnd), down, WPARAM(esc), LPARAM(1));
                }
                for (kind, code) in keys {
                    let _ = PostMessageW(Some(hwnd), kind, WPARAM(code), LPARAM(1));
                }
                if cancel {
                    for (kind, bits) in [
                        (down, 1),
                        (down, 1 | (1 << 30)),
                        (up, 1),
                        (down, 1),
                        (up, 1),
                    ] {
                        let _ = PostMessageW(Some(hwnd), kind, WPARAM(esc), LPARAM(bits));
                    }
                }
            })));
        c.release_here(paths, false, point, MK_CONTROL)?;
        require!(probe.site.before_bind.borrow().is_none());
        require!(!c.active() && unsafe { GetCapture() }.is_invalid() && stamps() == before);
        require!(probe.site.commits.get() == initial && probe.site.highlight.get().is_none());
        let mut key = MSG::default();
        if cancel {
            // No premature dispatch on the other HWND, no repeat from the
            // cancelling press, and no swallowed second Escape.
            for (window, id) in [(other_hwnd, down), (hwnd, up), (hwnd, down), (hwnd, up)] {
                require!(
                    unsafe { PeekMessageW(&mut key, None, WM_KEYFIRST, WM_KEYLAST, PM_REMOVE) }
                        .as_bool()
                );
                require!(
                    (key.hwnd, key.message, key.wParam.0, key.lParam.0) == (window, id, esc, 1)
                );
            }
            require!(fs::read_dir(&directory).map_err(io)?.next().is_none());
        } else {
            let files = fs::read_dir(&directory)
                .map_err(io)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(io)?;
            require!(files.len() == paths.len());
            for source in paths {
                let file = directory.join(Path::new(source).file_name().ok_or("缺少源文件名")?);
                require!(fs::read(file).map_err(io)? == fs::read(source).map_err(io)?);
            }
        }
        unsafe {
            while PeekMessageW(&mut key, Some(hwnd), WM_KEYFIRST, WM_KEYLAST, PM_REMOVE).as_bool() {
                DispatchMessageW(&key);
            }
        }
        require!(KEYS.take() == ordered);
        let expected = if cancel { 0 } else { paths.len() };
        let actual = fs::read_dir(&directory).map_err(io)?.count();
        println!(
            r#"{{"scope":"private_sta","route":"release_here","escape":{cancel},"expected":{expected},"actual":{actual},"capture":false,"status":"pass","evidence":"{label}"}}"#
        );
    }
    require!(unsafe { RemoveWindowSubclass(hwnd, Some(observe_keys), 1) }.as_bool());
    Ok(())
}

// Queue-order regression, not an OS pointer drag. Only this private STA's
// fixture windows receive messages, and only a layout commit can succeed.
fn queued_release(probe: &Probe, paths: &[OsString], dest: &Path) -> AppResult<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT;
    let c = &probe.controller;
    let hwnd = c.0.hwnd;
    let other = Probe::new()?;
    let moved = (hwnd, WM_MOUSEMOVE, MK_LBUTTON.0 as usize);
    let escaped = (hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize);
    let key_up = (hwnd, WM_KEYUP, VK_ESCAPE.0 as usize);
    let shift = (hwnd, WM_KEYDOWN, VK_SHIFT.0 as usize);
    let released = (hwnd, WM_LBUTTONUP, 0);
    let stamps = || paths.iter().map(|p| snapshot::stamp(p)).collect::<Vec<_>>();
    let before = stamps();
    let run = |queue: &[(HWND, u32, usize)], remaining: &[(HWND, u32, usize)], commits| {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            let initial = probe.site.commits.get();
            let mut previous = None;
            for &(window, id, flags) in queue {
                let repeated = previous == Some((window, id, flags));
                PostMessageW(
                    Some(window),
                    id,
                    WPARAM(flags),
                    LPARAM((repeated as isize) << 30),
                )
                .map_err(shell::error)?;
                previous = Some((window, id, flags));
            }
            c.start(paths, false)?;
            require!(probe.site.commits.get() == initial + commits);
            // Observe the next normal dispatch, including the original HWND.
            // A leaked Escape down would now quit the desktop or clear selection.
            let mut consumed = 0;
            for &expected in remaining {
                loop {
                    require!(PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool());
                    if msg.hwnd != hwnd || !c.rejected_escape(msg.message, msg.wParam, msg.lParam) {
                        break;
                    }
                    require!(msg.wParam.0 == VK_ESCAPE.0 as usize);
                    consumed += 1;
                }
                if (msg.hwnd, msg.message, msg.wParam.0) != expected {
                    println!(
                        "start queue idle: expected={expected:?}, actual={:?}",
                        (msg.hwnd, msg.message, msg.wParam.0)
                    );
                }
                require!((msg.hwnd, msg.message, msg.wParam.0) == expected);
                DispatchMessageW(&msg);
            }
            if consumed != 0 {
                require!(queue.len() == remaining.len() + consumed + 1);
                println!(
                    r#"{{"scope":"private_sta","route":"start","lead":{},"consumed_esc":{consumed},"commits":{commits},"order":"preserved"}}"#,
                    queue[1].1
                );
            }
            require!(
                !c.active()
                    && windows::Win32::UI::Input::KeyboardAndMouse::GetCapture().is_invalid()
            );
            require!(probe.site.commits.get() == initial + commits);
        }
        require!(fs::read_dir(dest).map_err(io)?.next().is_none() && stamps() == before);
        Ok(())
    };
    run(&[moved, released], &[released], 1)?;
    for boundary in [
        (other.controller.0.hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize),
        (hwnd, WM_KEYDOWN, b'A' as usize),
        (hwnd, WM_MOUSEMOVE, MK_RBUTTON.0 as usize),
        (hwnd, WM_LBUTTONDOWN, MK_LBUTTON.0 as usize),
    ] {
        run(&[moved, boundary, released], &[boundary, released], 0)?;
    }
    probe.site.layout_only.set(false);
    probe.site.item.replace(Hit::Shell(dest.into()));
    run(
        &[moved, shift, escaped, key_up, released],
        &[shift, key_up, released],
        0,
    )?;
    let system = (hwnd, WM_SYSKEYDOWN, b'A' as usize);
    let sys_esc = (hwnd, WM_SYSKEYDOWN, VK_ESCAPE.0 as usize);
    let sys_up = (hwnd, WM_SYSKEYUP, VK_ESCAPE.0 as usize);
    run(
        &[
            moved, system, sys_esc, sys_esc, sys_up, escaped, key_up, released,
        ],
        &[system, sys_up, escaped, key_up, released],
        0,
    )?;
    // After UP, a new gesture, or loss of focus, an Escape belongs
    // to the normal input path even if a previous key rejected the drag.
    for boundary in [
        released,
        (hwnd, WM_LBUTTONDOWN, MK_LBUTTON.0 as usize),
        (hwnd, WM_KILLFOCUS, 0),
    ] {
        run(
            &[moved, shift, boundary, escaped, key_up, released],
            &[shift, boundary, escaped, key_up, released],
            0,
        )?;
    }
    run(&[escaped, key_up, released], &[key_up, released], 0)?;
    run(&[moved, escaped, key_up, released], &[key_up, released], 0)
}

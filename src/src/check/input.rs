//! Window messages on this process's private desktop. No SendInput, input
//! desktop, hardware configuration changes or clipboard traffic.
pub(crate) mod dense;
use super::{actions::*, *};
use crate::{fixture::ShellSamples, render::Contrast, shell::error, snapshot};
use std::{cell::Cell, fs};
use windows::Win32::{
    Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
    UI::{
        Controls::EM_GETSEL,
        Input::{
            Ime::{IMN_CLOSECANDIDATE, IMN_OPENCANDIDATE},
            KeyboardAndMouse::*,
        },
    },
};

#[derive(Clone, Copy)]
struct EditPlan {
    stem: &'static str,
    commit: bool,
}

thread_local! {
    static EDIT:Cell<Option<EditPlan>>=const{Cell::new(None)};
    static VERIFY:Cell<bool>=const{Cell::new(false)};
}

// WM_CHAR uses the low word as a repeat count. The permit must send
// exactly one code unit, not repeat the test signature 0x5153 times.
pub(crate) const TEST_CHAR: isize = 0x0051_0001;

pub(crate) const NEEDS_SCREENS: &str = "requires_two_monitors";
// Distinct from ordinary failure, CRT abort and the watchdog timeout.
pub(crate) const BLOCKED_EXIT: u8 = 77;

pub(crate) fn before_close(hwnd: HWND) -> AppResult<()> {
    if VERIFY.replace(false) {
        let mut text = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, &mut text) };
        verify!(String::from_utf16_lossy(&text[..len as usize]) == "中文名称.txt");
    }
    Ok(())
}

pub(crate) fn editor(hwnd: HWND) -> AppResult<bool> {
    let Some(EditPlan { stem, commit }) = EDIT.take() else {
        return Ok(false);
    };
    unsafe {
        verify!(GetFocus() == hwnd);
        let mut text = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut text) as usize;
        verify!(String::from_utf16_lossy(&text[..len]) == format!("{stem}.txt"));
        let sel = SendMessageW(hwnd, EM_GETSEL, None, None).0;
        verify!(sel == (stem.encode_utf16().count() as isize) << 16);
        dense::record_editor(hwnd)?;
        let post =
            |msg, key, l| PostMessageW(Some(hwnd), msg, WPARAM(key), LPARAM(l)).map_err(error);
        post(WM_KEYDOWN, VK_RETURN.0 as usize, 0x5153 | (1 << 30))?;
        post(WM_IME_STARTCOMPOSITION, 0, 0)?;
        post(
            WM_KEYDOWN,
            if commit { VK_RETURN } else { VK_ESCAPE }.0 as usize,
            0x5153,
        )?;
        post(WM_IME_ENDCOMPOSITION, 0, 0)?;
        post(WM_IME_STARTCOMPOSITION, 0, 0)?;
        post(WM_IME_NOTIFY, IMN_OPENCANDIDATE as usize, 0b11)?;
        post(WM_IME_ENDCOMPOSITION, 0, 0)?;
        post(WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 0b01)?;
        post(WM_KEYDOWN, VK_RETURN.0 as usize, 0x5153)?;
        post(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0x5153)?;
        post(WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 0b10)?;
        VERIFY.set(true);
        for unit in "中文名称".encode_utf16() {
            post(WM_CHAR, unit as usize, TEST_CHAR)?;
        }
        post(
            WM_KEYDOWN,
            if commit { VK_RETURN } else { VK_ESCAPE }.0 as usize,
            0x5153,
        )?;
    }
    Ok(true)
}

impl Probe<'_> {
    fn stroke(&self, key: VIRTUAL_KEY, mods: &[VIRTUAL_KEY]) -> AppResult<()> {
        let mut saved = [0u8; 256];
        let mut local = [0u8; 256];
        for k in mods {
            local[k.0 as usize] = 128;
        }
        unsafe {
            GetKeyboardState(&mut saved).map_err(error)?;
            SetKeyboardState(&local).map_err(error)?;
            self.send(WM_KEYDOWN, key.0 as usize, 1);
            SetKeyboardState(&saved).map_err(error)?;
        }
        self.no_error()
    }

    fn expect(&self, id: usize, selection: &[usize]) -> AppResult<()> {
        self.no_error()?;
        verify!(unsafe { GetFocus() } == self.window.hwnd);
        verify!(self.selected() == selection);
        verify!(
            self.frames()
                .iter()
                .filter(|f| f.focused)
                .map(|f| f.id)
                .eq([id])
        );
        verify!(
            self.window
                .state
                .borrow()
                .desktop
                .hit(center(self.frame(id).icon))
                == Some(id)
        );
        Ok(())
    }
}

fn case(
    name: &str,
    expect: &str,
    evidence: &str,
    run: impl FnOnce() -> AppResult<String>,
) -> AppResult<()> {
    report("input", name, expect, evidence, run)
}

fn report(
    check: &str,
    name: &str,
    expect: &str,
    evidence: &str,
    run: impl FnOnce() -> AppResult<String>,
) -> AppResult<()> {
    let result = run();
    let (status, actual, reason) = match &result {
        Ok(detail) => ("pass", detail.as_str(), ""),
        Err(error) if error == NEEDS_SCREENS => ("blocked", "single_monitor", NEEDS_SCREENS),
        Err(e) => ("fail", "assertion_failed", e.as_str()),
    };
    let evidence = if result.is_ok()
        || check == "dense"
            && crate::fixture::target()?
                .parent()
                .is_some_and(|r| r.join(evidence).is_file())
    {
        evidence
    } else {
        ""
    };
    let escape = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\n', '\r', '\t'], " ")
    };
    println!(
        r#"{{"check":"{check}","case":"{name}","expect":"{expect}","actual":"{}","status":"{status}","reason":"{}","evidence":"{evidence}"}}"#,
        escape(actual),
        escape(reason)
    );
    result.map(|_| ())
}

pub(crate) fn run(single: bool) -> AppResult<()> {
    verify!(isolated());
    let mut fixture = ShellSamples::create(false)?;
    let _lock = snapshot::Bound::directory(&fixture.dir)?.lock_directory()?;
    for (file, name) in [
        ("first.txt", "Alpha"),
        ("second.txt", "Alpha"),
        ("third.txt", "Atom"),
        ("emoji.txt", "🚲"),
    ] {
        let source = fixture.dir.join(file);
        fs::write(&source, b"sample").map_err(io)?;
        fixture.items.push(Item {
            name: name.into(),
            source: source.into(),
        });
    }
    let p = fixture.probe()?;
    p.show()?;
    p.ready()?;
    println!(
        r#"{{"scope":"private_hwnd","ime":"synthetic_messages","contrast":"simulated","touch_points":{},"clipboard":false,"evidence":"target/{}/新建 目录"}}"#,
        unsafe { GetSystemMetrics(SM_MAXIMUMTOUCHES) },
        fixture.dir.file_name().unwrap().to_string_lossy()
    );
    let key = |k| p.stroke(k, &[]);
    let h = p.window.hwnd;
    case("keyboard", "focus_2_selection_0_1", "range.png", || {
        key(VK_HOME)?;
        p.stroke(VK_DOWN, &[VK_SHIFT])?;
        p.stroke(VK_DOWN, &[VK_CONTROL])?;
        p.expect(2, &[0, 1])?;
        p.stroke(VK_SPACE, &[VK_CONTROL])?;
        p.expect(2, &[0, 1, 2])?;
        p.stroke(VK_SPACE, &[VK_CONTROL])?;
        p.expect(2, &[0, 1])?;
        p.capture("range.png")?;
        p.stroke(VK_A, &[VK_CONTROL])?;
        verify!(p.selected().len() == 9);
        Ok("focus_2_selection_0_1_then_all_9".into())
    })?;
    case(
        "prefix",
        "duplicate_cycle_5_6_7_5_then_7_8",
        "prefix.png",
        || {
            key(VK_HOME)?;
            for id in [5, 6, 7, 5] {
                p.send(WM_CHAR, 'A' as usize, 1);
                p.expect(id, &[id])?;
            }
            p.send(WM_CHAR, 't' as usize, 1);
            p.expect(7, &[7])?;
            for unit in "🚲".encode_utf16() {
                p.send(WM_CHAR, unit as usize, 1);
            }
            p.expect(8, &[8])?;
            p.capture("prefix.png")?;
            Ok("duplicate_cycle_5_6_7_5_then_7_8".into())
        },
    )?;
    case(
        "candidate",
        "no_open_or_deselect_then_Chinese_commit",
        "",
        || {
            key(VK_HOME)?;
            p.send(WM_IME_STARTCOMPOSITION, 0, 0);
            key(VK_ESCAPE)?;
            p.expect(EXE, &[EXE])?;
            p.send(WM_IME_ENDCOMPOSITION, 0, 0);
            p.send(WM_IME_STARTCOMPOSITION, 0, 0);
            key(VK_RETURN)?;
            verify!(!fixture.report.exists());
            p.send(WM_IME_CHAR, '甲' as usize, 1);
            p.send(WM_IME_ENDCOMPOSITION, 0, 0);
            p.expect(FILE, &[FILE])?;
            Ok("candidate_Esc_Enter_consumed_focus_2".into())
        },
    )?;
    case(
        "candidate_masks",
        "partial_close_preserves_selection_no_quit_or_open",
        "",
        || {
            key(VK_HOME)?;
            for end in [false, true] {
                if end {
                    p.send(WM_IME_STARTCOMPOSITION, 0, 0);
                }
                p.send(WM_IME_NOTIFY, IMN_OPENCANDIDATE as usize, 0b11);
                if end {
                    p.send(WM_IME_ENDCOMPOSITION, 0, 0);
                }
                p.send(WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 0b01);
                for k in [VK_ESCAPE, VK_RETURN] {
                    key(k)?;
                    p.expect(EXE, &[EXE])?;
                    verify!(!fixture.report.exists());
                    verify!(
                        !unsafe {
                            PeekMessageW(&mut MSG::default(), None, WM_QUIT, WM_QUIT, PM_NOREMOVE)
                        }
                        .as_bool()
                    );
                }
                p.send(WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 0b10);
                key(VK_ESCAPE)?;
                p.expect(EXE, &[])?;
                key(VK_HOME)?;
            }
            Ok("open_3_close_1_Esc_Enter_stay_close_2_Esc_clears".into())
        },
    )?;
    case("open", "one_witness", "keyboard.utf16", || {
        key(VK_HOME)?;
        p.expect(EXE, &[EXE])?;
        key(VK_RETURN)?;
        fixture.verify("keyboard", false, &[])?;
        p.expect(EXE, &[EXE])?;
        Ok("witness_args_0_focus_0".into())
    })?;
    case(
        "rename",
        "preserve_extension_content_identity_and_focus",
        "rename.png",
        || {
            p.send(WM_CHAR, '甲' as usize, 1);
            p.expect(FILE, &[FILE])?;
            let before = &fixture.items[FILE].source;
            let identity = snapshot::stamp(before).ok_or("missing file")?;
            let after = fixture.dir.join("中文名称.txt");
            for commit in [false, true] {
                EDIT.set(Some(EditPlan {
                    stem: "甲 乙",
                    commit,
                }));
                key(VK_F2)?;
                verify!(EDIT.get().is_none());
                verify!(Path::new(before).exists() != commit && after.exists() == commit);
                let path = if commit { &after } else { Path::new(before) };
                let id = p
                    .window
                    .state
                    .borrow()
                    .items()
                    .iter()
                    .position(|i| i.source == path)
                    .ok_or("missing renamed file")?;
                p.expect(id, &[id])?;
                verify!(fs::read(path).map_err(io)? == b"own transfer");
                verify!(
                    snapshot::stamp(path.as_os_str())
                        .is_some_and(|stamp| identity.same_file(&stamp))
                );
            }
            p.capture("rename.png")?;
            Ok(
                "partial_close_kept_EDIT_then_cancel_unchanged_then_中文名称.txt_same_id_and_bytes"
                    .into(),
            )
        },
    )?;
    case("contrast", "opaque_selection_focus", "contrast.png", || {
        let old = p
            .window
            .state
            .borrow_mut()
            .canvas
            .contrast
            .replace(Contrast {
                window: 0xff000000,
                text: 0xffffffff,
                highlight: 0xffffff00,
                active_text: 0xff000000,
            });
        key(VK_HOME)?;
        p.stroke(VK_DOWN, &[VK_CONTROL])?;
        p.expect(1, &[0])?;
        p.capture("contrast.png")?;
        let r = p.frame(1).bounds;
        let a = p.frame(0).bounds;
        let mut s = p.window.state.borrow_mut();
        let w = s.canvas.dib.w;
        let pixels = s.canvas.dib.pixels();
        verify!(pixels[((r.top + 1) * w + r.left + 5) as usize] == 0xffffffff);
        verify!(pixels[((a.top + 4) * w + a.left + 5) as usize] == 0xffffff00);
        s.canvas.contrast = old;
        Ok("yellow_selection_0_white_focus_1".into())
    })?;
    case(
        "cancel",
        "lost_capture_and_focus_never_activate",
        "",
        || {
            p.window.state.borrow_mut().single_click = true;
            let pt = center(p.frame(EXE).icon);
            for lose in [true, false] {
                p.mouse(WM_LBUTTONDOWN, pt, 1);
                verify!(unsafe { GetCapture() } == h);
                if lose {
                    unsafe { ReleaseCapture() }.map_err(error)?;
                } else {
                    unsafe {
                        let _ = SetFocus(None);
                    }
                }
                p.mouse(WM_LBUTTONUP, pt, 0);
                verify!(unsafe { GetCapture() }.is_invalid() && !fixture.report.exists());
                unsafe {
                    let _ = SetFocus(Some(h));
                }
                p.expect(EXE, &[EXE])?;
            }
            p.click(EXE, 0);
            fixture.verify("single", false, &[])?;
            p.window.state.borrow_mut().single_click = false;
            verify!(
                crate::ole::physical_button(false, true) == VK_RBUTTON
                    && crate::ole::physical_button(true, true) == VK_LBUTTON
            );
            Ok("lost_capture_focus_0_opens_single_click_1_swap_simulated".into())
        },
    )?;
    let mut physical = Layout::physical()?;
    if single {
        physical.monitors.truncate(1);
        println!(r#"{{"input":"topology","scope":"simulated_single_monitor"}}"#);
    }
    let cross = case("cross", "two_physical_monitors", "cross.png", || {
        if physical.monitors.len() < 2 {
            return Err(NEEDS_SCREENS.into());
        }
        p.span(&physical)?;
        let peer = physical
            .monitors
            .iter()
            .find(|m| !m.work.contains(center(p.frame(EXE).icon)))
            .ok_or("missing peer")?;
        p.place(OTHER, peer, 1)?;
        let monitor = |id| {
            let c = center(p.frame(id).icon);
            unsafe { MonitorFromPoint(POINT { x: c.x, y: c.y }, MONITOR_DEFAULTTONULL) }
        };
        let a = monitor(EXE);
        let b = monitor(OTHER);
        verify!(a != b && !a.is_invalid() && !b.is_invalid());
        key(VK_HOME)?;
        let first = p
            .window
            .state
            .borrow()
            .desktop
            .focus()
            .ok_or("Home failed")?;
        key(VK_END)?;
        let last = p
            .window
            .state
            .borrow()
            .desktop
            .focus()
            .ok_or("End failed")?;
        verify!(monitor(first) != monitor(last));
        p.expect(last, &[last])?;
        // Home/End and arrow movement must agree on the *physical*
        // monitor, not just the original item order.
        let from = center(p.frame(last).icon);
        let to = center(p.frame(first).icon);
        let arrow = if from.x.abs_diff(to.x) >= from.y.abs_diff(to.y) {
            VK_LEFT
        } else if from.y > to.y {
            VK_UP
        } else {
            VK_DOWN
        };
        let mut reached = false;
        for _ in 0..p.frames().len() {
            p.stroke(arrow, &[VK_CONTROL])?;
            let id = p
                .window
                .state
                .borrow()
                .desktop
                .focus()
                .ok_or("arrow lost focus")?;
            p.expect(id, &[last])?;
            if monitor(id) != monitor(last) {
                reached = true;
                break;
            }
        }
        verify!(reached);
        p.stroke(VK_SPACE, &[VK_CONTROL])?;
        verify!(p.selected().len() == 2);
        p.capture("cross.png")?;
        Ok(format!(
            "home_{first}_end_{last}_ctrl_arrow_cross_then_two_selected"
        ))
    });
    case("close", "Alt_F4_quit_no_capture", "", || {
        p.send(WM_SYSKEYDOWN, VK_F4.0 as usize, 1 << 29);
        let mut msg = MSG::default();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            verify!(Instant::now() < deadline);
            unsafe {
                if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    if msg.message == WM_QUIT {
                        break;
                    }
                    DispatchMessageW(&msg);
                } else {
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
        p.no_error()?;
        verify!(msg.wParam.0 == 0 && unsafe { GetCapture() }.is_invalid());
        Ok("WM_QUIT_0_no_capture".into())
    })?;
    cross
}

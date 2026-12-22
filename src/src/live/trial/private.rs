//! Faults are reachable only from the private, non-input worker and its
//! certified children. The fixture never sends input to a different process.
use super::*;
use crate::{
    accessibility::{Action, Request},
    check::send_owned,
    model::{Mods, Point},
};
use windows::Win32::{System::Com::CoCreateGuid, UI::Input::KeyboardAndMouse::*};

pub(super) const CASES: [Case; 12] = [
    Case::NoGrant,
    Case::Private,
    Case::PrivatePreview,
    Case::Interrupted,
    Case::Crash,
    Case::Stalled,
    Case::Emergency,
    Case::Obscured,
    Case::Lost,
    Case::Dual,
    Case::Paused,
    Case::Deadline,
];

macro_rules! require {
    ($test:expr) => {
        if !$test {
            return Err(format!("试验隔离验证 {}: {}", line!(), stringify!($test)));
        }
    };
}

mod peers;
use peers::lost;
pub(crate) use peers::peer;
pub(super) use peers::{emergency, exit_watcher, fixture_pid, token};

pub(crate) fn check() -> AppResult<()> {
    require!(crate::session::isolated());
    desktop_matches(true)?;
    probe::trial_host(|| {
        desktop_matches(true)?;
        let host = initial(Scope::Mounted(id()))?;
        let plan = Witness::plan(host)?;
        {
            let p = plan.icon;
            let _cover = probe::cover(crate::model::Rect {
                left: p.x - 20,
                top: p.y - 20,
                right: p.x + 20,
                bottom: p.y + 20,
            })?;
            require!(plan.require(host.native).is_err());
            require!(Witness::plan(host)?.icon != plan.icon);
        }
        {
            let _cover = probe::cover(crate::screens::Layout::physical()?.bounds)?;
            require!(Witness::plan(host).is_err_and(|s| s == witness::BLOCKED));
        }
        plan.require(host.native)?;
        println!(
            r#"{{"case":"occlusion_preflight","partial":"alternate","full":"blocked","status":"pass"}}"#
        );
        let token = format!("{:?}", unsafe { CoCreateGuid() }.map_err(error)?);
        let samples = Samples::bind(&token, true)?;
        require!(Samples::bind(&token, true).is_err());
        let path = crate::fixture::target()?
            .join(format!("trial-{token}"))
            .join("unrelated.txt");
        let _extra = std::fs::File::create_new(path).map_err(|_| "构造额外行失败")?;
        require!(samples.verify().is_err_and(|e| e == "试验目录出现未知项目"));
        println!(
            r#"{{"case":"unknown_or_existing","expected":"deny","actual":"deny","status":"pass"}}"#
        );
        for case in CASES {
            if matches!(case, Case::Lost | Case::Dual) {
                lost(host, case)?;
            } else {
                supervisor::run(case)?;
            }
        }
        Ok(())
    })
}

pub(super) fn exercise(case: Case, app: &Window, at: POINT, blank: POINT) -> AppResult<()> {
    require!(crate::session::isolated() && case.private());
    desktop_matches(true)?;
    if case == Case::Dual {
        let start = Instant::now();
        while !app.trial.as_ref().unwrap().parent.set() && start.elapsed() < START {
            sleep(POLL);
        }
        if app.trial.as_ref().unwrap().parent.set() {
            std::process::exit(94);
        }
        return Err("双退出注入未就绪".into());
    }
    if !matches!(case, Case::Private | Case::Stalled | Case::Crash) {
        return Ok(());
    }
    let hwnd = app.hwnd;
    let b = app.state.borrow().canvas.bounds;
    let local = |p: POINT| Point {
        x: p.x - b.left,
        y: p.y - b.top,
    };
    let pos = |p: POINT| {
        let p = local(p);
        ((p.x as u16 as u32) | ((p.y as u16 as u32) << 16)) as isize
    };
    let first = pos(at);
    let far = pos(blank);
    send_owned(hwnd, WM_LBUTTONDOWN, 1, first);
    require!(unsafe { GetFocus() } == hwnd && unsafe { GetCapture() } == hwnd);
    require!(app.state.borrow().desktop.selection().eq([0]));
    if case == Case::Stalled {
        // No WM_TIMER, WM_CLOSE or destructor can service the deadline.
        sleep(Duration::from_secs(12));
        return Err("值守未能收回失去响应的试验子进程".into());
    }
    if case == Case::Crash {
        std::process::exit(91);
    }
    let frames = || {
        app.state
            .borrow()
            .desktop
            .frames()
            .iter()
            .map(|f| f.icon)
            .collect::<Vec<_>>()
    };
    let before = frames();
    let sample = app.state.borrow().items()[0].source.clone();
    for (message, w, l) in [
        (WM_LBUTTONUP, 0, first),
        (WM_LBUTTONDBLCLK, 1, first),
        (WM_LBUTTONUP, 0, first),
        (WM_KEYDOWN, VK_RETURN.0 as usize, 1),
        (WM_KEYDOWN, VK_F2.0 as usize, 1),
        (WM_KEYDOWN, VK_DELETE.0 as usize, 1),
        (WM_KEYDOWN, VK_F5.0 as usize, 1),
        (WM_SYSKEYDOWN, VK_RETURN.0 as usize, 1 << 29),
        (WM_KEYDOWN, VK_APPS.0 as usize, 1),
        (WM_CONTEXTMENU, hwnd.0 as usize, -1),
        (WM_CUT, 0, 0),
        (WM_COPY, 0, 0),
        (WM_PASTE, 0, 0),
        (WM_COMMAND, 1, 0),
        (WM_CLIPBOARDUPDATE, 0, 0),
        (WM_TIMER, 1, 0),
        (WM_MOUSEWHEEL, (120 << 16) | 8, 0),
        (WM_RBUTTONDOWN, 2, first),
        (WM_MOUSEMOVE, 2, far),
        (WM_RBUTTONUP, 0, far),
        (WM_LBUTTONDOWN, 1, first),
        (WM_MOUSEMOVE, 1, far),
        (WM_LBUTTONUP, 0, far),
        (WM_LBUTTONDOWN, 1, first),
        (WM_LBUTTONUP, 0, far),
    ] {
        send_owned(hwnd, message, w, l);
    }
    for key in [VK_C, VK_X, VK_V, VK_Z, VK_Y, VK_N] {
        require!(!app.file_key(
            key,
            Mods {
                ctrl: true,
                shift: key == VK_N
            },
            false,
            false
        ));
    }
    let view = app.access_data().ok_or("无法读取辅助视图")?;
    require!(view.icons.len() == 4 && !view.icons.iter().any(|i| i.invokable));
    require!(!app.access_action(Request {
        action: Action::Invoke,
        index: Some(0),
        generation: view.generation,
        revision: view.revision
    }));
    require!(
        app.controller
            .check_target(std::slice::from_ref(&sample), local(at), false, || Ok(()))
            .is_err()
    );
    app.controller.check_rejected(&sample, local(at), None)?;
    require!(frames() == before && !app.controller.active() && app.last_error.borrow().is_none());
    require!(
        unsafe { GetCapture() }.is_invalid() && app.state.borrow().desktop.selection().eq([0])
    );
    require!(unsafe { FindWindowExW(Some(hwnd), None, w!("Edit"), None) }.is_err());
    send_owned(hwnd, WM_LBUTTONDOWN, 1, far);
    send_owned(hwnd, WM_MOUSEMOVE, 1, first);
    require!(app.state.borrow().desktop.marquee().is_some());
    send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
    require!(
        unsafe { GetCapture() }.is_invalid() && app.state.borrow().desktop.marquee().is_none()
    );
    require!(app.state.borrow().desktop.selection().eq([0]));
    app.trial.as_ref().unwrap().verify()?;
    println!(
        r#"{{"case":"restricted_actions","expected":"select_only","actual":"select_only","invokable":0,"drop":"none","drag":false,"edit":false,"marquee_cancelled":true,"status":"pass"}}"#
    );
    send_owned(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize, 1);
    Ok(())
}

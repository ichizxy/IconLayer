//! The host owns all input and generated files. A second process, on the
//! same private desktop, sees only explicitly announced HWNDs and UIA/MSAA.
use super::*;
use crate::{
    accessibility::{Action, Request},
    menu::{Mode, probe},
    shell::error,
    snapshot::Bound,
};
use std::{
    cell::RefCell,
    fs,
    io::Write,
    os::windows::io::{AsRawHandle, OwnedHandle},
    path::PathBuf,
};
use windows::Win32::{
    Graphics::Gdi::ClientToScreen, System::Threading::*, UI::Input::KeyboardAndMouse::*,
};

mod invoke;
mod reader;
pub(crate) use invoke::WitnessAck;

const NEW: &str = "测试中文";
const ADDED: &str = "extra";
const FILES: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

struct Plan {
    root: PathBuf,
    dense: bool,
    process: HANDLE,
    deadline: Instant,
    permit: bool,
    invoke: Option<(usize, u64)>,
    witness_requests: usize,
    unexpected: usize,
}

thread_local! {
    static PLAN:RefCell<Option<Plan>>=const{RefCell::new(None)};
}

pub(crate) fn allow(req: &Request) -> bool {
    PLAN.with_borrow_mut(|slot| {
        slot.as_mut().is_some_and(|p| {
            let allowed = if let Some((index,generation))=p.invoke {
                let target=req.index==Some(index) && req.generation==generation;
                let focus=req.action==Action::Focus;
                let open=req.action==Action::Invoke;
                let select=req.action==Action::Select;
                p.witness_requests+=1;
                println!(r#"{{"access":"witness_request","same_target":{target},"focus":{focus},"select":{select},"invoke":{open}}}"#);
                // Single use, only after pinning and verifying the generated
                // shortcut, its receiver and the current model generation.
                if target && open {p.invoke=None;}
                target && (focus || select || open)
            } else {
                p.permit && req.action!=Action::Invoke && req.index.is_some_and(|i| i < FILES.len())
            };
            if !allowed {
                p.unexpected += 1;
            }
            allowed
        })
    })
}

fn io(e: std::io::Error) -> String {
    format!("accessibility fixture: {:?}", e.kind())
}
fn write(path: &Path, text: &str) -> AppResult<()> {
    fs::File::create_new(path)
        .map_err(io)?
        .write_all(text.as_bytes())
        .map_err(io)
}
fn publish(root: &Path, name: &str, text: &str) -> AppResult<()> {
    write(&root.join(name), text)?;
    write(&root.join(format!("{name}.ready")), "")
}
fn stage(name: &str, actual: &str) {
    println!(r#"{{"access":"{name}","actual":"{actual}"}}"#);
}

// Wait only for the known child, pumping the provider's own STA even in
// a modal popup. No desktop search, keyboard injection or shared clipboard.
fn inspect(name: &str, text: &str) -> AppResult<()> {
    let (root, child, deadline) = PLAN
        .with_borrow(|plan| {
            plan.as_ref()
                .map(|p| (p.root.clone(), p.process, p.deadline))
        })
        .ok_or("missing accessibility plan")?;
    publish(&root, name, text)?;
    stage(name, "ready");
    let done = root.join(format!("{name}.done"));
    let mut msg = MSG::default();
    unsafe {
        while !done.is_file() {
            if WaitForSingleObject(child, 0) != WAIT_TIMEOUT || Instant::now() > deadline {
                return Err(format!("client unavailable: {name}"));
            }
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                verify!(msg.message != WM_QUIT);
                DispatchMessageW(&msg);
            } else {
                thread::sleep(Duration::from_millis(3));
            }
        }
    }
    Ok(())
}

fn address(hwnd: HWND) -> String {
    format!("{} {}", std::process::id(), hwnd.0 as usize)
}
pub(crate) fn editor(hwnd: HWND) -> AppResult<bool> {
    if PLAN.with_borrow(|plan| plan.as_ref().is_none_or(|p| p.dense)) {
        return Ok(false);
    }
    verify!(unsafe { GetFocus() } == hwnd);
    inspect("editor", &address(hwnd))?;
    let mut text = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut text) };
    verify!(String::from_utf16_lossy(&text[..n as usize]) == NEW);
    for l in [0x5153 | (1 << 30), 0x5153] {
        unsafe {
            PostMessageW(
                Some(hwnd),
                WM_KEYDOWN,
                WPARAM(VK_RETURN.0 as usize),
                LPARAM(l),
            )
        }
        .map_err(error)?;
    }
    Ok(true)
}
pub(crate) fn popup(hwnd: HWND) -> AppResult<()> {
    if PLAN.with_borrow(Option::is_some) {
        inspect("menu", &address(hwnd))?;
    }
    Ok(())
}

fn key(p: &Probe, key: VIRTUAL_KEY, shift: bool) -> AppResult<()> {
    let mut old = [0u8; 256];
    unsafe {
        GetKeyboardState(&mut old).map_err(error)?;
        let mut state = [0; 256];
        state[VK_SHIFT.0 as usize] = if shift { 128 } else { 0 };
        SetKeyboardState(&state).map_err(error)?;
        p.send(WM_KEYDOWN, key.0 as usize, 1);
        SetKeyboardState(&old).map_err(error)?;
    }
    p.no_error()
}
fn layout(dpi: u32) -> Layout {
    let a = Rect {
        left: -160,
        top: 0,
        right: 0,
        bottom: 104,
    };
    let b = Rect {
        left: 0,
        top: 0,
        right: 380,
        bottom: 300,
    };
    Layout {
        bounds: Rect { left: a.left, ..b },
        monitors: vec![
            Monitor {
                id: "preview".into(),
                work: a,
                dpi: 96,
            },
            Monitor {
                id: "test-alt".into(),
                work: b,
                dpi,
            },
        ],
    }
}

pub(super) fn publish_tree(p: &Probe, tag: &str) -> AppResult<()> {
    p.no_error()?;
    let hwnd = p.window.hwnd;
    verify!(unsafe { GetFocus() } == hwnd);
    p.capture(&format!("{tag}.png"))?;
    let mut origin = POINT::default();
    unsafe { ClientToScreen(hwnd, &mut origin) }
        .ok()
        .map_err(error)?;
    let mut text = address(hwnd);
    let s = p.window.state.borrow();
    let b = s.canvas.bounds;
    for f in s.desktop.frames().into_iter().filter(|f| !f.ghost) {
        let r = f.bounds;
        text.push_str(&format!(
            "\n{} {} {} {} {} {} {}",
            s.items[f.id].name,
            r.left - b.left + origin.x,
            r.top - b.top + origin.y,
            r.right - b.left + origin.x,
            r.bottom - b.top + origin.y,
            f.focused as u8,
            f.selected as u8
        ));
    }
    drop(s);
    inspect(tag, &text)
}

fn workflow(p: &Probe, dir: &Path) -> AppResult<()> {
    publish_tree(p, "initial")?;
    PLAN.with_borrow_mut(|p| {
        if let Some(p) = p {
            p.permit = false;
        }
    });
    verify!(p.selected() == [1] && p.frame(1).focused);
    key(p, VK_HOME, false)?;
    let left = p.selected();
    verify!(left.len() == 1 && p.frame(left[0]).bounds.left < 0);
    key(p, VK_END, true)?;
    verify!(p.selected().len() == FILES.len());
    let last = p
        .frames()
        .into_iter()
        .find(|f| f.focused)
        .ok_or("missing keyboard focus")?;
    verify!(last.bounds.left >= 0);
    publish_tree(p, "cross")?;
    key(p, VK_END, false)?;
    verify!(p.selected() == [last.id]);
    let path = dir.join(FILES[last.id]);
    let before = Bound::capture(&path)?;
    key(p, VK_F2, false)?;
    let after = Bound::capture(&dir.join(NEW))?;
    verify!(
        !path.exists()
            && before
                .version
                .zip(after.version)
                .is_some_and(|(a, b)| a.same_file(&b))
    );
    verify!(p.selected() == [last.id] && p.frame(last.id).focused);
    publish_tree(p, "renamed")?;
    p.window.menu_mode.set(Mode::Custom);
    probe::drive(p.dir, "popup", None, None, || key(p, VK_APPS, false))?;
    verify!(p.dir.join("popup.png").is_file() && p.selected() == [last.id]);
    p.relayout(layout(144))?;
    // A simulated monitor change mutates State directly. Drive the normal
    // paint path as a real layout invalidation would, never refresh UIA here.
    unsafe {
        use windows::Win32::Graphics::Gdi::*;
        RedrawWindow(
            Some(p.window.hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_UPDATENOW,
        )
        .ok()
        .map_err(error)?;
    }
    publish_tree(p, "reflow")?;
    let extra = dir.join(ADDED);
    write(&extra, "first")?;
    key(p, VK_F5, false)?;
    publish_tree(p, "added")?;
    fs::rename(&extra, p.dir.join("retained.sample")).map_err(io)?;
    write(&extra, "second")?;
    key(p, VK_F5, false)?;
    publish_tree(p, "replaced")?;
    verify!(p.selected() == [last.id] && p.frame(last.id).focused);
    fs::rename(&extra, p.dir.join("removed.sample")).map_err(io)?;
    key(p, VK_F5, false)?;
    publish_tree(p, "removed")?;
    verify!(
        p.selected() == [last.id]
            && p.frame(last.id).focused
            && unsafe { GetFocus() } == p.window.hwnd
    );
    invoke::check(p, dir)
}

pub(crate) fn host(root: &Path, launch: impl FnOnce() -> AppResult<OwnedHandle>) -> AppResult<()> {
    verify!(isolated());
    let dir = root.join("items");
    fs::create_dir(&dir).map_err(io)?;
    let _lease = Bound::directory(&dir)?.lock_directory()?;
    let mut items = vec![];
    for name in FILES {
        let path = dir.join(name);
        write(&path, name)?;
        items.push(Item {
            name: name.into(),
            source: path.into(),
        });
    }
    let p = Probe {
        window: Window::new(items, false)?,
        dir: root,
    };
    p.show()?;
    p.relayout(layout(120))?;
    println!(
        r#"{{"access":"environment","scope":"private_non_input","topology":"simulated","dpi":[96,120,144],"owner":{},"evidence":"{}"}}"#,
        std::process::id(),
        root.file_name()
            .ok_or("missing evidence")?
            .to_string_lossy()
    );
    observe(root, launch, false, || workflow(&p, &dir))?;
    p.no_error()
}

pub(super) fn observe(
    root: &Path,
    launch: impl FnOnce() -> AppResult<OwnedHandle>,
    dense: bool,
    workflow: impl FnOnce() -> AppResult<()>,
) -> AppResult<()> {
    let child = launch()?;
    let process = HANDLE(child.as_raw_handle());
    PLAN.set(Some(Plan {
        root: root.into(),
        dense,
        process,
        deadline: Instant::now() + Duration::from_secs(17),
        permit: !dense,
        invoke: None,
        witness_requests: 0,
        unexpected: 0,
    }));
    let result = workflow();
    let unexpected = PLAN.take().map(|p| p.unexpected);
    let end = Instant::now() + Duration::from_secs(2);
    unsafe {
        while WaitForSingleObject(process, 5) == WAIT_TIMEOUT && Instant::now() < end {
            let mut msg = MSG::default();
            if PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        let forced = WaitForSingleObject(process, 0) != WAIT_OBJECT_0;
        if forced {
            TerminateProcess(process, 124).map_err(error)?;
        }
        verify!(WaitForSingleObject(process, 2000) == WAIT_OBJECT_0);
        let mut code = 0;
        GetExitCodeProcess(process, &mut code).map_err(error)?;
        println!(r#"{{"access":"client_exit","exit":{code},"forced":{forced}}}"#);
        result?;
        verify!(code == 0 && !forced);
        verify!(unexpected == Some(0));
    }
    Ok(())
}

pub(crate) fn client(root: &Path, dense: bool) -> AppResult<()> {
    verify!(isolated());
    let root = root.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        if rx.recv_timeout(Duration::from_secs(14)).is_err() {
            eprintln!(r#"{{"access":"client","status":"fail","reason":"timeout"}}"#);
            std::process::exit(124);
        }
    });
    let result = thread::spawn(move || reader::read(&root, dense))
        .join()
        .map_err(|_| "automation reader stopped")?;
    let _ = tx.send(());
    result
}

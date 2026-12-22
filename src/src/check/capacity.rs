//! Exact-fit boundary on a private preview, joined to a real recovery lease.
//! Every step starts a fresh process; no test touches display settings.
use super::*;
use crate::{
    failure::{HostError, Stop},
    snapshot::Bound,
};
use std::{cell::RefCell, fs, io::Write};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const EVENT: &str = "--check-capacity-event";
const REFRESH: &str = "--check-capacity-refresh";
const CREATE: &str = "--check-capacity-create";
const SHRINK: &str = "--check-capacity-shrink";
const RELOAD: &str = "--check-capacity-reload";
const PARTIAL: &str = "--check-capacity-partial";
pub(crate) const WORKERS: [&str; 6] = [EVENT, REFRESH, CREATE, SHRINK, RELOAD, PARTIAL];

thread_local! {
    static PREVIEW: RefCell<Option<Layout>> = const { RefCell::new(None) };
    static TIMED_OUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn preview() -> Option<Layout> {
    PREVIEW.with_borrow(Clone::clone)
}

fn panel(n: usize, dpi: u32) -> Layout {
    let bounds = Rect {
        left: 0,
        top: 0,
        right: n as i32 * crate::model::metrics(36).step_x - 1,
        bottom: 50,
    };
    Layout {
        bounds,
        monitors: vec![Monitor {
            id: "preview".into(),
            work: bounds,
            dpi,
        }],
    }
}

fn split(layout: &mut Layout, boundary: i32) {
    layout.monitors[0].work.right = boundary;
    layout.monitors.push(Monitor {
        id: "secondary".into(),
        work: Rect {
            left: boundary,
            ..layout.bounds
        },
        dpi: layout.monitors[0].dpi,
    });
}

fn io(e: std::io::Error) -> String {
    format!("容量夹具：{:?}", e.kind())
}

fn add(dir: &Path, i: usize) -> AppResult<()> {
    let mut file = fs::File::create_new(dir.join(format!("{i}.txt"))).map_err(io)?;
    file.write_all(&[i as u8]).map_err(io)
}

fn inventory(dir: &Path, n: usize) -> AppResult<Vec<Item>> {
    verify!(fs::read_dir(dir).map_err(io)?.count() == n);
    let mut items = Vec::new();
    for i in 0..n {
        let name = if i == 8 {
            "新建文件夹".to_owned()
        } else {
            format!("{i}.txt")
        };
        let path = dir.join(&name);
        if i == 8 {
            let _lock = Bound::directory(&path)?.lock_directory()?;
            verify!(fs::read_dir(&path).map_err(io)?.next().is_none());
        } else {
            verify!(fs::read(&path).map_err(io)? == [i as u8]);
        }
        items.push(Item {
            name,
            source: path.into(),
        });
    }
    Ok(items)
}

fn slots(root: &Path) -> AppResult<[Option<Vec<u8>>; 2]> {
    let read = |name| match fs::read(root.join("IconLayer/layouts/preview").join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    };
    Ok([read("layout-a.bin")?, read("layout-b.bin")?])
}

fn shortage(capacity: usize, count: usize) -> String {
    format!("图标空间不足（{count} 项，{capacity} 格）")
}

fn inspect(p: &Probe, expected: &[Item], worker: &str) -> AppResult<()> {
    let frames = p.frames();
    let n = expected.len();
    verify!(frames.len() == n);
    let state = p.window.state.borrow();
    verify!(state.items() == expected);
    for (i, item) in expected.iter().enumerate() {
        let f = p.frame(i);
        let b = f.bounds;
        verify!(state.bind(i).valid() && state.items()[i].source == item.source);
        verify!(state.desktop.hit(center(f.icon)) == Some(i));
        verify!(
            b.left >= 0
                && b.top >= 0
                && b.right <= state.canvas.bounds.right
                && b.bottom <= state.canvas.bounds.bottom
        );
        verify!(frames.iter().all(|other| {
            let a = other.bounds;
            other.id == i
                || a.right <= b.left
                || a.bottom <= b.top
                || a.left >= b.right
                || a.top >= b.bottom
        }));
        if worker != RELOAD {
            verify!(f.dpi == 36);
        }
    }
    drop(state);
    let name = format!("{}.png", worker.trim_start_matches("--check-capacity-"));
    p.capture(&name)?;
    println!(
        r#"{{"capacity":"{worker}","items":{n},"identity_hits":{n},"overlap":0,"picture":"{name}"}}"#
    );
    Ok(())
}

// A failing pre-fix run must still unwind the lease and let the guard exit.
unsafe extern "system" fn deadline(hwnd: HWND, _: u32, timer: usize, _: u32) {
    TIMED_OUT.set(true);
    unsafe {
        let _ = KillTimer(Some(hwnd), timer);
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

fn partial(p: &Probe, dir: &Path, n: usize) -> AppResult<()> {
    use crate::operations::Command::Copy;
    let source = p.dir.join("paste-source");
    fs::create_dir(&source).map_err(io)?;
    let root = Bound::directory(&source)?;
    let _guard = root.lock_directory()?;
    let conflict = dir.join("0.txt");
    let original = Bound::capture(&conflict)?;
    let collision = source.join("0.txt");
    fs::File::create_new(&collision)
        .map_err(io)?
        .write_all(b"conflict")
        .map_err(io)?;
    add(&source, n)?;
    let leaf = format!("{n}.txt");
    let inputs = [
        Bound::capture(&source.join(&leaf))?,
        Bound::capture(&collision)?,
    ];
    // The isolated preview keeps an in-memory offer, never the system clipboard.
    verify!(
        p.window
            .files
            .execute(Copy, &inputs, &root, None, &|| Ok(()))?
            .completed
            == 2
    );
    verify!(p.window.file_key(
        VK_V,
        crate::model::Mods {
            ctrl: true,
            shift: false
        },
        false,
        false
    ));
    verify!(inputs.iter().all(Bound::valid) && original.valid());
    verify!(
        fs::read(&collision).map_err(io)? == b"conflict" && fs::read(conflict).map_err(io)? == [0]
    );
    verify!(
        fs::read(source.join(&leaf)).map_err(io)? == [n as u8]
            && fs::read(dir.join(leaf)).map_err(io)? == [n as u8]
    );
    println!(
        r#"{{"capacity":"paste_disk","copies":1,"conflicts_preserved":1,"sources_preserved":2}}"#
    );
    Ok(())
}

fn exercise(p: Probe, session: crate::live::Session, worker: &str, n: usize) -> AppResult<()> {
    let hwnd = p.window.hwnd;
    let dir = p.dir.join("items");
    let required = if worker == SHRINK { n } else { n + 1 };
    let available = required - 1;
    p.click(0, 0);
    verify!(p.selected() == [0]);
    p.window.save_layout()?;
    let before = slots(p.dir)?;
    verify!(before.iter().any(Option::is_some));
    let tree = p.window.check_access_lifetime();
    verify!(tree() == Some(n));
    unsafe {
        verify!(SetTimer(Some(hwnd), 97, 4200, Some(deadline)) != 0);
    }
    match worker {
        EVENT => add(&dir, n)?,
        REFRESH => {
            add(&dir, n)?;
            // No pump between mutation and this synchronous dispatch. An
            // eventual notification/timer must not make a broken F5 pass.
            verify!(p.window.last_error.borrow().is_none() && tree() == Some(n));
            p.send(WM_KEYDOWN, VK_F5.0 as usize, 1);
            verify!(
                p.window.last_error.borrow().as_ref()
                    == Some(&HostError::Capacity(shortage(available, required)))
                    && tree().is_none()
            );
            println!(r#"{{"capacity":"refresh","synchronous_failure_before_pump":true}}"#);
        }
        PARTIAL => partial(&p, &dir, n)?,
        CREATE => {
            // Direct command with local modifiers, never change keyboard state.
            verify!(p.window.file_key(
                VK_N,
                crate::model::Mods {
                    ctrl: true,
                    shift: true
                },
                false,
                false
            ));
        }
        SHRINK => {
            p.mouse(WM_LBUTTONDOWN, center(p.frame(1).icon), 1);
            verify!(unsafe { GetCapture() } == hwnd);
            PREVIEW.set(Some(panel(available, 144)));
            unsafe {
                PostMessageW(Some(hwnd), WM_DISPLAYCHANGE, WPARAM(0), LPARAM(1))
                    .map_err(crate::shell::error)?
            };
        }
        _ => return Err("未知容量场景".into()),
    };
    let result = p.window.run_session(Some(session));
    unsafe {
        let _ = KillTimer(Some(hwnd), 97);
    }
    let expected = shortage(available, required);
    let suffix = match worker {
        CREATE => "，请先核对文件变动",
        PARTIAL => "；已完成 1 项，已跳过 1 项",
        _ => "",
    };
    let fatal = matches!(&result, Err(Stop::Restored(HostError::Capacity(_))))
        && result.map_err(String::from) == Err(format!("{expected}{suffix}；原图标层已恢复"));
    let retired = tree().is_none();
    let released = unsafe { GetCapture() } != hwnd && !p.window.controller.active();
    let unchanged = before == slots(p.dir)?;
    let disk = inventory(&dir, required)?.len();
    if worker == PARTIAL {
        println!(
            r#"{{"capacity":"partial","expected":{{"completed":1,"skipped":1}},"summary_preserved":{fatal}}}"#
        );
    }
    println!(
        r#"{{"capacity":"{worker}","expected":"fatal_capacity","available":{available},"required":{required},"disk":{disk},"old_model":{},"fatal":{fatal},"uia_retired":{retired},"capture_released":{released},"slots_unchanged":{unchanged}}}"#,
        p.window.state.borrow().items().len()
    );
    verify!(fatal && retired && released && unchanged && !TIMED_OUT.get());
    verify!(p.window.state.borrow().items().len() == n);
    let selection = p.selected();
    p.send(WM_KEYDOWN, VK_END.0 as usize, 1);
    verify!(p.selected() == selection);
    Ok(())
}

pub(crate) fn run(root: &Path, worker: &str) -> AppResult<()> {
    verify!(isolated() && root.parent() == Some(crate::fixture::target()?.as_path()));
    let _root = Bound::directory(root)?.lock_directory()?;
    let dir = root.join("items");
    if worker == EVENT {
        fs::create_dir(&dir).map_err(io)?;
    }
    let _items = Bound::directory(&dir)?.lock_directory()?;
    let n = match worker {
        EVENT => 6,
        REFRESH => 7,
        CREATE => 8,
        SHRINK | RELOAD | PARTIAL => 9,
        _ => return Err("未知容量检查".into()),
    };
    if worker == EVENT {
        for i in 0..n {
            add(&dir, i)?;
        }
    }
    let mut items = inventory(&dir, n)?;
    // Reverse the listing on restart. Focus and positions must follow files.
    if worker == RELOAD {
        items.reverse();
    }
    let dpi = if worker == REFRESH { 480 } else { 144 };
    println!(
        r#"{{"capacity":"{worker}","root":"target/{}","dpi":{dpi},"topology":"simulated"}}"#,
        root.file_name().unwrap().to_string_lossy()
    );
    let open = || Window::check_layout(items.clone(), root, None);
    if worker == RELOAD {
        let mut wide = panel(n, dpi);
        wide.bounds.right = n as i32 * crate::model::metrics(dpi).step_x;
        wide.bounds.bottom = 300;
        wide.monitors[0].work = wide.bounds;
        PREVIEW.set(Some(wide.clone()));
        let p = Probe {
            window: open()?,
            dir: root,
        };
        verify!(p.window.state.borrow().desktop.focus() == Some(n - 1));
        // The last folder's home is on the missing display. Its temporary
        // landing is not a preferred column on the primary.
        inspect(&p, &items, worker)?;
        let guest = p.frame(0).bounds;
        let boundary = (n - 1) as i32 * crate::model::metrics(dpi).step_x;
        split(&mut wide, boundary);
        PREVIEW.set(Some(wide));
        p.send(WM_DISPLAYCHANGE, 0, 0);
        p.window.check_error()?;
        for i in 0..n {
            let b = p.frame(i).bounds;
            verify!(p.window.state.borrow().desktop.hit(center(p.frame(i).icon)) == Some(i));
            verify!(b.left == (n - i - 1) as i32 * crate::model::metrics(dpi).step_x && b.top == 0);
        }
        let prior = [guest.left, guest.top];
        println!(
            r#"{{"capacity":"replug","temporary":{prior:?},"restored":[{boundary},0],"identity_hits":{n},"picture":"replug.png"}}"#
        );
        return p.capture("replug.png");
    }
    crate::live::capacity_host(
        || {
            PREVIEW.set(Some(panel(n - 1, dpi)));
            let before = slots(root)?;
            let refusal = open().err().ok_or("超容启动未拒绝")?;
            verify!(
                matches!(refusal, HostError::Capacity(_))
                    && refusal.message() == shortage(n - 1, n)
                    && slots(root)? == before
            );
            let mut full = panel(n, dpi);
            if worker == SHRINK {
                split(&mut full, panel(n - 1, dpi).bounds.right);
            }
            PREVIEW.set(Some(full));
            let p = Probe {
                window: open()?,
                dir: root,
            };
            p.window.state.borrow_mut().single_click = false;
            inspect(&p, &items, worker)?;
            if worker == EVENT {
                let mut tight = panel(n, dpi);
                tight.monitors[0].work.bottom = 20 + p.frame(0).line_px;
                p.relayout(tight)?;
                p.send(WM_MOUSEWHEEL, (120 << 16) | 8, 0);
                verify!(p.window.last_error.borrow().is_some());
                p.window.check_error()?;
                p.relayout(panel(n, dpi))?;
            }
            println!(
                r#"{{"capacity":"{worker}","startup_refused":true,"slots_preserved":true,"exact_fit_dpi":36}}"#
            );
            Ok(p)
        },
        |session, p| {
            let run = || exercise(p, session, worker, n);
            if worker == PARTIAL {
                operations::count_paste(run)
            } else {
                run()
            }
        },
    )
}

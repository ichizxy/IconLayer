//! Two processes on the same private desktop. Both use the normal preview
//! startup and shutdown paths, substituting only the LocalAppData resolver.
use super::*;
use crate::{
    fixture::{Samples, ShellSamples},
    menu::Source,
};
use std::os::windows::fs::OpenOptionsExt;
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

const MODES: [(Source, &str, i16); 2] = [
    (Source::Preview, "preview", 120),
    (Source::Shell, "shell-preview", -120),
];

struct Session<'a> {
    p: Probe<'a>,
    _samples: Option<Samples>,
}

impl<'a> Session<'a> {
    fn start(root: &'a Path, mode: Source) -> AppResult<Self> {
        let (samples, items) = match mode {
            Source::Preview => {
                let (samples, items) = Samples::create()?;
                (Some(samples), items)
            }
            Source::Shell => (None, ShellSamples::create(true)?.items),
            Source::Layer => return Err("只检查预览".into()),
        };
        let window = Window::check_preview(items, mode, root)?;
        window.state.borrow_mut().single_click = false;
        let p = Probe { window, dir: root };
        verify!(p.frames().len() == if mode == Source::Preview { 12 } else { 5 });
        Ok(Self {
            p,
            _samples: samples,
        })
    }

    fn close(self) -> AppResult<()> {
        let hwnd = self.p.window.hwnd;
        self.p.send(WM_CLOSE, 0, 0);
        self.p.window.run_session(None)?;
        drop(self);
        verify!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
        Ok(())
    }
}

fn report(
    root: &Path,
    name: &str,
    expected: &str,
    work: impl FnOnce() -> AppResult<String>,
) -> AppResult<()> {
    let result = work();
    let (status, actual, reason) = match &result {
        Ok(actual) => ("pass", actual.as_str(), ""),
        Err(err) => ("fail", "incomplete", err.as_str()),
    };
    let dir = root.file_name().unwrap().to_string_lossy();
    println!(
        r#"{{"preview":"{name}","expected":"{expected}","actual":"{actual}","status":"{status}","reason":{reason:?},"evidence":"target/{dir}/"}}"#
    );
    result.map(drop)
}

fn slots(dir: &Path) -> AppResult<[Vec<u8>; 2]> {
    Ok([
        fs::read(dir.join("layout-a.bin")).map_err(io)?,
        fs::read(dir.join("layout-b.bin")).map_err(io)?,
    ])
}

fn temporary(root: &Path, mode: Source, name: &str) -> AppResult<()> {
    report(
        root,
        name,
        "temporary; zoom works, no persistent writer, clean close",
        || {
            let session = Session::start(root, mode)?;
            let p = &session.p;
            verify!(view(p) == View::default());
            p.show()?;
            wheel(p, -120, true)?;
            verify!(view(p).size == IconSize::Small && p.window.save_layout()? == 0);
            p.ready()?;
            p.capture(&format!("{name}.png"))?;
            session.close()?;
            Ok("default -> small, generation 0, HWND closed".into())
        },
    )
}

pub(crate) fn peer(root: &Path) -> AppResult<()> {
    let _lease = Bound::directory(root)?.lock_directory()?;
    for (mode, name, _) in MODES {
        temporary(root, mode, &format!("{name}-parallel"))?;
    }
    Ok(())
}

fn read_only(path: &Path) -> AppResult<fs::File> {
    fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(io)
}

pub(crate) fn owners(root: &Path, run_peer: impl FnOnce() -> AppResult<()>) -> AppResult<()> {
    let _lease = Bound::directory(root)?.lock_directory()?;
    let layouts = root.join("IconLayer/layouts");
    let mut owners = Vec::new();
    for (mode, name, delta) in MODES {
        let session = Session::start(root, mode)?;
        let p = &session.p;
        verify!(p.window.save_layout()? == 1);
        wheel(p, delta, true)?;
        p.click(1, 0);
        let generation = p.window.save_layout()?;
        verify!(generation >= 2 && p.selected() == [1]);
        owners.push((session, mode, name, generation, slots(&layouts.join(name))?));
    }
    run_peer()?;
    for (session, mode, name, generation, original) in owners {
        let dir = layouts.join(name);
        let size = view(&session.p).size;
        verify!(slots(&dir)? == original && session.p.window.save_layout()? == generation);
        session.close()?;
        // Deny write sharing to a generated lock file. No ACL, user
        // profile, or system configuration changes are involved.
        let deny = read_only(&dir.join("layout.lock"))?;
        temporary(root, mode, &format!("{name}-unwritable"))?;
        drop(deny);
        report(
            root,
            &format!("{name}-reload"),
            "owner settings and focus reload; no selection",
            || {
                verify!(slots(&dir)? == original);
                let next = Session::start(root, mode)?;
                let p = &next.p;
                verify!(view(p).size == size && p.window.save_layout()? == generation);
                verify!(
                    p.selected().is_empty() && p.window.state.borrow().desktop.focus() == Some(1)
                );
                p.show()?;
                p.ready()?;
                p.capture(&format!("{name}-reload.png"))?;
                next.close()?;
                Ok(format!(
                    "{size:?}, focus 1, generation {generation}, both slots unchanged"
                ))
            },
        )?;
        report(
            root,
            &format!("{name}-lost-write"),
            "loss of write access during an edit is session-only",
            || {
                let next = Session::start(root, mode)?;
                let p = &next.p;
                let target = if generation.is_multiple_of(2) {
                    "layout-a.bin"
                } else {
                    "layout-b.bin"
                };
                let deny = read_only(&dir.join(target))?;
                wheel(p, if size == IconSize::Small { 120 } else { -120 }, true)?;
                verify!(view(p).size == IconSize::Medium && p.window.save_layout()? == 0);
                drop(deny);
                next.close()?;
                verify!(slots(&dir)? == original);
                Ok("medium, generation 0, both slots unchanged after close".into())
            },
        )?;
        // The newer format protects *both* files, even when the older
        // slot would otherwise qualify for quarantine.
        fs::write(dir.join("layout-a.bin"), b"broken").map_err(io)?;
        fs::write(dir.join("layout-b.bin"), b"ILYT\x03future").map_err(io)?;
        let future = slots(&dir)?;
        temporary(root, mode, &format!("{name}-future"))?;
        verify!(slots(&dir)? == future);
    }
    verify!(!layouts.join("desktop").exists());
    Ok(())
}

//! Exercise the registered COM object directly on owned windows. The actual
//! file/app operations are real Shell Drop calls, never synthetic mouse input.
use super::*;
use crate::{fixture, snapshot};
use std::{
    fs::{self, File},
    io::Write,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ClientToScreen,
        System::{Com::*, SystemServices::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, Interface, w},
};

macro_rules! require {
    ($condition:expr) => {
        if !$condition {
            return Err(format!("OLE:{}: {}", line!(), stringify!($condition)));
        }
    };
}

#[cfg(test)]
pub(super) mod drops;
mod guards;
mod motion;
mod private;
#[cfg(test)]
mod seam;
pub(crate) use motion::desktop_folder_round_trip;

const NONE: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(0);

fn screen(hwnd: HWND, pos: Point) -> AppResult<POINTL> {
    let mut pt = POINT { x: pos.x, y: pos.y };
    unsafe { ClientToScreen(hwnd, &mut pt) }
        .ok()
        .map_err(shell::error)?;
    Ok(POINTL { x: pt.x, y: pt.y })
}

/// Keep this on the same Controller used by the real preview's message loop.
impl Controller {
    pub(crate) fn verify_shield(&self, input: &OsString) -> AppResult<()> {
        let hwnd = self.0.hwnd;
        require!(crate::session::isolated() && self.0.blocked && self.0.registered.get());
        require!(unsafe { IsWindowVisible(hwnd) }.as_bool());
        require!(
            unsafe { RegisterDragDrop(hwnd, &self.0.target) }
                .is_err_and(|e| e.code() == DRAGDROP_E_ALREADYREGISTERED)
        );
        self.check_rejected(input, Point { x: 20, y: 20 }, None)?;
        println!(
            r#"{{"case":"closing_shield","visible":true,"registered":true,"effect":"none","status":"pass"}}"#
        );
        Ok(())
    }

    pub fn check_target(
        &self,
        names: &[OsString],
        client: Point,
        copy: bool,
        observe: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        let drag = self.prepare(names, false)?;
        let mods = if copy { MK_CONTROL } else { NONE };
        self.check_over(&drag.data, drag.allowed, client, mods, observe)
    }

    pub fn check_incoming(
        &self,
        names: &[OsString],
        client: Point,
        observe: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        // This object is not a source session. The same preview Host must
        // explicitly accept the isolated folder and reject other destinations.
        let external = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
        set_paths(&external, names, self.0.hwnd)?;
        self.check_over(&external, DROPEFFECT_COPY, client, MK_CONTROL, observe)
    }

    // If a callback is supplied the hover must succeed first. Replace
    // immediately before Drop: no extra DragOver may rescue a stale hit.
    pub(crate) fn check_rejected(
        &self,
        input: &OsString,
        client: Point,
        replace: Option<&dyn Fn() -> AppResult<()>>,
    ) -> AppResult<()> {
        let data = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
        set_paths(&data, std::slice::from_ref(input), self.0.hwnd)?;
        let target = &self.0.target;
        let pt = screen(self.0.hwnd, client)?;
        let expected = if replace.is_some() {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        let keys = MK_CONTROL | MK_LBUTTON;
        unsafe {
            let mut effect = DROPEFFECT_COPY;
            target
                .DragEnter(&data, keys, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == expected);
            effect = DROPEFFECT_COPY;
            target
                .DragOver(keys, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == expected);
            if let Some(change) = replace {
                change()?;
            }
            effect = DROPEFFECT_COPY;
            target
                .Drop(&data, MK_CONTROL, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_NONE && !self.active());
        }
        Ok(())
    }

    fn check_over(
        &self,
        data: &IDataObject,
        allowed: DROPEFFECT,
        client: Point,
        mods: MODIFIERKEYS_FLAGS,
        observe: impl FnOnce() -> AppResult<()>,
    ) -> AppResult<()> {
        let pt = screen(self.0.hwnd, client)?;
        let target = &self.0.target;
        let keys = mods | MK_LBUTTON;
        unsafe {
            let mut effect = allowed;
            target
                .DragEnter(data, keys, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect.contains(DROPEFFECT_COPY));
            effect = allowed;
            target
                .DragOver(keys, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect.contains(DROPEFFECT_COPY));
            if let Err(e) = observe() {
                let _ = target.DragLeave();
                return Err(e);
            }
            effect = allowed;
            target
                .Drop(data, mods, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_COPY);
        }
        Ok(())
    }

    pub fn check_layout(&self, names: &[OsString], client: Point) -> AppResult<()> {
        let stamps = || names.iter().map(|n| snapshot::stamp(n)).collect::<Vec<_>>();
        let before = stamps();
        let pt = screen(self.0.hwnd, client)?;
        let target = &self.0.target;
        let external = shell::data_object(names, self.0.hwnd)?;
        unsafe {
            let mut effect = EFFECTS;
            target
                .DragEnter(&external, MK_LBUTTON, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_NONE);
            target.DragLeave().map_err(shell::error)?;
            let drag = self.prepare(names, false)?;
            for pass in 0..2 {
                effect = drag.allowed;
                target
                    .DragEnter(&drag.data, MK_LBUTTON, pt, &mut effect)
                    .map_err(shell::error)?;
                require!(effect == DROPEFFECT_MOVE && self.0.layout.get());
                if pass == 0 {
                    target.DragLeave().map_err(shell::error)?;
                }
            }
            effect = drag.allowed;
            target
                .DragOver(MK_LBUTTON, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_MOVE);
            require!(drag.source.QueryContinueDrag(false, NONE) == DRAGDROP_S_DROP);
            effect = drag.allowed;
            target
                .Drop(&drag.data, NONE, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_MOVE && !self.0.layout.get());
            effect = drag.allowed;
            target
                .Drop(&drag.data, NONE, pt, &mut effect)
                .map_err(shell::error)?;
            require!(effect == DROPEFFECT_NONE && before == stamps());
        }
        Ok(())
    }
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

struct Site {
    available: Cell<bool>,
    commit_allowed: Cell<bool>,
    before_bind: RefCell<Option<Box<dyn FnOnce()>>>,
    item: RefCell<Hit>,
    highlight: Cell<Option<Point>>,
    commits: Cell<u32>,
    layout_only: Cell<bool>,
    reenter: RefCell<Option<IDropTarget>>,
}
impl Host for Site {
    fn available(&self) -> bool {
        self.available.get()
    }
    fn can_commit(&self) -> bool {
        if let Some(callback) = self.before_bind.take() {
            callback();
        }
        self.available.get() && self.commit_allowed.get()
    }
    fn hit(&self, _: Point, internal: bool) -> Hit {
        if self.layout_only.get() {
            return if internal { Hit::Layout } else { Hit::Reject };
        }
        self.item.borrow().clone()
    }
    fn feedback(&self, p: Option<Point>, _: bool) {
        self.highlight.set(p);
        if p.is_some()
            && let Some(target) = self.reenter.take()
        {
            unsafe {
                let _ = target.DragLeave();
            }
        }
    }
    fn commit(&self, _: Point, _: &Hit, _: &[OsString]) -> bool {
        self.commits.set(self.commits.get() + 1);
        true
    }
    // The probe only enters and leaves the bin. Host::recycle defaults to refusal.
    fn can_recycle(&self, _: Option<&[Bound]>, _: bool) -> bool {
        true
    }
    fn shell_drop(&self, _: bool) {}
    fn drag_image(&self) -> Option<(Image, Point)> {
        None
    }
}

const ITEM: Point = Point { x: 92, y: 80 };

struct Probe {
    controller: Controller,
    site: Rc<Site>,
    pt: POINTL,
    _window: Window,
}

impl Probe {
    fn new() -> AppResult<Self> {
        let window = Window(
            unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    w!("BUTTON"),
                    w!("OLE fixture"),
                    WS_POPUP,
                    -640,
                    0,
                    640,
                    480,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .map_err(shell::error)?,
        );
        let site = Rc::new(Site {
            available: Cell::new(true),
            commit_allowed: Cell::new(true),
            before_bind: RefCell::default(),
            item: RefCell::new(Hit::Reject),
            highlight: Cell::new(None),
            commits: Cell::new(0),
            layout_only: Cell::new(false),
            reenter: RefCell::default(),
        });
        let pt = screen(window.0, ITEM)?;
        let controller = Controller::new(window.0, site.clone())?;
        Ok(Self {
            controller,
            site,
            pt,
            _window: window,
        })
    }

    fn enter(
        &self,
        name: &Path,
        data: &IDataObject,
        keys: MODIFIERKEYS_FLAGS,
    ) -> AppResult<DROPEFFECT> {
        self.site.item.replace(Hit::Shell(name.into()));
        let mut effect = EFFECTS;
        unsafe {
            self.controller
                .0
                .target
                .DragEnter(data, keys, self.pt, &mut effect)
        }
        .map_err(shell::error)?;
        require!(self.site.highlight.get().is_some() == (effect != DROPEFFECT_NONE));
        Ok(effect)
    }

    fn over(&self, keys: MODIFIERKEYS_FLAGS) -> AppResult<DROPEFFECT> {
        let mut effect = EFFECTS;
        unsafe {
            self.controller
                .0
                .target
                .DragOver(keys, self.pt, &mut effect)
        }
        .map_err(shell::error)?;
        Ok(effect)
    }

    fn release(&self, data: &IDataObject, keys: MODIFIERKEYS_FLAGS) -> AppResult<DROPEFFECT> {
        let mut effect = EFFECTS;
        unsafe {
            self.controller
                .0
                .target
                .Drop(data, keys, self.pt, &mut effect)
        }
        .map_err(shell::error)?;
        require!(self.site.highlight.get().is_none());
        Ok(effect)
    }

    fn deliver(
        &self,
        name: &Path,
        data: &IDataObject,
        mods: MODIFIERKEYS_FLAGS,
    ) -> AppResult<DROPEFFECT> {
        let enter = self.enter(name, data, mods | MK_LBUTTON)?;
        let over = self.over(mods | MK_LBUTTON)?;
        if enter == DROPEFFECT_NONE || over == DROPEFFECT_NONE {
            return Err(format!("拒绝 {name:?}: enter={enter:?}, over={over:?}"));
        }
        let result = self.release(data, mods)?;
        println!(
            "Shell {name:?}: keys={} enter={} over={} return={}",
            mods.0, enter.0, over.0, result.0
        );
        Ok(over)
    }
}

fn io(e: std::io::Error) -> String {
    e.to_string()
}

fn link(path: &Path, target: &Path, cwd: Option<&Path>) -> AppResult<()> {
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        shortcut
            .SetPath(&HSTRING::from(target))
            .map_err(shell::error)?;
        if let Some(cwd) = cwd {
            shortcut
                .SetArguments(w!("--固定 \"保留 空格\""))
                .map_err(shell::error)?;
            shortcut
                .SetWorkingDirectory(&HSTRING::from(cwd))
                .map_err(shell::error)?;
            shortcut.SetShowCmd(SW_HIDE).map_err(shell::error)?;
        }
        let file: IPersistFile = shortcut.cast().map_err(shell::error)?;
        file.Save(&HSTRING::from(path), true).map_err(shell::error)
    }
}

fn folder(root: &Path, name: &str) -> AppResult<PathBuf> {
    let dir = root.join(name);
    fs::create_dir(&dir).map_err(io)?;
    Ok(dir)
}

fn record(log: &mut File, test: &str, evidence: &str) -> AppResult<()> {
    println!("PASS {test}: {evidence}");
    writeln!(log, "PASS\t{test}\t{evidence}").map_err(io)
}

/// A non-Explorer application need not expose CIDA or Shell interfaces.
/// Supply only CF_HDROP without reading or modifying the system clipboard.
pub(crate) fn set_paths(data: &IDataObject, paths: &[OsString], hwnd: HWND) -> AppResult<()> {
    let source = shell::data_object(paths, hwnd)?;
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    unsafe {
        let mut medium = source.GetData(&format).map_err(shell::error)?;
        if let Err(e) = data.SetData(&format, &medium, true) {
            ReleaseStgMedium(&mut medium);
            return Err(shell::error(e));
        }
    }
    Ok(())
}

fn eventually(mut condition: impl FnMut() -> bool) -> AppResult<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        if Instant::now() >= deadline {
            return Err("Shell 操作结果超时".into());
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn verify_link(dir: &Path, expected: &Path) -> AppResult<()> {
    eventually(|| fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_some()))?;
    let files = fs::read_dir(dir)
        .map_err(io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    require!(files.len() == 1);
    verify_link_path(&files[0].path(), expected)
}

fn verify_link_path(path: &Path, expected: &Path) -> AppResult<()> {
    unsafe {
        let shortcut: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(shell::error)?;
        let file: IPersistFile = shortcut.cast().map_err(shell::error)?;
        file.Load(&HSTRING::from(path), STGM_READ)
            .map_err(shell::error)?;
        let mut buf = vec![0u16; 32768];
        shortcut
            .GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .map_err(shell::error)?;
        let end = buf.iter().position(|c| *c == 0).ok_or("快捷方式路径截断")?;
        let path = PathBuf::from(OsString::from_wide(&buf[..end]));
        require!(path == expected && path.is_file());
    }
    Ok(())
}

fn transfers(probe: &Probe, root: &Path, paths: &[OsString], log: &mut File) -> AppResult<()> {
    let first = Path::new(&paths[0]);
    let second = Path::new(&paths[1]);
    let verify = |dir: &Path| -> AppResult<()> {
        let a = dir.join(first.file_name().unwrap());
        let b = dir.join(second.file_name().unwrap());
        eventually(|| a.is_file() && b.is_file())?;
        require!(fs::read(a).map_err(io)? == b"first" && fs::read(b).map_err(io)? == b"second");
        Ok(())
    };
    let copy = folder(root, "copy")?;
    let data = unsafe { SHCreateDataObject(None, None, None) }.map_err(shell::error)?;
    set_paths(&data, paths, probe.controller.0.hwnd)?;
    require!(probe.deliver(&copy, &data, MK_CONTROL)? == DROPEFFECT_COPY);
    verify(&copy)?;
    verify(root)?;
    record(
        log,
        "incoming-copy",
        "Ctrl: two native copies, sources unchanged",
    )?;
    let linked = folder(root, "linked folder")?;
    let shortcut = root.join("folder.lnk");
    link(&shortcut, &linked, None)?;
    let drag = probe.controller.prepare(paths, false)?;
    require!(probe.deliver(&shortcut, &drag.data, MK_CONTROL)? == DROPEFFECT_COPY);
    drop(drag);
    verify(&linked)?;
    verify(root)?;
    record(
        log,
        "folder-link",
        "Ctrl: two copies in saved directory target",
    )?;
    for (key, label) in [
        (MODIFIERKEYS_FLAGS(MK_ALT), "alt"),
        (MK_CONTROL | MK_SHIFT, "ctrl-shift"),
    ] {
        let folder = folder(root, label)?;
        let drag = probe.controller.prepare(&paths[..1], false)?;
        require!(probe.deliver(&folder, &drag.data, key)? == DROPEFFECT_LINK);
        drop(drag);
        verify_link(&folder, first)?;
        verify(root)?;
        record(log, label, "IPersistFile + IShellLinkW: original path")?;
    }
    let moved = folder(root, "move")?;
    let drag = probe.controller.prepare(paths, false)?;
    require!(probe.deliver(&moved, &drag.data, MK_SHIFT)? == DROPEFFECT_MOVE);
    drop(drag);
    verify(&moved)?;
    require!(!first.try_exists().map_err(io)? && !second.try_exists().map_err(io)?);
    verify(&copy)?;
    verify(&linked)?;
    record(
        log,
        "move",
        "Shift: two destination files, both originals absent",
    )
}

fn run(root: &Path, log: &mut File) -> AppResult<()> {
    let probe = Probe::new()?;
    let _lease = snapshot::Bound::directory(root)?.lock_directory()?;
    let (exe, report) = fixture::receipt(root)?;
    let cwd = folder(root, "工作 目录")?;
    let shortcut = root.join("启动 接收器.lnk");
    link(&shortcut, &exe, Some(&cwd))?;
    fixture::witness::register(&exe, &shortcut, &cwd, "--固定 \"保留 空格\"")?;
    let first = root.join("一 份.txt");
    let second = root.join("two & 2.txt");
    fs::write(&first, b"first").map_err(io)?;
    fs::write(&second, b"second").map_err(io)?;
    let paths = [
        first.clone().into_os_string(),
        second.clone().into_os_string(),
    ];
    let data = shell::data_object(&paths, probe.controller.0.hwnd)?;
    let _exe_lock = fixture::witness::gate(exe.as_os_str())?;
    probe.deliver(&exe, &data, NONE)?;
    fixture::verify(&report, &paths, None)?;
    fs::rename(&report, root.join("app.utf16")).map_err(io)?;
    record(log, "application", "app.utf16: exact two paths")?;
    let _link_lock = fixture::witness::gate(shortcut.as_os_str())?;
    let drag = probe.controller.prepare(&paths, false)?;
    probe.deliver(&shortcut, &drag.data, NONE)?;
    let mut args = vec![OsString::from("--固定"), OsString::from("保留 空格")];
    args.extend_from_slice(&paths);
    fixture::verify(&report, &args, Some(&cwd))?;
    drop(drag);
    record(
        log,
        "application-link",
        "received.utf16: arguments, two paths, cwd",
    )?;
    guards::run(&probe, root, &paths, log)?;
    private::run(&paths, root, log)?;
    transfers(&probe, root, &paths, log)
}

pub fn check() -> AppResult<()> {
    let time = std::time::UNIX_EPOCH
        .elapsed()
        .map_err(|e| e.to_string())?
        .as_millis();
    let root = folder(
        &fixture::target()?,
        &format!("ole-{}-{time}", std::process::id()),
    )?;
    println!("OLE fixtures: {}", fixture::evidence(&root));
    let mut log = File::create_new(root.join("checks.tsv")).map_err(io)?;
    writeln!(log, "status\tcase\tevidence").map_err(io)?;
    if let Err(error) = run(&root, &mut log) {
        writeln!(log, "FAIL\tOLE\t{error}").map_err(io)?;
        return Err(error);
    }
    record(&mut log, "drag-drop", "checks.tsv")
}

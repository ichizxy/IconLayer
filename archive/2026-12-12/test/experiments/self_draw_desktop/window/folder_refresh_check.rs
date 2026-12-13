//! Isolated folder-content and icon refresh diagnostic. No real desktop input,
//! window activation, filesystem change outside a newly owned fixture, or
//! change to the already running takeover process.
use super::*;
use crate::{
    desktop::Raster,
    fixture::{Fixture, PreviewHost},
};
use std::{
    io::Write,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{Foundation::RECT, System::Com::*, UI::Shell::*},
    core::{Interface, PCWSTR},
};

const DEST: &str = "01 目标文件夹";
const SOURCE: &str = "02-drag.bmp";
const EXTERNAL: &str = "03-added.bmp";
const GUARD: &str = ".self-draw-desktop-fixture";

struct FixtureDir(PathBuf);
impl Drop for FixtureDir {
    fn drop(&mut self) {
        // Remove only our exact files and empty owned directories. The fixture
        // uses a new unique direct child, not an arbitrary passed path.
        if fs::read(self.0.join(GUARD)).ok().as_deref() != Some(b"self-draw-desktop-fixture-v1") {
            return;
        }
        for path in [
            self.0.join(DEST).join(SOURCE),
            self.0.join(DEST).join(EXTERNAL),
            self.0.join(SOURCE),
        ] {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(self.0.join(DEST));
        let _ = fs::remove_file(self.0.join(GUARD));
        let _ = fs::remove_dir(&self.0);
    }
}

fn bmp(path: &Path, w: u32, h: u32, pixels: &[u8]) -> Result<()> {
    assert_eq!(pixels.len(), (4 * w * h) as usize);
    let size = pixels.len() as u32;
    let mut f = fs::File::create(path)?;
    f.write_all(b"BM")?;
    f.write_all(&(54 + size).to_le_bytes())?;
    f.write_all(&[0; 4])?;
    f.write_all(&54u32.to_le_bytes())?;
    f.write_all(&40u32.to_le_bytes())?;
    f.write_all(&w.to_le_bytes())?;
    f.write_all(&(-(h as i32)).to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&32u16.to_le_bytes())?;
    f.write_all(&[0; 24])?;
    f.write_all(pixels)?;
    Ok(())
}
fn synthetic(path: &Path, change: bool) -> Result<()> {
    let mut bytes = Vec::with_capacity(96 * 64 * 4);
    for y in 0..64 {
        for x in 0..96 {
            bytes.extend(if (x / 16 + y / 16) % 2 == 0 {
                [220, 60, 245, 255]
            } else if change {
                [25, 235, 80, 255]
            } else {
                [36, 183, 251, 255]
            });
        }
    }
    bmp(path, 96, 64, &bytes)
}
fn contrast(a: &Raster, b: &Raster) -> usize {
    assert_eq!((a.width, a.height), (b.width, b.height));
    a.bytes
        .chunks_exact(4)
        .zip(b.bytes.chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count()
}
fn icon_bmp(path: &Path, icon: &Raster) -> Result<()> {
    let mut out = icon.bytes.clone();
    for px in out.chunks_exact_mut(4) {
        let inv = 255 - u16::from(px[3]);
        for (x, bg) in px[..3].iter_mut().zip([64, 48, 32]) {
            *x = (u16::from(*x) + (bg * inv + 127) / 255).min(255) as u8;
        }
        px[3] = 255;
    }
    bmp(path, icon.width, icon.height, &out)
}

struct HeldWindow {
    hwnd: HWND,
    state: Option<Box<Window>>,
}
impl HeldWindow {
    fn new() -> Result<Self> {
        let class = w!("DesktopOrganizer.SelfDrawDesktop.FolderRefreshProbe.v1");
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            let wc = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                w!("Folder refresh isolation"),
                WS_POPUP,
                -30000,
                -30000,
                680,
                490,
                None,
                None,
                Some(instance),
                None,
            )?;
            Ok(Self { hwnd, state: None })
        }
    }
    fn bind(&mut self, host: Rc<dyn Host>, model: Model) {
        let state = Box::new(Window {
            folder_icons: Window::watch_folders(self.hwnd, &model),
            host,
            model: RefCell::new(model),
            busy: Cell::new(false),
            inspect: None,
            transfer: RefCell::new(None),
            target_cache: Default::default(),
        });
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, &*state as *const Window as isize);
        }
        self.state = Some(state);
    }
    fn window(&self) -> &Window {
        self.state.as_ref().expect("bound fixture")
    }
}
impl Drop for HeldWindow {
    fn drop(&mut self) {
        if let Some(state) = &self.state {
            state.folder_icons.borrow_mut().take();
        }
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

struct Browser(IExplorerBrowser);
impl Browser {
    fn open(hwnd: HWND, dest: &Path) -> Result<Self> {
        unsafe {
            let browser: IExplorerBrowser =
                CoCreateInstance(&ExplorerBrowser, None, CLSCTX_INPROC_SERVER)?;
            let this = Self(browser);
            this.0
                .SetOptions(EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE)?;
            this.0.Initialize(
                hwnd,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 620,
                    bottom: 440,
                },
                Some(&FOLDERSETTINGS {
                    ViewMode: FVM_DETAILS.0 as u32,
                    fFlags: 0,
                }),
            )?;
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(shell::wide(dest).as_ptr()), None)?;
            this.0.BrowseToObject(&item, SBSP_ABSOLUTE)?;
            Ok(this)
        }
    }
    fn shown(&self) -> Result<(usize, Vec<String>)> {
        unsafe {
            let view: IFolderView2 = self.0.GetCurrentView()?;
            let hwnd = view.cast::<IShellView>()?.GetWindow()?.0 as usize;
            let count = view.ItemCount(SVGIO_ALLVIEW)?;
            let mut names = Vec::with_capacity(count as usize);
            if count != 0 {
                let array: IShellItemArray = view.Items(SVGIO_ALLVIEW)?;
                for i in 0..array.GetCount()? {
                    let label = crate::desktop::ShellText(
                        array
                            .GetItemAt(i)?
                            .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)?,
                    );
                    names.push(label.0.to_string()?);
                }
            }
            names.sort();
            Ok((hwnd, names))
        }
    }
}
impl Drop for Browser {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Destroy();
        }
    }
}

fn pump() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
fn await_state(mut check: impl FnMut() -> bool, ms: u64) -> Option<u128> {
    let start = Instant::now();
    loop {
        pump();
        if check() {
            return Some(start.elapsed().as_millis());
        }
        if start.elapsed() >= Duration::from_millis(ms) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}
fn names(path: &Path) -> Result<Vec<String>> {
    let mut entries = fs::read_dir(path)?
        .map(|row| row.map(|v| v.file_name().to_string_lossy().into_owned()))
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}
fn icon(win: &HeldWindow, path: &Path) -> Result<Raster> {
    win.window()
        .model
        .borrow()
        .entries
        .iter()
        .find(|e| e.path == path)
        .map(|e| clone_icon(&e.icon))
        .ok_or_else(|| "预览缺少目录图标".into())
}

fn clone_icon(icon: &Raster) -> Raster {
    Raster {
        width: icon.width,
        height: icon.height,
        bytes: icon.bytes.clone(),
    }
}

struct Observations<'a> {
    window: &'a HeldWindow,
    browser: &'a Browser,
    original_view: usize,
    root: &'a Path,
    dest: &'a Path,
    output: &'a Path,
    first: Raster,
    last: Raster,
    rows: Vec<Value>,
}
impl Observations<'_> {
    fn record(&mut self, stage: &str, expected: &[&str], wait_refresh: u64) -> Result<()> {
        let since = Instant::now();
        let mut first_icon_change = None;
        let mut capture_icon_time = || {
            if first_icon_change.is_none()
                && self
                    .window
                    .window()
                    .model
                    .borrow()
                    .entries
                    .iter()
                    .any(|entry| entry.path == self.dest && entry.icon.bytes != self.last.bytes)
            {
                first_icon_change = Some(since.elapsed().as_millis());
            }
        };
        let visible_at = await_state(
            || {
                capture_icon_time();
                self.browser.shown().is_ok_and(|(_, names)| {
                    names
                        .iter()
                        .map(String::as_str)
                        .eq(expected.iter().copied())
                })
            },
            3_200,
        );
        let _ = await_state(
            || {
                capture_icon_time();
                false
            },
            wait_refresh,
        );
        let (view, visible) = self.browser.shown()?;
        let disk = names(self.dest)?;
        let retained = icon(self.window, self.dest)?;
        if view != self.original_view
            || !disk.iter().map(String::as_str).eq(expected.iter().copied())
            || !visible
                .iter()
                .map(String::as_str)
                .eq(expected.iter().copied())
        {
            return Err(format!("{stage}: 磁盘与同一 Shell 窗口未达到夹具状态").into());
        }
        // A new Shell image request in the *same process*, not a cached entry
        // from the currently open preview. It never mutates that preview.
        let window = self.window.window();
        let size = window.model.borrow().profile.icon;
        let fresh = window.host.folder_icon(self.dest, size)?;
        let row = json!({"stage":stage,"unchanged_open_shell_view":view==self.original_view,"disk_entries":disk,"opened_shell_view_entries":visible,"expected":expected,"shell_update_observed_ms_after_checkpoint":visible_at,"icon_change_observed_ms_after_checkpoint":first_icon_change,"preview_icon_changed_pixels_since_previous":contrast(&retained,&self.last),"preview_icon_changed_pixels_vs_initial_empty":contrast(&retained,&self.first),"fresh_shell_changed_pixels_vs_initial_empty":contrast(&fresh,&self.first),"preview_vs_fresh_shell_differing_pixels":contrast(&retained,&fresh),"source_at_fixture_top_level":self.root.join(SOURCE).is_file(),"last_preview_action":window.model.borrow().last});
        icon_bmp(&self.output.join(format!("{stage}-preview.bmp")), &retained)?;
        icon_bmp(&self.output.join(format!("{stage}-fresh.bmp")), &fresh)?;
        self.last = retained;
        self.rows.push(row);
        fs::write(
            self.output.join("steps.json"),
            serde_json::to_vec_pretty(&self.rows)?,
        )?;
        Ok(())
    }
    fn drop_in(&self, copy: bool) -> Result<()> {
        let window = self.window.window();
        let (source, target) = {
            let mut model = window.model.borrow_mut();
            model.pointer = Some(Point { x: 50, y: 30 });
            model.modifiers = Modifiers {
                ctrl: copy,
                ..Modifiers::default()
            };
            let find = |p: &Path| {
                model
                    .entries
                    .iter()
                    .find(|e| e.path == p)
                    .map(|e| e.id)
                    .ok_or("预览缺少投放项目")
            };
            (find(&self.root.join(SOURCE))?, find(self.dest)?)
        };
        window.execute(
            self.window.hwnd,
            Action::Drop {
                items: vec![source],
                target,
            },
        )
    }
}

#[test]
#[ignore = "explicit isolated filesystem and Shell folder icon experiment"]
fn folder_content_and_desktop_icon_refresh() -> Result<()> {
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    unsafe {
        OleInitialize(None)?;
    }
    let _ole = Ole;
    let base = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join("test/output/self-draw-desktop");
    fs::create_dir_all(&base)?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = base.join(format!(
        "folder-check-fixture-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir(&root)?;
    let _cleanup = FixtureDir(root.clone());
    fs::write(root.join(GUARD), b"self-draw-desktop-fixture-v1")?;
    let dest = root.join(DEST);
    fs::create_dir(&dest)?;
    synthetic(&root.join(SOURCE), false)?;
    let output = base.join("folder-check");
    fs::create_dir_all(&output)?;
    let mut win = HeldWindow::new()?;
    let foreground = unsafe { GetForegroundWindow() };
    let browser = Browser::open(win.hwnd, &dest)?;
    if await_state(|| browser.shown().is_ok(), 4_000).is_none() {
        return Err("夹具 ExplorerBrowser 未打开".into());
    }
    let (view, _) = browser.shown()?;
    let area = Area::current(HWND::default())?;
    let host: Rc<dyn Host> = Rc::new(PreviewHost::new(
        Fixture::prepare(Some(root.clone()))?,
        true,
    )?);
    win.bind(host.clone(), Model::new(&*host, area, 144)?);
    win.window()
        .model
        .borrow_mut()
        .paint(win.hwnd, &*win.window().host)?;
    let first = icon(&win, &dest)?;
    let mut obs = Observations {
        window: &win,
        browser: &browser,
        original_view: view,
        root: &root,
        dest: &dest,
        output: &output,
        first: clone_icon(&first),
        last: first,
        rows: Vec::new(),
    };
    obs.record("00-empty", &[], 0)?;
    synthetic(&dest.join(EXTERNAL), true)?;
    obs.record("01-external-add", &[EXTERNAL], 1450)?;
    fs::remove_file(dest.join(EXTERNAL))?;
    obs.record("02-external-delete", &[], 350)?;
    obs.drop_in(true)?;
    obs.record("03-preview-copy-in", &[SOURCE], 1450)?;
    fs::remove_file(dest.join(SOURCE))?;
    obs.record("04-remove-copy", &[], 400)?;
    obs.drop_in(false)?;
    obs.record("05-preview-move-in", &[SOURCE], 1600)?;
    let drag = FolderDrag::new(win.hwnd, &[dest.join(SOURCE)], &root)?;
    let effect = drag.finish(
        POINT {
            x: -29900,
            y: -29900,
        },
        Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    )?;
    obs.record("06-shell-move-out", &[], 1700)?;
    // Diagnostic only: establish a known empty-preview state without making
    // a new window, before a separate nested deletion from a full preview.
    let changed = win.window().model.borrow_mut().reconcile(&*host)?;
    obs.record("07-diagnostic-root-reconcile", &[], 0)?;
    obs.drop_in(false)?;
    obs.record("08-preview-move-in-again", &[SOURCE], 1600)?;
    {
        let mut model = win.window().model.borrow_mut();
        let id = model
            .entries
            .iter()
            .find(|entry| entry.path == dest)
            .ok_or("目标目录不在模型中")?
            .id;
        let hit = model
            .visuals
            .iter()
            .find(|item| item.item.id == id)
            .ok_or("目标目录未布局")?
            .item
            .icon;
        let pick = Point {
            x: (hit.left + hit.right) / 2,
            y: (hit.top + hit.bottom) / 2,
        };
        let _ = model.send(Event::Focus(true));
        let _ = model.send(Event::LeftDown(pick, Modifiers::default(), 0));
        let _ = model.send(Event::LeftUp(pick, Modifiers::default(), 15));
        assert_eq!(model.input.focus(), Some(id));
    }
    let selection = || {
        let model = win.window().model.borrow();
        (
            model.input.selected().clone(),
            model.input.focus(),
            model.input.anchor(),
            model.positions.clone(),
        )
    };
    let before_delete = selection();
    fs::remove_file(dest.join(SOURCE))?;
    obs.record("09-external-delete-from-full", &[], 1750)?;
    assert_eq!(
        before_delete,
        selection(),
        "单项缩略图刷新改变了焦点、选择、锚点或位置"
    );
    assert!(
        obs.rows
            .iter()
            .all(|row| row["preview_vs_fresh_shell_differing_pixels"] == 0),
        "至少一项的缩略图未在有界窗口内追上 Shell 当前像素，详见 steps.json"
    );
    let truth = json!({"scope":"disposable fixture; one unchanged offscreen ExplorerBrowser and one offscreen preview window; real Shell OLE calls inside fixture; no captured or injected mouse/keyboard","same_foreground":unsafe{GetForegroundWindow()}==foreground,"shell_move_out_effect":effect_name(effect),"manually_requested_root_reconcile_after_move_out":changed,"deletion_preserved_selection_focus_anchor_and_positions":true,"stages":obs.rows});
    fs::write(
        output.join("folder-refresh.json"),
        serde_json::to_vec_pretty(&truth)?,
    )?;
    Ok(())
}

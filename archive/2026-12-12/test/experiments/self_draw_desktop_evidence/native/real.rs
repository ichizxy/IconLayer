//! Opt-in human-authorized test of the actual Explorer desktop. Existing item
//! identities are compared in memory; only synthetic fixture names leave it.
use super::*;
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    io::Write,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    System::SystemInformation::GetTickCount,
    UI::Accessibility::{CUIAutomation, IUIAutomation, UIA_ListItemControlTypeId},
};

const MARKER_TEXT: &[u8] = b"self-draw-desktop-fixture-v1";
const BODY: &[u8] = b"Disposable self-draw desktop test file.\n";
const MARK_FILE: &str = "验收-安全目录标记.txt";
const RESULTS_DIR: &str = "real-desktop-test";

struct Live {
    view: IFolderView2,
    folder: IShellFolder,
    list: HWND,
    thread: u32,
    origin: POINT,
    step: POINT,
}
struct Item {
    key: String,
    p: POINT,
    index: i32,
}
struct Snapshot {
    items: Vec<Item>,
    selected: BTreeSet<String>,
    focus: Option<String>,
    anchor: Option<String>,
    anchor_query_ok: bool,
}

impl Live {
    fn get() -> Result<Self> {
        unsafe {
            let (shell, view) = desktop()?;
            let list = FindWindowExW(Some(shell.GetWindow()?), None, w!("SysListView32"), None)?;
            let thread = GetWindowThreadProcessId(list, None);
            if thread == 0 || !IsWindowVisible(list).as_bool() || IsHungAppWindow(list).as_bool() {
                return Err("Explorer desktop not visible/responsive".into());
            }
            let mut origin = POINT::default();
            let mut step = POINT::default();
            if !ClientToScreen(list, &mut origin).as_bool() {
                return Err("No actual desktop origin".into());
            }
            view.GetSpacing(&mut step)?;
            let folder = view.GetFolder()?;
            Ok(Self {
                view,
                folder,
                list,
                thread,
                origin,
                step,
            })
        }
    }
    fn identity(&self, pidl: &Pidl) -> Result<String> {
        unsafe {
            let child: IShellItem = SHCreateItemWithParent(None, &self.folder, pidl.0)?;
            let name = child.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
            let key = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(key?)
        }
    }
    fn snapshot(&self) -> Result<Snapshot> {
        unsafe {
            let mut items = Vec::new();
            for index in 0..self.view.ItemCount(SVGIO_ALLVIEW)? {
                let pidl = Pidl(self.view.Item(index)?);
                let p = self.view.GetItemPosition(pidl.0)?;
                items.push(Item {
                    key: self.identity(&pidl)?,
                    p,
                    index,
                });
            }
            let name = |idx: Option<i32>| {
                idx.and_then(|i| items.iter().find(|v| v.index == i))
                    .map(|v| v.key.clone())
            };
            let focus = name(self.view.GetFocusedItem().ok());
            let raw_anchor = self.view.GetSelectionMarkedItem();
            let anchor_query_ok = raw_anchor.is_ok();
            let anchor = name(raw_anchor.ok());
            let count = self.view.ItemCount(SVGIO_SELECTION)?;
            let (mut selected, mut idx) = (BTreeSet::new(), -1);
            for _ in 0..count {
                idx = self.view.GetSelectedItem(idx)?;
                selected.insert(name(Some(idx)).ok_or("Selected item identity absent")?);
            }
            if selected.len() != count as usize {
                return Err("Selection changed during read".into());
            }
            Ok(Snapshot {
                items,
                selected,
                focus,
                anchor,
                anchor_query_ok,
            })
        }
    }
    fn gui(&self) -> Result<GUITHREADINFO> {
        let mut g = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        unsafe { GetGUIThreadInfo(self.thread, &mut g)? };
        Ok(g)
    }
    fn screen(&self, p: POINT) -> POINT {
        pt(p.x + self.origin.x, p.y + self.origin.y)
    }
    fn exposed(&self, r: RECT) -> bool {
        for y in (r.top..r.bottom)
            .step_by(12)
            .chain(std::iter::once(r.bottom - 1))
        {
            for x in (r.left..r.right)
                .step_by(12)
                .chain(std::iter::once(r.right - 1))
            {
                if unsafe { WindowFromPoint(self.screen(pt(x, y))) } != self.list {
                    return false;
                }
            }
        }
        true
    }
    fn place(&self, key: &str, p: POINT) -> Result<()> {
        let fresh = self.snapshot()?;
        let item = fresh
            .items
            .iter()
            .find(|v| v.key == key)
            .ok_or("Owned fixture item is no longer in the view")?;
        let pidl = Pidl(unsafe { self.view.Item(item.index)? });
        if self.identity(&pidl)? != key {
            return Err(
                "View identity at the given fixture index changed; not moving any item".into(),
            );
        }
        unsafe {
            self.view.SelectAndPositionItems(
                1,
                &pidl.0.cast_const(),
                Some(&p),
                SVSI_POSITIONITEM.0 as u32,
            )?;
        }
        Ok(())
    }
    fn send(&self, msg: u32, flags: usize, p: POINT) -> Result<()> {
        if !self.exposed(rc(p.x, p.y, p.x + 1, p.y + 1)) {
            return Err("Input point no longer on desktop; no command sent".into());
        }
        let xy = ((p.x as u32 & 0xffff) | ((p.y as u32) << 16)) as isize;
        unsafe { PostMessageW(Some(self.list), msg, WPARAM(flags), LPARAM(xy))? };
        Ok(())
    }
    fn click(&self, p: POINT, mods: usize) -> Result<()> {
        self.send(WM_LBUTTONDOWN, mods | 1, p)?;
        self.send(WM_LBUTTONUP, mods, p)?;
        pump(330);
        Ok(())
    }
    fn cancel_menu(&self, owner: HWND) -> Result<()> {
        if owner.is_invalid() || unsafe { GetWindowThreadProcessId(owner, None) } != self.thread {
            return Err("Menu owner not on the desktop thread".into());
        }
        unsafe {
            PostMessageW(
                Some(owner),
                WM_KEYDOWN,
                WPARAM(VK_ESCAPE.0 as usize),
                LPARAM(1),
            )?;
        }
        pump(350);
        if !self.gui()?.hwndMenuOwner.is_invalid() {
            unsafe {
                let _ = SendMessageTimeoutW(
                    owner,
                    WM_CANCELMODE,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    500,
                    None,
                );
            }
            pump(350);
        }
        Ok(())
    }
    fn restore(&self, before: &Snapshot) -> Result<()> {
        let now = self.snapshot()?;
        if now.selected == before.selected
            && now.focus == before.focus
            && now.anchor == before.anchor
        {
            return Ok(());
        }
        unsafe {
            self.view.SelectItem(-1, SVSI_DESELECTOTHERS.0 as u32)?;
            for item in &now.items {
                if before.selected.contains(&item.key) {
                    self.view.SelectItem(item.index, SVSI_SELECT.0 as u32)?;
                }
            }
            if let Some(i) = now
                .items
                .iter()
                .find(|v| Some(&v.key) == before.focus.as_ref())
            {
                self.view.SelectItem(i.index, SVSI_FOCUSED.0 as u32)?;
            }
            if let Some(i) = now
                .items
                .iter()
                .find(|v| Some(&v.key) == before.anchor.as_ref())
            {
                self.view.SelectItem(i.index, SVSI_SELECTIONMARK.0 as u32)?;
            }
        }
        pump(160);
        Ok(())
    }
}

fn pt(x: i32, y: i32) -> POINT {
    POINT { x, y }
}
fn pair(p: POINT) -> [i32; 2] {
    [p.x, p.y]
}
fn rc(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
fn rect(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}
fn idle() -> u32 {
    let mut i = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    if unsafe { GetLastInputInfo(&mut i) }.as_bool() {
        unsafe { GetTickCount() }.wrapping_sub(i.dwTime) / 1000
    } else {
        0
    }
}
pub(super) fn read_desktop_dir() -> Result<PathBuf> {
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None)? };
    let root = unsafe { raw.to_string() };
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    let root = PathBuf::from(root?);
    let valid = matches!(root.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)));
    let redirect = ["OneDrive", "OneDriveCommercial", "OneDriveConsumer"]
        .into_iter()
        .filter_map(std::env::var_os)
        .any(|p| root.starts_with(p));
    if !valid
        || redirect
        || !root.is_dir()
        || root
            .ancestors()
            .any(|p| fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & 0x400 != 0))
    {
        return Err("Desktop directory is redirected, reparse, or inaccessible".into());
    }
    Ok(root)
}
fn file_set(root: &Path) -> Result<BTreeSet<OsString>> {
    Ok(fs::read_dir(root)?
        .map(|r| r.map(|e| e.file_name()))
        .collect::<std::io::Result<_>>()?)
}
fn layout(s: &Snapshot) -> BTreeMap<&str, [i32; 2]> {
    s.items
        .iter()
        .map(|i| (i.key.as_str(), pair(i.p)))
        .collect()
}
fn output_root() -> Result<PathBuf> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../test/output/self-draw-desktop")
        .canonicalize()?;
    let root = base.join(RESULTS_DIR);
    fs::create_dir_all(&root)?;
    if fs::symlink_metadata(&root)?.file_attributes() & 0x400 != 0 {
        return Err("Output is a reparse point".into());
    }
    Ok(root)
}
fn free_band(s: &Snapshot, l: &Live) -> Result<(RECT, [POINT; 3])> {
    if l.step != pt(115, 150) || unsafe { GetDpiForWindow(l.list) } != 144 {
        return Err("This test only lays out the measured 144 DPI desktop geometry".into());
    }
    let monitor = unsafe { MonitorFromPoint(pt(0, 0), MONITOR_DEFAULTTOPRIMARY) };
    let mut data = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(monitor, &mut data) }.as_bool() {
        return Err("Can't read primary work area".into());
    }
    let work = data.rcWork;
    let typical = s.items.first().ok_or("No current grid")?.p;
    let gx = typical.x.rem_euclid(l.step.x);
    let gy = typical.y.rem_euclid(l.step.y);
    if !s
        .items
        .iter()
        .all(|i| i.p.x.rem_euclid(l.step.x) == gx && i.p.y.rem_euclid(l.step.y) == gy)
    {
        return Err("Cannot verify grid origins".into());
    }
    for rows in [2, 1] {
        for row in (0..=((work.bottom - gy) / l.step.y - rows)).rev() {
            for col in 2..((work.right - gx) / l.step.x - 4) {
                let x = gx + col * l.step.x;
                let y = gy + row * l.step.y;
                let band = rc(x - 20, y, x - 20 + 4 * l.step.x, y + rows * l.step.y);
                let free = s.items.iter().all(|i| {
                    i.p.x < band.left - l.step.x
                        || i.p.x >= band.right + l.step.x
                        || i.p.y < band.top - l.step.y
                        || i.p.y >= band.bottom + l.step.y
                });
                if free && band.bottom < work.bottom && l.exposed(band) {
                    return Ok((
                        band,
                        [pt(x, y), pt(x + l.step.x, y), pt(x + 2 * l.step.x, y)],
                    ));
                }
            }
        }
    }
    Err(format!("No unobscured fixture band with a full one-cell setback; work={:?}, origin={:?}, test_cell_visible={}",rect(work),pair(l.origin),l.exposed(rc(1035,1202,1495,1352))).into())
}

fn file_id(path: &Path, dir: bool) -> Result<(u32, u32, u32)> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(if dir { 0x02000000 } else { 0 })
        .open(path)?;
    opened_id(&file)
}
fn opened_id(file: &fs::File) -> Result<(u32, u32, u32)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info)?;
    }
    if info.dwFileAttributes & 0x400 != 0 {
        return Err("Can't verify item identity through reparse point".into());
    }
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}
struct Created {
    path: PathBuf,
    directory: bool,
    identity: (u32, u32, u32),
}
#[derive(Default)]
struct Owned(Vec<Created>);
impl Owned {
    fn create(&mut self, p: PathBuf, dir: bool, contents: &[u8]) -> Result<()> {
        if dir {
            fs::create_dir(&p)?;
            self.0.push(Created {
                identity: file_id(&p, dir)?,
                path: p,
                directory: true,
            });
        } else {
            let mut file = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&p)?;
            self.0.push(Created {
                identity: opened_id(&file)?,
                path: p,
                directory: false,
            });
            file.write_all(contents)?;
        }
        Ok(())
    }
    fn remove(&mut self) -> Result<()> {
        while let Some(o) = self.0.last() {
            if file_id(&o.path, o.directory)? != o.identity {
                return Err("Fixture identity changed; do not remove replacement".into());
            }
            if o.directory {
                fs::remove_dir(&o.path)?;
            } else {
                fs::remove_file(&o.path)?;
            }
            let _ = self.0.pop();
        }
        Ok(())
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        if let Err(e) = self.remove() {
            eprintln!("Fixture cleanup requires attention: {e}");
        }
    }
}

fn item_geometry(l: &Live, p: POINT) -> Result<Option<[i32; 4]>> {
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)? };
    let item = unsafe { automation.ElementFromPoint(l.screen(pt(p.x + 35, p.y + 35)))? };
    if unsafe { item.CurrentControlType()? } != UIA_ListItemControlTypeId {
        return Ok(None);
    }
    Ok(Some(rect(unsafe { item.CurrentBoundingRectangle()? })))
}

fn raw_capture(l: &Live, r: RECT, path: &Path) -> Result<()> {
    if !l.exposed(r) {
        return Err("Desktop fixture crop occluded; no pixels saved".into());
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let src = l.screen(pt(r.left, r.top));
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return Err("No display DC".into());
        }
        let dc = CreateCompatibleDC(Some(screen));
        let result: Result<()> = (|| {
            if dc.is_invalid() {
                return Err("No private capture DC".into());
            }
            let mut bits = std::ptr::null_mut();
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: 40,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let dib = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let previous = SelectObject(dc, dib.into());
            let copy = (|| -> Result<()> {
                BitBlt(dc, 0, 0, w, h, Some(screen), src.x, src.y, SRCCOPY)?;
                if !l.exposed(r) {
                    return Err("Fixture became occluded during capture".into());
                }
                let size = (w * h * 4) as u32;
                let mut f = fs::File::create(path)?;
                f.write_all(b"BM")?;
                f.write_all(&(54 + size).to_le_bytes())?;
                f.write_all(&0u32.to_le_bytes())?;
                f.write_all(&54u32.to_le_bytes())?;
                f.write_all(&40u32.to_le_bytes())?;
                f.write_all(&w.to_le_bytes())?;
                f.write_all(&(-h).to_le_bytes())?;
                f.write_all(&1u16.to_le_bytes())?;
                f.write_all(&32u16.to_le_bytes())?;
                f.write_all(&[0; 24])?;
                f.write_all(std::slice::from_raw_parts(bits.cast::<u8>(), size as usize))?;
                Ok(())
            })();
            SelectObject(dc, previous);
            let _ = DeleteObject(dib.into());
            copy
        })();
        if !dc.is_invalid() {
            let _ = DeleteDC(dc);
        }
        let _ = ReleaseDC(None, screen);
        result?;
    }
    Ok(())
}

fn projection(d: &Path, run: &str, names: &[String; 3]) -> Result<String> {
    let child = format!("real-pair-{run}");
    let root = d.join(&child);
    fs::create_dir(&root)?;
    fs::write(root.join(MARKER), MARKER_TEXT)?;
    fs::write(root.join(&names[0]), BODY)?;
    fs::write(root.join(&names[1]), BODY)?;
    fs::create_dir(root.join(&names[2]))?;
    fs::write(root.join(&names[2]).join(MARK_FILE), BODY)?;
    Ok(child)
}

fn alias(paths: &[String; 3], s: Option<&String>) -> Option<&'static str> {
    s.map(|n| {
        paths
            .iter()
            .position(|p| p == n)
            .map_or("untouched original", |i| ["A", "B", "C"][i])
    })
}
fn event(l: &Live, paths: &[String; 3], stage: &str) -> Result<Value> {
    let s = l.snapshot()?;
    Ok(
        json!({"stage":stage,"fixture_selection":s.selected.iter().filter_map(|i|alias(paths,Some(i))).filter(|v|*v!="untouched original").collect::<Vec<_>>(),"original_selected_count":s.selected.iter().filter(|v|!paths.contains(v)).count(),"focus":alias(paths,s.focus.as_ref()),"anchor":alias(paths,s.anchor.as_ref()),"capture":l.gui()?.hwndCapture==l.list,"positions": paths.iter().map(|n|s.items.iter().find(|i|&i.key==n).map(|i|pair(i.p))).collect::<Vec<_>>() }),
    )
}

fn windows_top() -> Vec<HWND> {
    unsafe extern "system" fn add(h: HWND, arg: LPARAM) -> windows::core::BOOL {
        unsafe {
            (&mut *(arg.0 as *mut Vec<HWND>)).push(h);
        }
        true.into()
    }
    let mut w = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(add), LPARAM((&mut w as *mut Vec<HWND>) as isize));
    }
    w
}
fn window_named(h: HWND, name: &str) -> bool {
    let mut class = [0u16; 60];
    let mut title = [0u16; 256];
    let c = unsafe { GetClassNameW(h, &mut class) }.max(0) as usize;
    let n = unsafe { GetWindowTextW(h, &mut title) }.max(0) as usize;
    String::from_utf16_lossy(&class[..c]) == "CabinetWClass"
        && String::from_utf16_lossy(&title[..n]) == name
}

#[path = "real_pointer.rs"]
mod pointer;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    Check,
    Messages,
    Pointer,
}

pub(super) fn run(mode_of_test: Run) -> Result<()> {
    let _ = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let base_output = output_root()?;
    let out = if mode_of_test == Run::Pointer {
        let p = base_output.join("pointer");
        fs::create_dir_all(&p)?;
        p
    } else {
        base_output.clone()
    };
    let l = Live::get()?;
    let root = read_desktop_dir()?;
    let before = l.snapshot()?;
    let files = file_set(&root)?;
    let flags = unsafe { l.view.GetCurrentFolderFlags()? };
    let (mode, sz) = unsafe { shell_size(&l.view)? };
    let enabled = flags & FWF_AUTOARRANGE.0 as u32 != 0;
    let snap = flags & FWF_SNAPTOGRID.0 as u32 != 0;
    let (band, slots) = free_band(&before, &l)?;
    let base = json!({"real_desktop_hWnd":l.list.0 as usize,"shell_flags":flags,"auto_arrange":enabled,"snap_to_grid":snap,"view_mode":mode.0,"shell_icon_size":sz,"dpi":unsafe{GetDpiForWindow(l.list)},"spacing":pair(l.step),"verified_exposed_band":rect(band),"slots":slots.map(pair),"original_shell_items":before.items.len(),"original_local_members":files.len(),"original_selection_count":before.selected.len(),"has_focused_item":before.focus.is_some(),"has_anchor":before.anchor.is_some(),"input_idle_seconds":idle()});
    write_json(&out.join("real-preflight.json"), &base)?;
    if mode_of_test == Run::Check {
        return Ok(());
    }
    if enabled
        || !snap
        || mode != FVM_ICON
        || sz != 49
        || (mode_of_test == Run::Messages && idle() < 3)
        || l.gui()?.hwndCapture != HWND::default()
        || before.focus.is_none()
        || before.anchor.is_none()
    {
        return Err("Live test preconditions unmet: desktop arrangement, active input, or restorable focus/anchor".into());
    }
    if mode_of_test == Run::Pointer {
        pointer::quiet(&l)?;
    }
    let run = format!(
        "验{:04x}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() & 0xffff
    );
    let names = [
        format!("{run} A.txt"),
        format!("{run} B 这是一段用于真实桌面查看标签换行和框选缩回的测试文件名.txt"),
        format!("{run} C"),
    ];
    let paths = names
        .clone()
        .map(|n| root.join(n).to_string_lossy().into_owned());
    let child = if mode_of_test == Run::Messages {
        Some(projection(base_output.parent().unwrap(), &run, &names)?)
    } else {
        None
    };
    let mut owned = Owned::default();
    let foreground = unsafe { GetForegroundWindow() };
    let work = (|| -> Result<Value> {
        for name in &names[..2] {
            owned.create(root.join(name), false, BODY)?;
        }
        owned.create(root.join(&names[2]), true, b"")?;
        owned.create(root.join(&names[2]).join(MARK_FILE), false, BODY)?;
        let deadline = Instant::now() + Duration::from_secs(6);
        let ready = loop {
            pump(200);
            let s = l.snapshot()?;
            if paths.iter().all(|p| s.items.iter().any(|i| &i.key == p)) {
                break s;
            }
            if Instant::now() > deadline {
                return Err("Explorer didn't enumerate self-created fixture in time".into());
            }
        };
        let original = layout(&before);
        if !original
            .iter()
            .all(|(k, p)| layout(&ready).get(k) == Some(p))
        {
            return Err("Existing positions changed before test; abort before interacting".into());
        }
        for (i, p) in slots.iter().enumerate() {
            l.place(&paths[i], *p)?;
        }
        pump(400);
        let placed = l.snapshot()?;
        if !original
            .iter()
            .all(|(k, p)| layout(&placed).get(k) == Some(p))
            || slots
                .iter()
                .enumerate()
                .any(|(i, p)| !placed.items.iter().any(|v| v.key == paths[i] && v.p == *p))
            || !l.exposed(band)
        {
            return Err("Original positions or fixture placement/visibility changed".into());
        }
        if mode_of_test == Run::Pointer {
            return pointer::run(&l, &paths, band, slots, &out);
        }
        let mut geometry = Vec::new();
        for (i, p) in slots.iter().enumerate() {
            let cell = rc(p.x - 20, p.y, p.x - 20 + l.step.x, p.y + l.step.y);
            let path = out.join(format!("real-{}-normal.bmp", ["a", "b", "c"][i]));
            raw_capture(&l, cell, &path)?;
            geometry.push(json!({"item":(["A","B","C"][i]),"desktop_anchor":pair(*p),"cell":rect(cell),"uia_list_item_bounds":item_geometry(&l,*p).unwrap_or(None)}));
        }
        let mut events = vec![event(&l, &paths, "before_click")?];
        let a = pt(slots[0].x + 36, slots[0].y + 30);
        let b = pt(slots[1].x + 36, slots[1].y + 30);
        l.click(a, 0)?;
        events.push(event(&l, &paths, "plain_click_A")?);
        if unsafe { GetForegroundWindow() } != foreground {
            return Err("Foreground changed during native directed click; no further input".into());
        }
        l.click(b, 8)?;
        events.push(event(&l, &paths, "ctrl_click_B")?);
        l.click(b, 8)?;
        events.push(event(&l, &paths, "ctrl_click_selected_B")?);
        l.click(b, 4)?;
        events.push(event(&l, &paths, "shift_click_B")?);
        let blank = pt(band.left + 12, band.top + 143);
        let wide = pt(slots[1].x + 65, band.top + 18);
        let narrow = pt(slots[0].x + 65, band.top + 18);
        l.send(WM_LBUTTONDOWN, 1, blank)?;
        l.send(WM_MOUSEMOVE, 1, wide)?;
        pump(260);
        events.push(event(&l, &paths, "marquee_wide_move")?);
        l.send(WM_MOUSEMOVE, 1, narrow)?;
        pump(260);
        events.push(event(&l, &paths, "marquee_narrow_move")?);
        l.send(WM_LBUTTONUP, 0, narrow)?;
        pump(260);
        events.push(event(&l, &paths, "marquee_released")?);
        l.send(WM_RBUTTONDOWN, 2, a)?;
        l.send(WM_RBUTTONUP, 0, a)?;
        pump(340);
        let menu = l.gui()?.hwndMenuOwner;
        if !menu.is_invalid() {
            l.cancel_menu(menu)?;
        }
        let dismissed = l.gui()?.hwndMenuOwner.is_invalid();
        if !dismissed {
            return Err("Desktop context menu still active; no double-click issued".into());
        }
        events.push(event(&l, &paths, "right_click_A_then_dismiss")?);
        let c = pt(slots[2].x + 36, slots[2].y + 30);
        let old = windows_top();
        l.send(WM_LBUTTONDOWN, 1, c)?;
        l.send(WM_LBUTTONUP, 0, c)?;
        l.send(WM_LBUTTONDBLCLK, 1, c)?;
        l.send(WM_LBUTTONUP, 0, c)?;
        let mut opened = None;
        for _ in 0..30 {
            pump(100);
            if let Some(h) = windows_top()
                .into_iter()
                .find(|w| !old.contains(w) && window_named(*w, &names[2]))
            {
                opened = Some(h);
                break;
            }
        }
        if let Some(h) = opened {
            unsafe {
                PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0))?;
            }
            pump(450);
            if unsafe { IsWindow(Some(h)) }.as_bool() {
                return Err("Fixture Explorer window did not close".into());
            }
        }
        events.push(event(&l, &paths, "double_click_C_then_close")?);
        Ok(
            json!({"scope":"Actual live Explorer desktop; synthetic input directed to verified icon ListView only, no global cursor movement", "preview_fixture_child":child,"geometry":geometry,"events":events,"native_menu_observed":!menu.is_invalid(),"menu_gone_after_neutral_cancel":dismissed,"new_fixture_explorer_window_opened_and_closed":opened.is_some(),"foreground_preserved":unsafe{GetForegroundWindow()}==foreground}),
        )
    })();
    let removed = owned.remove();
    pump(850);
    let restored = l.restore(&before);
    let after = l.snapshot()?;
    let preservation = json!({"existing_positions_identical":layout(&before)==layout(&after),"existing_local_members_identical":files==file_set(&root)?,"selection_restored":before.selected==after.selected,"focus_restored":before.focus==after.focus,"anchor_restored":before.anchor==after.anchor,"cleaned_fixture":removed.is_ok(),"restore_call_ok":restored.is_ok(),"foreground_preserved":unsafe{GetForegroundWindow()}==foreground});
    write_json(&out.join("real-preservation.json"), &preservation)?;
    if mode_of_test == Run::Pointer {
        let role = |h| {
            if h == HWND::default() {
                "none"
            } else if unsafe { GetAncestor(h, GA_ROOT) } == unsafe { GetAncestor(l.list, GA_ROOT) }
            {
                "actual desktop"
            } else {
                "other window"
            }
        };
        write_json(
            &out.join("pointer-recovery-observation.json"),
            &json!({
                "anchor_before_query_succeeded": before.anchor_query_ok,
                "anchor_before_identified": before.anchor.is_some(),
                "anchor_after_query_succeeded": after.anchor_query_ok,
                "anchor_after_identified": after.anchor.is_some(),
                "anchor_after_equals_before": before.anchor==after.anchor,
                "foreground_before_role": role(foreground),
                "foreground_after_role": role(unsafe{GetForegroundWindow()}),
            }),
        )?;
    }
    let work = match work {
        Ok(data) => write_json(&out.join("real-live.json"), &data),
        Err(e) => {
            write_json(
                &out.join("real-live-error.json"),
                &json!({"stage_error":e.to_string()}),
            )?;
            Err(e)
        }
    };
    removed?;
    restored?;
    if preservation
        .as_object()
        .unwrap()
        .values()
        .any(|v| v != &Value::Bool(true))
    {
        return Err("Check actual preservation before further action".into());
    }
    work
}

//! Explicit integration check: real WndProc and live Shell open, but no
//! takeover, global input, or files from the user's desktop.
use super::*;
use crate::{
    desktop::{NativeEntry, Pidl},
    fixture::{Fixture, PreviewHost},
    live::LiveHost,
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::RECT,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER},
        },
        UI::Shell::*,
    },
    core::{Interface, PCWSTR, PWSTR},
};
use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};

#[path = "../../self_draw_desktop_evidence/OrganizerBoxLayersCheck.rs"]
mod box_layers_evidence;
#[path = "../../self_draw_desktop_evidence/OrganizerControlPanelMoveCheck.rs"]
mod control_panel_move_evidence;
#[path = "dock/live_check.rs"]
mod dock_m3;
#[path = "../../self_draw_desktop_evidence/OrganizerDockOutboundCheck.rs"]
mod dock_outbound_evidence;
#[path = "dock/outbound_identity_check.rs"]
mod outbound_identity_check;
#[path = "arrival_check.rs"]
mod arrival_check;
#[path = "selected_name_check.rs"]
mod selected_name_check;
#[path = "loose_clipboard_check.rs"]
mod loose_clipboard_check;
#[path = "loose_zoom_check.rs"]
mod loose_zoom_check;
#[path = "native_drop_check.rs"]
mod native_drop_check;

pub(super) struct IsolatedDesktop {
    owned: HDESK,
    previous: HDESK,
    input: HDESK,
}
impl IsolatedDesktop {
    pub(super) fn enter() -> Result<Self> {
        let name: Vec<_> = format!("DesktopOrganizer.OpenCheck.{}", std::process::id())
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe {
            let previous = GetThreadDesktop(GetCurrentThreadId());
            let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
            if input.is_null() {
                return Err(windows::core::Error::from_thread().into());
            }
            // No DESKTOP_SWITCHDESKTOP right; this desktop is never active.
            let rights = DESKTOP_READOBJECTS
                | DESKTOP_CREATEWINDOW
                | DESKTOP_CREATEMENU
                | DESKTOP_HOOKCONTROL
                | DESKTOP_ENUMERATE
                | DESKTOP_WRITEOBJECTS;
            let owned = CreateDesktopW(
                name.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                rights,
                std::ptr::null(),
            );
            if owned.is_null() {
                let error = windows::core::Error::from_thread();
                CloseDesktop(input);
                return Err(error.into());
            }
            if SetThreadDesktop(owned) == 0 {
                let error = windows::core::Error::from_thread();
                CloseDesktop(owned);
                CloseDesktop(input);
                return Err(error.into());
            }
            Ok(Self {
                owned,
                previous,
                input,
            })
        }
    }
}
impl Drop for IsolatedDesktop {
    fn drop(&mut self) {
        unsafe {
            SetThreadDesktop(self.previous);
            CloseDesktop(self.owned);
            CloseDesktop(self.input);
        }
    }
}

const CLASS: PCWSTR = w!("DesktopOrganizer.LiveOpenCheck.v1");

struct Probe {
    hwnd: HWND,
    instance: HINSTANCE,
    state: Rc<Window>,
    host: Rc<LiveHost>,
    point: LPARAM,
    id: usize,
}
impl Probe {
    fn new(path: &Path, product: bool) -> Result<Self> {
        Self::new_in(&[path], product, None)
    }

    fn new_in(paths: &[&Path], product: bool, state_path: Option<PathBuf>) -> Result<Self> {
        Self::new_in_at(paths, product, state_path, |index| Point {
            x: 50,
            y: 50 + index as i32 * 100,
        })
    }

    fn new_in_at(
        paths: &[&Path],
        product: bool,
        state_path: Option<PathBuf>,
        native_position: impl Fn(usize) -> Point,
    ) -> Result<Self> {
        let work = RECT {
            left: 0,
            top: 0,
            right: if state_path.is_some() { 800 } else { 480 },
            bottom: if state_path.is_some() { 520 } else { 320 },
        };
        Self::new_in_area(paths, product, state_path, (work, 96), native_position)
    }

    fn new_in_area(
        paths: &[&Path],
        product: bool,
        state_path: Option<PathBuf>,
        (work, dpi): (RECT, u32),
        native_position: impl Fn(usize) -> Point,
    ) -> Result<Self> {
        let area = Area {
            monitor: work,
            work,
        };
        let rows = paths
            .iter()
            .enumerate()
            .map(|(index, &path)| -> Result<_> {
                let item: IShellItem = unsafe {
                    SHCreateItemFromParsingName(PCWSTR(shell::wide(path).as_ptr()), None)?
                };
                let flags = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM)? };
                Ok(NativeEntry {
                    path: path.to_owned(),
                    name: path.file_name().unwrap().to_string_lossy().into_owned(),
                    item,
                    desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
                    position: native_position(index),
                    folder: flags.contains(SFGAO_FOLDER),
                    filesystem: flags.contains(SFGAO_FILESYSTEM),
                    renamed: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let hosted_layout = state_path.is_some();
        let host = Rc::new(
            LiveHost::for_open_check(Rc::new(RefCell::new(rows)), area, product)?
                .with_organizer_identity(hosted_layout),
        );
        let model = Model::with_organizer(&*host, area, dpi, state_path.map(Some))?;
        let icon = model.hits[0].icon;
        let id = model.hits[0].id;
        let (x, y) = ((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
        let state = Rc::new(Window {
            host: host.clone(),
            model: RefCell::new(model),
            busy: Cell::new(false),
            inspect: None,
            transfer: RefCell::new(None),
            target_cache: Default::default(),
            folder_icons: RefCell::new(None),
        });
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(procedure),
                lpszClassName: CLASS,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                CLASS,
                w!("Isolated desktop open check"),
                WS_POPUP | WS_VISIBLE,
                work.left,
                work.top,
                work.right,
                work.bottom,
                None,
                None,
                Some(instance),
                None,
            )
            .inspect_err(|_| {
                let _ = UnregisterClassW(CLASS, Some(instance));
            })?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const Window as isize);
            Ok(Self {
                hwnd,
                instance,
                state,
                host,
                point: LPARAM((x | (y << 16)) as isize),
                id,
            })
        }
    }

    fn use_click_target(&mut self, path: &Path) -> Result<()> {
        let model = self.state.model.borrow();
        self.id = model
            .entries
            .iter()
            .find(|item| item.path == path)
            .ok_or("不存在指定样例")?
            .id;
        let icon = model
            .visuals
            .iter()
            .find(|v| v.item.id == self.id)
            .ok_or("样例尚未投影")?
            .icon;
        let (x, y) = ((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
        self.point = LPARAM((x | (y << 16)) as isize);
        Ok(())
    }

    fn click(&self) -> Result<()> {
        // Both the production layer and this class omit CS_DBLCLKS, so
        // Windows gives them two ordinary down/up pairs via the queue.
        unsafe {
            PostMessageW(Some(self.hwnd), WM_LBUTTONDOWN, WPARAM(1), self.point)?;
            PostMessageW(Some(self.hwnd), WM_LBUTTONUP, WPARAM(0), self.point)?;
        }
        pump();
        assert_eq!(
            self.state.model.borrow().input.selected(),
            &BTreeSet::from([self.id])
        );
        Ok(())
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.state.unbind_transfer();
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
        pump();
    }
}

pub(super) fn pump() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

struct FixtureDir(PathBuf);
impl Drop for FixtureDir {
    fn drop(&mut self) {
        // This is a new direct child of the temporary directory. Remove only
        // the named fixture objects; never recursively delete anything.
        let _ = fs::remove_file(self.0.join("指向目录.lnk"));
        let _ = fs::remove_file(self.0.join("指向应用.lnk"));
        let _ = fs::remove_file(self.path("文本文档.txt"));
        let _ = fs::remove_file(self.path("快捷方式参数.txt"));
        let _ = fs::remove_dir(self.path("直接目录"));
        let _ = fs::remove_dir(self.path("快捷方式目标"));
        let _ = fs::remove_dir(&self.0);
    }
}
impl FixtureDir {
    fn path(&self, suffix: &str) -> PathBuf {
        self.0.join(format!(
            "{} {suffix}",
            self.0.file_name().unwrap().to_string_lossy()
        ))
    }
}

pub(super) fn shortcut(path: &Path, target: &Path, arguments: Option<&Path>) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(shell::wide(target).as_ptr()))?;
        if let Some(arguments) = arguments {
            let argument = format!("\"{}\"", arguments.display());
            let wide: Vec<_> = argument.encode_utf16().chain([0]).collect();
            link.SetArguments(PCWSTR(wide.as_ptr()))?;
        }
        link.cast::<IPersistFile>()?
            .Save(PCWSTR(shell::wide(path).as_ptr()), true)?;
    }
    Ok(())
}

fn guard_handler(association: PCWSTR, programs: &[&str]) -> Result<()> {
    let mut name = [0u16; 260];
    let mut count = name.len() as u32;
    unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            association,
            PCWSTR::null(),
            Some(PWSTR(name.as_mut_ptr())),
            &mut count,
        )
        .ok()?;
    }
    let program = PathBuf::from(OsString::from_wide(&name[..count as usize - 1]));
    let system = PathBuf::from(std::env::var_os("WINDIR").ok_or("缺少 WINDIR")?);
    if !programs.iter().any(|inbox| {
        program
            .to_string_lossy()
            .eq_ignore_ascii_case(&system.join(inbox).to_string_lossy())
    }) {
        return Err(format!(
            "隔离检查只运行系统自带的处理器；实际关联是 {}",
            program.display()
        )
        .into());
    }
    Ok(())
}

fn opened_by_title(desktop: HDESK, path: &Path, document: bool) -> Result<Vec<HWND>> {
    struct Search<'a> {
        title: &'a str,
        document: bool,
        windows: Vec<HWND>,
    }
    unsafe extern "system" fn search(
        hwnd: windows_sys::Win32::Foundation::HWND,
        args: isize,
    ) -> i32 {
        let hwnd = HWND(hwnd);
        let search = unsafe { &mut *(args as *mut Search<'_>) };
        let mut class = [0u16; 32];
        let length = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
        let class = String::from_utf16_lossy(&class[..length]);
        if if search.document {
            class != "Notepad"
        } else {
            class != "CabinetWClass" && class != "ExploreWClass"
        } {
            return 1;
        }
        let mut title = [0u16; 512];
        let size = unsafe { GetWindowTextW(hwnd, &mut title) }.max(0) as usize;
        if String::from_utf16_lossy(&title[..size]).contains(search.title) {
            search.windows.push(hwnd);
        }
        1
    }
    let mut search_args = Search {
        title: path.file_stem().and_then(|v| v.to_str()).unwrap(),
        document,
        windows: Vec::new(),
    };
    if unsafe {
        EnumDesktopWindows(
            desktop,
            Some(search),
            &mut search_args as *mut Search<'_> as isize,
        )
    } == 0
    {
        return Err(windows::core::Error::from_thread().into());
    }
    Ok(search_args.windows)
}

fn check() -> Result<()> {
    let desktop = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    guard_handler(w!(".txt"), &["notepad.exe", r"System32\notepad.exe"])?;
    guard_handler(w!("Folder"), &["explorer.exe"])?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root =
        std::env::temp_dir().join(format!("desktop-open-check-{}-{stamp}", std::process::id()));
    fs::create_dir(&root)?;
    let fixture = FixtureDir(root);
    let folder = fixture.path("直接目录");
    let target = fixture.path("快捷方式目标");
    let folder_shortcut = fixture.0.join("指向目录.lnk");
    let app_shortcut = fixture.0.join("指向应用.lnk");
    let document = fixture.path("文本文档.txt");
    let with_arguments = fixture.path("快捷方式参数.txt");
    fs::create_dir(&folder)?;
    fs::create_dir(&target)?;
    fs::write(&document, "可丢弃的 Shell 打开验证样例")?;
    fs::write(&with_arguments, "此文档只能通过测试快捷方式的参数打开")?;
    shortcut(&folder_shortcut, &target, None)?;
    let notepad = PathBuf::from(std::env::var_os("WINDIR").ok_or("缺少 WINDIR")?)
        .join("System32")
        .join("notepad.exe");
    shortcut(&app_shortcut, &notepad, Some(&with_arguments))?;
    let preview = PreviewHost::standalone(Fixture {
        root: fixture.0.clone(),
    })?;
    assert!(
        preview
            .menu_access(Some(std::slice::from_ref(&folder_shortcut)))
            .open
    );
    assert!(
        !preview
            .menu_access(Some(std::slice::from_ref(&app_shortcut)))
            .open
    );
    println!("preview: in-fixture directory shortcut allowed; outside application target denied");
    let mut failures = Vec::new();
    for (case, path, expected, product, allowed) in [
        ("folder", &folder, &folder, true, true),
        ("document", &document, &document, true, true),
        ("folder shortcut", &folder_shortcut, &target, true, true),
        (
            "application shortcut + arguments",
            &app_shortcut,
            &with_arguments,
            true,
            true,
        ),
        (
            "prototype shortcut",
            &folder_shortcut,
            &target,
            false,
            false,
        ),
    ] {
        let probe = Probe::new(path, product)?;
        let document = expected.extension().is_some_and(|ext| ext == "txt");
        let observe = || {
            let inactive = opened_by_title(desktop.owned, expected, document)?;
            let input = opened_by_title(desktop.input, expected, document)?;
            Ok::<_, Box<dyn std::error::Error>>((inactive, input))
        };
        let empty =
            |(inactive, input): &(Vec<HWND>, Vec<HWND>)| inactive.is_empty() && input.is_empty();
        assert!(empty(&observe()?), "{case}: fixture already open");
        probe.click()?;
        let after_first = probe.host.open_calls.get();
        probe.click()?;
        let start = Instant::now();
        let action = probe.state.model.borrow().last.clone();
        let mut windows = observe()?;
        while empty(&windows)
            && action["kind"] != "error"
            && start.elapsed() < Duration::from_secs(8)
        {
            std::thread::sleep(Duration::from_millis(30));
            pump();
            windows = observe()?;
        }
        println!(
            "{case}: {}",
            json!({"open_calls_after_first":after_first,"open_calls_after_pair":probe.host.open_calls.get(),
                "action":action,"fixture_target":expected,"inactive_target_windows":windows.0.len(),
                "input_target_windows":windows.1.len()})
        );
        let matched_expected_result = if allowed {
            action["kind"] == "open" && windows.0.len() + windows.1.len() == 1
        } else {
            action["kind"] == "error" && empty(&windows)
        };
        if after_first != 0 || probe.host.open_calls.get() != 1 || !matched_expected_result {
            failures.push(case);
        }
        for hwnd in windows.0.into_iter().chain(windows.1) {
            // Only windows that display this test's unique fixture names.
            unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))? };
        }
        let start = Instant::now();
        while !empty(&observe()?) {
            if start.elapsed() >= Duration::from_secs(3) {
                return Err(format!("{case}: 无法关闭本次检查打开的夹具窗口").into());
            }
            pump();
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    if !failures.is_empty() {
        return Err(format!("打开检查未通过：{failures:?}").into());
    }
    Ok(())
}

#[test]
#[ignore = "opens only disposable folders and a Notepad document from an inactive Win32 desktop"]
fn isolated_live_double_click_opens_once() {
    std::thread::spawn(|| check().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "requires permission to create an inactive Win32 desktop"]
fn organizer_presents_layered_frame_on_private_desktop() {
    std::thread::spawn(|| check_organizer_frame().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_organizer_frame() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, Home};
    let _isolated = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let fixture = Fixture::standalone()?;
    let paths = fixture.item_paths()?;
    let [a, b, ..] = paths.as_slice() else {
        unreachable!()
    };
    let save = fixture.root.join(".organizer-layout.json");
    let probe = Probe::new_in(&[a.as_path(), b.as_path()], true, Some(save.clone()))?;
    let mut model = probe.state.model.borrow_mut();
    let a_id = model
        .entries
        .iter()
        .find(|entry| entry.path == *a)
        .unwrap()
        .identity
        .clone();
    let b_id = model
        .entries
        .iter()
        .find(|entry| entry.path == *b)
        .unwrap()
        .id;
    let original_a = fs::metadata(a)?;
    let b_start = model
        .visuals
        .iter()
        .find(|visual| visual.item.id == b_id)
        .unwrap()
        .item
        .cell;

    for (title, bounds) in [
        (
            "进行中",
            Bounds {
                x: 470,
                y: 68,
                width: 248,
                height: 230,
            },
        ),
        (
            "参考",
            Bounds {
                x: 188,
                y: 68,
                width: 248,
                height: 230,
            },
        ),
    ] {
        model.commit_organizer(Command::AddBox {
            title: title.into(),
            bounds,
        })?;
    }
    model.commit_organizer(Command::Place {
        item: a_id.clone(),
        home: Home::Box(BoxId(1)),
    })?;
    drop(model);
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop/organizer-layered-frame");
    fs::create_dir_all(&out)?;
    let paint = |probe: &Probe, name: &str| -> Result<()> {
        let mut state = probe.state.model.borrow_mut();
        // The production WM_PAINT path uses this exact surface and publishes
        // the DIB through UpdateLayeredWindow on the private desktop.
        state.paint(probe.hwnd, &*probe.host)?;
        let panel = &state.geometry.panels[0];
        let visual = state
            .visuals
            .iter()
            .find(|v| {
                state
                    .geometry
                    .homes
                    .get(&v.item.id)
                    .is_some_and(|(_, home)| *home == Home::Box(BoxId(1)))
            })
            .unwrap();
        let center = |r: Rect| Point {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        assert!(panel.body.contains(center(visual.icon)));
        assert_eq!(
            state.input.hit(&state.hit_layout(), center(visual.icon)),
            Some(visual.item.id)
        );
        assert_eq!(state.paths(&[visual.item.id])?, [a.to_owned()]);
        assert_eq!(
            state
                .visuals
                .iter()
                .find(|v| v.item.id == b_id)
                .unwrap()
                .item
                .cell,
            b_start
        );
        let colors = state.render.presented_icon(visual.icon);
        assert!(colors.windows(2).any(|pair| pair[0] != pair[1]));
        let frame = Rect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 520,
        };
        let pixels = state.render.presented_icon(frame);
        write_bitmap(&out.join(name), frame, &pixels)?;
        Ok(())
    };
    paint(&probe, "boxed.bmp")?;

    let expected = {
        let mut model = probe.state.model.borrow_mut();
        model.commit_organizer(Command::SetBoxBounds {
            id: BoxId(1),
            bounds: Bounds {
                x: 494,
                y: 254,
                width: 240,
                height: 248,
            },
        })?;
        model.organizer.as_ref().unwrap().model.snapshot()
    };
    paint(&probe, "moved.bmp")?;
    drop(probe);
    let restarted = Probe::new_in(&[a.as_path(), b.as_path()], true, Some(save))?;
    let actual = restarted
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    assert_eq!(actual, expected);
    paint(&restarted, "restarted.bmp")?;
    assert_eq!(fs::metadata(a)?.modified()?, original_a.modified()?);
    assert_eq!(fs::metadata(a)?.len(), original_a.len());
    println!("实际生产层 DIB 已发布并导出：{}", out.display());
    Ok(())
}

pub(super) fn write_bitmap(path: &Path, frame: Rect, pixels: &[u32]) -> Result<()> {
    use std::io::{BufWriter, Write};
    let width = frame.right - frame.left;
    let height = frame.bottom - frame.top;
    let bytes = u32::try_from(pixels.len() * 4)?;
    let mut bmp = BufWriter::new(fs::File::create(path)?);
    bmp.write_all(b"BM")?;
    for value in [54 + bytes, 0, 54, 40, width as u32, (-height) as u32] {
        bmp.write_all(&value.to_le_bytes())?;
    }
    bmp.write_all(&1u16.to_le_bytes())?;
    bmp.write_all(&32u16.to_le_bytes())?;
    for value in [0, bytes, 0, 0, 0, 0u32] {
        bmp.write_all(&value.to_le_bytes())?;
    }
    for color in pixels {
        let [r, g, b, _] = color.to_le_bytes();
        bmp.write_all(&[b, g, r, 255])?;
    }
    bmp.flush()?;
    Ok(())
}

/// The Desktop known folder has different Shell attributes from a normal
/// directory. Bind the actual background target but never drop anything on it.
#[test]
#[ignore = "read-only bind of this Windows user's Desktop on an inactive test window"]
fn real_desktop_directory_registers_wallpaper_without_a_drop() {
    std::thread::spawn(|| -> std::result::Result<(), String> {
        let check = || -> Result<()> {
            let _private = IsolatedDesktop::enter()?;
            unsafe { OleInitialize(None)?; }
            struct Ole;
            impl Drop for Ole {
                fn drop(&mut self) { unsafe { OleUninitialize() }; }
            }
            let _ole = Ole;
            let directory = crate::desktop::known_folder_path(&FOLDERID_Desktop)?;
            let probe = Probe::new(&std::env::current_exe()?, true)?;
            probe.state.bind_transfer_at(probe.hwnd, Some(directory.clone()))?;
            let reg = probe.state.transfer.borrow();
            let reg = reg.as_ref().unwrap();
            assert!(reg.lease().valid());
            assert_eq!(reg.wallpaper.as_ref().map(|(p, _)| p), Some(&directory));
            Ok(())
        };
        check().map_err(|err| err.to_string())
    }).join().unwrap().unwrap();
}

#[test]
#[ignore = "privately runs two controlled no-window Shell target fixtures"]
fn organizer_opens_exact_boxed_shortcut_through_windows_shell() {
    std::thread::spawn(|| check_organizer_shell_open().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_organizer_shell_open() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, Home};
    let base = Path::new(env!("DESKTOP_EXPERIMENT_ROOT")).join("test/output/self-draw-desktop");
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let test_root = base.join(format!(
        "organizer-shell-open-{}-{time}",
        std::process::id()
    ));
    fs::create_dir_all(&test_root)?;
    let prep = |index: u128| -> Result<_> {
        let token = format!("{:032x}", time + index);
        let dir = test_root.join(format!("m1-shell-canary-{token}"));
        fs::create_dir(&dir)?;
        Ok((dir.join("open.jsonl"), dir.join("OpenProof.exe"), token))
    };
    let (a_marker, a_target, a_token) = prep(1)?;
    let (b_marker, b_target, b_token) = prep(2)?;
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let source = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/fixtures/self-draw-desktop/organizer-open-canary.rs");
    let compilation = std::process::Command::new(rustc)
        .args(["--edition=2024", "--crate-name", "organizer_open_canary"])
        .arg(source)
        .arg("-o")
        .arg(&a_target)
        .output()?;
    if !compilation.status.success() {
        return Err(format!(
            "无法创建无窗口样例：{}",
            String::from_utf8_lossy(&compilation.stderr)
        )
        .into());
    }
    fs::copy(&a_target, &b_target)?;

    let isolated = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let a = test_root.join("A.lnk");
    let b = test_root.join("B.lnk");
    shortcut(&a, &a_target, Some(Path::new(&a_token)))?;
    shortcut(&b, &b_target, Some(Path::new(&b_token)))?;
    let unchanged = |path: &Path| -> Result<_> {
        let metadata = fs::metadata(path)?;
        Ok((
            fs::read(path)?,
            metadata.modified()?,
            metadata.file_attributes(),
        ))
    };
    use std::os::windows::fs::MetadataExt;
    let original = [unchanged(&a)?, unchanged(&b)?];
    let mut probe = Probe::new_in(
        &[a.as_path(), b.as_path()],
        true,
        Some(test_root.join("layout.json")),
    )?;
    {
        let mut model = probe.state.model.borrow_mut();
        assert!(!model.profile.limits.single_click);
        let id = model
            .entries
            .iter()
            .find(|entry| entry.path == a)
            .unwrap()
            .identity
            .clone();
        model.commit_organizer(Command::AddBox {
            title: "收纳".into(),
            bounds: Bounds {
                x: 360,
                y: 56,
                width: 256,
                height: 232,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: id,
            home: Home::Box(BoxId(1)),
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
    }
    probe.use_click_target(&a)?;
    let recorded = |path: &Path, token: &str| -> Result<Vec<Value>> {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let records = content
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        assert!(
            records
                .iter()
                .all(|record| record["token"] == token && record["pid"].as_u64().is_some())
        );
        Ok(records)
    };
    let expected_opens = |count: usize| -> Result<Vec<Value>> {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let av = recorded(&a_marker, &a_token)?;
            assert!(recorded(&b_marker, &b_token)?.is_empty());
            if av.len() >= count || Instant::now() >= deadline {
                assert_eq!(av.len(), count);
                return Ok(av);
            }
            pump();
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    probe.click()?;
    std::thread::sleep(Duration::from_millis(75));
    assert_eq!(probe.host.open_calls.get(), 0);
    assert!(expected_opens(0)?.is_empty());
    probe.click()?;
    assert_eq!(probe.host.open_calls.get(), 1);
    let double = expected_opens(1)?;
    assert_eq!(probe.state.model.borrow().last["paths"], json!([a]));
    assert!(
        probe
            .state
            .model
            .borrow()
            .geometry
            .homes
            .get(&probe.id)
            .is_some_and(|(_, home)| *home == Home::Box(BoxId(1)))
    );

    // A non-input WS_EX_NOACTIVATE window cannot gain shell focus on
    // this desktop. Send its normal focus notification before the key.
    unsafe {
        SendMessageW(probe.hwnd, WM_SETFOCUS, None, None);
        PostMessageW(
            Some(probe.hwnd),
            WM_KEYDOWN,
            WPARAM(keys::VK_RETURN as usize),
            LPARAM(0),
        )?;
    }
    pump();
    assert_eq!(probe.host.open_calls.get(), 2);
    let enter = expected_opens(2)?;
    assert_eq!(probe.state.model.borrow().last["paths"], json!([a]));
    assert_eq!([unchanged(&a)?, unchanged(&b)?], original);
    assert_ne!(isolated.owned, isolated.input);
    let result = test_root.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "private_non_input_desktop":true,
            "actual_pidls_and_shell_default_action":true,
            "paths_unchanged":true,
            "a_source":a,"b_source":b,
            "first_click_shell_calls":0,"first_click_a_target_opens":0,
            "double_click_shell_calls":1,"double_click_a_target":double,
            "enter_total_shell_calls":2,"enter_total_a_target":enter,
            "b_target_opens":0,
        }))?,
    )?;
    println!("{}", result.display());
    Ok(())
}

#[test]
#[ignore = "publishes actual source and custom artwork frames on a private desktop"]
fn organizer_custom_icon_replace_restart_restore() {
    std::thread::spawn(|| check_organizer_art().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_organizer_art() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, Home};
    let _isolated = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let fixture = Fixture::standalone()?;
    let paths = fixture.item_paths()?;
    let [a, b, ..] = paths.as_slice() else {
        unreachable!()
    };
    let original_a = fs::read(a)?;
    let store = fixture.root.join("appearance-layout.json");
    let red = fixture.root.join("picked-red.bmp");
    let green = fixture.root.join("picked-green.bmp");
    let body = Rect {
        left: 0,
        top: 0,
        right: 48,
        bottom: 32,
    };
    write_bitmap(&red, body, &vec![0x000000f1; 48 * 32])?;
    write_bitmap(&green, body, &vec![0x0000c800; 48 * 32])?;
    let probe = Probe::new_in(&[a.as_path(), b.as_path()], true, Some(store.clone()))?;
    let sample_pixels = |probe: &Probe, path: &Path| -> Result<(Vec<u32>, bool)> {
        let mut model = probe.state.model.borrow_mut();
        model.paint(probe.hwnd, &*probe.host)?;
        let id = model
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
            .id;
        let icon = model.visuals.iter().find(|v| v.item.id == id).unwrap().icon;
        let crop = Rect {
            left: (icon.left + icon.right) / 2 - 3,
            top: (icon.top + icon.bottom) / 2 - 3,
            right: (icon.left + icon.right) / 2 + 3,
            bottom: (icon.top + icon.bottom) / 2 + 3,
        };
        Ok((
            model.render.presented_icon(crop),
            model.artwork.raster(id).is_some(),
        ))
    };
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop/organizer-artwork");
    fs::create_dir_all(&out)?;
    let frame = Rect {
        left: 0,
        top: 0,
        right: 800,
        bottom: 520,
    };
    let record_frame = |probe: &Probe, name: &str| -> Result<()> {
        let state = probe.state.model.borrow();
        write_bitmap(&out.join(name), frame, &state.render.presented_icon(frame))
    };
    let b_before = sample_pixels(&probe, b)?;
    let id = probe
        .state
        .model
        .borrow()
        .entries
        .iter()
        .find(|entry| entry.path == *a)
        .unwrap()
        .identity
        .clone();
    let rgb = |probe: &Probe, path: &Path, wanted| -> Result<bool> {
        let (pixels, styled) = sample_pixels(probe, path)?;
        Ok(styled && pixels.iter().all(|p| *p == wanted))
    };
    probe
        .state
        .model
        .borrow_mut()
        .set_art(&*probe.host, id.clone(), Some(red.clone()))?;
    assert!(rgb(&probe, a, 0x000000f1)?);
    record_frame(&probe, "loose-override.bmp")?;
    {
        let mut model = probe.state.model.borrow_mut();
        model.commit_organizer(Command::AddBox {
            title: "外观".into(),
            bounds: Bounds {
                x: 350,
                y: 64,
                width: 280,
                height: 232,
            },
        })?;
        model.commit_organizer(Command::Place {
            item: id.clone(),
            home: Home::Box(BoxId(1)),
        })?;
    }
    assert!(rgb(&probe, a, 0x000000f1)?);
    probe
        .state
        .model
        .borrow_mut()
        .set_art(&*probe.host, id.clone(), Some(green.clone()))?;
    assert!(rgb(&probe, a, 0x0000c800)?);
    record_frame(&probe, "boxed-replaced.bmp")?;
    assert_eq!(sample_pixels(&probe, b)?, b_before);
    fs::remove_file(red)?;
    fs::remove_file(green)?;
    let expected = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    drop(probe);
    let restarted = Probe::new_in(&[a.as_path(), b.as_path()], true, Some(store))?;
    assert_eq!(
        restarted
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot(),
        expected
    );
    assert!(rgb(&restarted, a, 0x0000c800)?);
    record_frame(&restarted, "restarted-override.bmp")?;
    restarted
        .state
        .model
        .borrow_mut()
        .set_art(&*restarted.host, id.clone(), None)?;
    assert!(!sample_pixels(&restarted, a)?.1);
    record_frame(&restarted, "restored-default.bmp")?;
    restarted
        .state
        .model
        .borrow_mut()
        .commit_organizer(Command::Undo)?;
    assert!(rgb(&restarted, a, 0x0000c800)?);
    assert_eq!(sample_pixels(&restarted, b)?, b_before);
    assert_eq!(original_a, fs::read(a)?);
    println!(
        "Actual custom/default frames and original bytes: {}",
        out.display()
    );
    Ok(())
}

#[test]
#[ignore = "registers the production Window on a private desktop and uses disposable OLE files"]
fn organizer_live_registered_window_routes_external_and_directory() {
    std::thread::spawn(|| check_organizer_transfer().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_organizer_transfer() -> Result<()> {
    use organizer::{Bounds, BoxId, Command, Home};
    use windows::Win32::{
        Foundation::POINTL,
        System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS},
    };
    let _isolated = IsolatedDesktop::enter()?;
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!("organizer-transfer-{}-{stamp}", std::process::id()));
    let native_folder = out.join("real-directory");
    fs::create_dir_all(&native_folder)?;
    let incoming = out.join("outside");
    fs::create_dir(&incoming)?;
    let payload = incoming.join("loose.txt");
    let boxed_target = incoming.join("target.txt");
    let boxed_link = incoming.join("boxed.lnk");
    let copied = incoming.join("copied.txt");
    let rejected = incoming.join("rejected.txt");
    let agent = incoming.join("agent-reference.txt");
    let cancelled = incoming.join("cancelled.txt");
    for path in [
        &payload,
        &boxed_target,
        &copied,
        &rejected,
        &cancelled,
        &agent,
    ] {
        fs::write(
            path,
            format!("exclusively owned {} fixture", path.display()),
        )?;
    }
    shortcut(&boxed_link, &boxed_target, None)?;
    let source_bytes = fs::read(&boxed_link)?;
    let state_path = out.join("layout.json");
    let probe = Probe::new_in(&[native_folder.as_path()], true, Some(state_path.clone()))?;
    let wallpaper = out.join("desktop-directory");
    fs::create_dir(&wallpaper)?;
    probe.state.bind_transfer_at(probe.hwnd, Some(wallpaper.clone()))?;
    let target = probe
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let allowed = DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0);
    let no_keys = MODIFIERKEYS_FLAGS(0);
    {
        let mut model = probe.state.model.borrow_mut();
        model.commit_organizer(Command::AddBox {
            title: "收纳".into(),
            bounds: Bounds {
                x: 320,
                y: 72,
                width: 252,
                height: 232,
            },
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
    }
    // The Shell background command must create a *real* directory in the
    // isolated destination, never a box or a personal desktop folder.
    assert!(probe.state.loose_key(probe.hwnd, 0x4e, Modifiers {ctrl:true, shift:true, alt:false}, false));
    let deadline = Instant::now() + Duration::from_secs(3);
    while fs::read_dir(&wallpaper)?.next().is_none() && Instant::now() < deadline { pump(); }
    assert!(fs::read_dir(&wallpaper)?.any(|e| e.is_ok_and(|v| v.path().is_dir())));
    let loose = Point { x: 220, y: 460 };
    let boxed = Point { x: 500, y: 235 };
    let native = {
        let model = probe.state.model.borrow();
        let icon = model.visuals.iter().find(|v| v.item.folder).unwrap().icon;
        Point {
            x: (icon.left + icon.right) / 2,
            y: (icon.top + icon.bottom) / 2,
        }
    };
    let physical = |client: Point| -> POINTL {
        let screen = screen(probe.hwnd, client);
        POINTL {
            x: screen.x,
            y: screen.y,
        }
    };
    let start =
        |path: &Path, at: Point, keys: MODIFIERKEYS_FLAGS, offered: DROPEFFECT| -> Result<_> {
            let data = shell::drag_drop::explorer_file_data_for_test(probe.hwnd, path)?;
            let mut effect = offered;
            unsafe {
                target.DragEnter(&data, keys | MK_LBUTTON, physical(at), &mut effect)?;
            }
            Ok((data, effect))
        };
    let submit =
        |path: &Path, at: Point, keys: MODIFIERKEYS_FLAGS, offered: DROPEFFECT| -> Result<_> {
            let (data, hover) = start(path, at, keys, offered)?;
            let mut dropped = offered;
            unsafe {
                target.Drop(&data, keys, physical(at), &mut dropped)?;
            }
            Ok((hover, dropped))
        };
    assert_eq!(submit(&payload, loose, MK_CONTROL, allowed)?.0, DROPEFFECT_COPY);
    let moving = incoming.join("move-to-wallpaper.txt");
    fs::write(&moving, b"native move")?;
    assert_eq!(submit(&moving, loose, no_keys, allowed)?.0, DROPEFFECT_MOVE);
    let deadline = Instant::now() + Duration::from_secs(5);
    while (!wallpaper.join("loose.txt").is_file() || moving.exists()) && Instant::now() < deadline { pump(); std::thread::sleep(Duration::from_millis(20)); }
    assert_eq!(fs::read(wallpaper.join("loose.txt"))?,fs::read(&payload)?);
    assert_eq!(fs::read(wallpaper.join("move-to-wallpaper.txt"))?,b"native move");
    assert!(!moving.exists());
    assert!(probe.state.model.borrow().organizer.as_ref().unwrap().model.layout().external().is_empty());
    // Explicit add-by-reference is still available, independent of OLE wallpaper drops.
    probe.state.link_paths(probe.hwnd, vec![payload.clone()], Home::Desktop, None)?;
    assert_eq!(
        submit(&boxed_link, boxed, MK_SHIFT, allowed)?,
        (DROPEFFECT_LINK, DROPEFFECT_LINK)
    );
    assert_eq!(
        submit(&rejected, boxed, MK_SHIFT, DROPEFFECT_MOVE)?.1,
        DROPEFFECT_NONE
    );
    let (cancel_data, _) = start(&cancelled, boxed, no_keys, allowed)?;
    unsafe {
        target.DragLeave()?;
    }
    let mut cancel_effect = allowed;
    unsafe {
        target.Drop(&cancel_data, no_keys, physical(boxed), &mut cancel_effect)?;
    }
    assert_eq!(cancel_effect, DROPEFFECT_NONE);
    assert_eq!(
        submit(&copied, native, MK_CONTROL, allowed)?,
        (DROPEFFECT_COPY, DROPEFFECT_COPY)
    );
    let destination = native_folder.join("copied.txt");
    let deadline = Instant::now() + Duration::from_secs(4);
    while !destination.is_file() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read(&destination)?, fs::read(&copied)?);
    let snapshot = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    let loose_id = snapshot
        .items
        .iter()
        .find(|v| v.item.source == payload && v.external_reference && v.home == Home::Desktop)
        .unwrap()
        .item
        .id
        .clone();
    let boxed_id = snapshot
        .items
        .iter()
        .find(|v| {
            v.item.source == boxed_link && v.external_reference && v.home == Home::Box(BoxId(1))
        })
        .unwrap()
        .item
        .id
        .clone();
    assert_eq!(snapshot.items.len(), 3);
    assert!(snapshot.items.iter().all(|v| v.item.source != rejected
        && v.item.source != cancelled
        && v.item.source != copied));
    let actual_shell_path = |value: &IShellItem| -> Result<PathBuf> {
        unsafe {
            let name = value.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            windows::Win32::System::Com::CoTaskMemFree(Some(name.0.cast()));
            Ok(path)
        }
    };
    let shell_link = actual_shell_path(&probe.host.transfer_item(&boxed_link)?)?;
    assert_eq!(shell_link, boxed_link);
    drop(probe);
    let restarted = Probe::new_in(&[native_folder.as_path()], true, Some(state_path))?;
    assert_eq!(
        restarted
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot(),
        snapshot
    );
    assert_eq!(
        actual_shell_path(&restarted.host.transfer_item(&boxed_link)?)?,
        boxed_link
    );
    {
        let mut model = restarted.state.model.borrow_mut();
        model.commit_organizer(Command::ForgetExternal {
            item: boxed_id.clone(),
        })?;
        restarted.host.install_external(&model.entries);
        assert!(!model.entries.iter().any(|entry| entry.identity == boxed_id));
        assert!(restarted.host.transfer_item(&boxed_link).is_err());
        assert_eq!(fs::read(&boxed_link)?, source_bytes);
        model.commit_organizer(Command::Undo)?;
        restarted.host.install_external(&model.entries);
        assert_eq!(
            actual_shell_path(&restarted.host.transfer_item(&boxed_link)?)?,
            boxed_link
        );
    }
    restarted.state.bind_transfer(restarted.hwnd)?;
    let before_agent = restarted
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .revision();
    assert!(
        restarted
            .state
            .link_paths(
                restarted.hwnd,
                vec![agent.clone()],
                Home::Desktop,
                Some(before_agent + 1)
            )
            .is_err()
    );
    assert_eq!(
        restarted
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .revision(),
        before_agent
    );
    let linked = restarted.state.link_paths(
        restarted.hwnd,
        vec![agent.clone()],
        Home::Desktop,
        Some(before_agent),
    )?;
    assert_eq!(linked.revision, before_agent + 1);
    assert_eq!(
        actual_shell_path(&restarted.host.transfer_item(&agent)?)?,
        agent
    );
    let overlay_id = BoxId(2);
    {
        let mut model = restarted.state.model.borrow_mut();
        let folder_id = model
            .entries
            .iter()
            .find(|row| row.path == native_folder)
            .unwrap()
            .id;
        model.commit_organizer(Command::AddBox {
            title: "透明覆盖".into(),
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 240,
                height: 240,
            },
        })?;
        model.commit_organizer(Command::SetBoxBackground {
            id: overlay_id,
            background: organizer::BoxBackground::Transparent,
        })?;
        assert_eq!(
            model.geometry.drop_panel_at(native).map(|panel| panel.id),
            Some(overlay_id)
        );
        assert_eq!(
            model.input.hit(&model.hit_layout(), native),
            Some(folder_id)
        );
        assert!(model.shell_item_hit(native).is_none());
    }
    let overlay_input = incoming.join("overlay-source.txt");
    fs::write(
        &overlay_input,
        b"the transparent body accepts a reference, never a disk copy",
    )?;
    let screen = screen(restarted.hwnd, native);
    let at = POINTL {
        x: screen.x,
        y: screen.y,
    };
    let target = restarted
        .state
        .transfer
        .borrow()
        .as_ref()
        .unwrap()
        .registered_target_for_test();
    let data = shell::drag_drop::explorer_file_data_for_test(restarted.hwnd, &overlay_input)?;
    let mut hover = allowed;
    let mut dropped = allowed;
    unsafe {
        target.DragEnter(&data, MK_CONTROL | MK_LBUTTON, at, &mut hover)?;
        target.Drop(&data, MK_CONTROL, at, &mut dropped)?;
    }
    assert_eq!((hover, dropped), (DROPEFFECT_LINK, DROPEFFECT_LINK));
    assert!(!native_folder.join("overlay-source.txt").try_exists()?);
    assert!(overlay_input.try_exists()?);
    assert!(
        restarted
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot()
            .items
            .iter()
            .any(|row| row.item.source == overlay_input && row.home == Home::Box(overlay_id))
    );
    let result = out.join("result.json");
    fs::write(
        &result,
        serde_json::to_vec_pretty(&json!({
            "same_registered_com_target":true, "native_file_data_object":true,
            "physical_mouse_delivery":false,
            "wallpaper_shell_copy_and_move":true,"native_new_folder":true,
            "loose_reference":loose_id,"loose_reference_source":"explicit_link_paths","boxed_reference":boxed_id,
            "restart_restored_reference":true,"undo_restored_removed_reference":true,"agent_link_and_stale_revision":true,
            "shortcut_shell_object_is_source":shell_link,
            "reference_effect":"link","move_only_rejected":true,"cancel_without_ghost":true,
            "transparent_box_over_visible_folder_returns_link_and_no_disk_copy":true,
            "explicit_directory_effect":"copy","copied_path":destination,"original_copy_source_retained":copied.is_file(),
            "link_bytes_unchanged":fs::read(&boxed_link)? == source_bytes,
        }))?,
    )?;
    println!("{}", result.display());
    Ok(())
}

#[test]
#[ignore = "uses the real registered target and only new folders on a private non-input Win32 desktop"]
fn local_registered_drop_uses_windows_default_and_final_keys() {
    std::thread::spawn(|| check_local_native_default().map_err(|error| error.to_string()))
        .join()
        .unwrap()
        .unwrap();
}

fn check_local_native_default() -> Result<()> {
    use organizer::{Bounds, Command};
    use windows::Win32::{
        Foundation::POINTL,
        System::SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
    };
    let isolated = IsolatedDesktop::enter()?;
    assert_ne!(isolated.owned, isolated.input);
    unsafe {
        OleInitialize(None)?;
    }
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() };
        }
    }
    let _ole = Ole;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let out = Path::new(env!("DESKTOP_EXPERIMENT_ROOT"))
        .join("test/output/self-draw-desktop")
        .join(format!(
            "local-directory-intent-{}-{stamp}",
            std::process::id()
        ));
    let source_dir = out.join("source");
    let destination = out.join("target");
    fs::create_dir_all(&source_dir)?;
    fs::create_dir(&destination)?;
    let source = source_dir.join("A.txt");
    let copied = destination.join("A.txt");
    let bytes = b"this file belongs only to the isolated fixture";
    fs::write(&source, bytes)?;
    let original_modified = fs::metadata(&source)?.modified()?;
    let store = out.join("layout.json");
    let probe = Probe::new_in(
        &[source.as_path(), destination.as_path()],
        true,
        Some(store.clone()),
    )?;
    probe.state.bind_transfer(probe.hwnd)?;
    let (lease, registered) = {
        let transfer = probe.state.transfer.borrow();
        let value = transfer.as_ref().unwrap();
        (value.lease(), value.registered_target_for_test())
    };
    {
        let mut model = probe.state.model.borrow_mut();
        model.commit_organizer(Command::AddBox {
            title: "逻辑盒".into(),
            bounds: Bounds {
                x: 320,
                y: 72,
                width: 252,
                height: 232,
            },
        })?;
        model.paint(probe.hwnd, &*probe.host)?;
    }
    let original_snapshot = probe
        .state
        .model
        .borrow()
        .organizer
        .as_ref()
        .unwrap()
        .model
        .snapshot();
    let original_journal = fs::read(&store)?;
    let folder = {
        let model = probe.state.model.borrow();
        let icon = model.visuals.iter().find(|v| v.item.folder).unwrap().icon;
        Point {
            x: (icon.left + icon.right) / 2,
            y: (icon.top + icon.bottom) / 2,
        }
    };
    let physical = |client: Point| -> POINTL {
        let screen = screen(probe.hwnd, client);
        POINTL {
            x: screen.x,
            y: screen.y,
        }
    };
    let native = physical(folder);
    let external = physical(Point { x: -200, y: -200 });
    let boxed = physical(Point { x: 500, y: 235 });
    let no_keys = MODIFIERKEYS_FLAGS(0);
    let items = [probe.host.transfer_item(&source)?];
    let intact = || -> Result<()> {
        assert_eq!(fs::read(&source)?, bytes);
        assert_eq!(fs::metadata(&source)?.modified()?, original_modified);
        assert!(!copied.exists());
        assert_eq!(
            probe
                .state
                .model
                .borrow()
                .organizer
                .as_ref()
                .unwrap()
                .model
                .snapshot(),
            original_snapshot
        );
        assert_eq!(fs::read(&store)?, original_journal);
        Ok(())
    };

    let check_move_and_restore = || -> Result<()> {
        let until = Instant::now() + Duration::from_secs(4);
        while (source.exists() || !copied.exists()) && Instant::now() < until {
            pump();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!source.exists(), "plain same-volume drop must move the file");
        assert_eq!(fs::read(&copied)?, bytes);
        fs::rename(&copied, &source)?;
        intact()
    };
    // Drop may be delivered immediately after the key transition, without
    // a matching DragOver. Releasing Ctrl restores the default same-volume MOVE.
    for report_release_hover in [false, true] {
        shell::drag_drop::with_local_payload_for_test(&lease, &items, |data, allowed| {
            let mut effect = allowed;
            unsafe {
                registered.DragEnter(data, MK_LBUTTON | MK_CONTROL, native, &mut effect)?;
            }
            assert_eq!(effect, DROPEFFECT_COPY);
            if report_release_hover {
                effect = allowed;
                unsafe {
                    registered.DragOver(MK_LBUTTON, native, &mut effect)?;
                }
                assert_eq!(effect, DROPEFFECT_MOVE);
            }
            effect = allowed;
            unsafe {
                registered.Drop(data, no_keys, native, &mut effect)?;
            }
            assert!(effect == DROPEFFECT_NONE || effect == DROPEFFECT_MOVE);
            Ok(())
        })?;
        check_move_and_restore()?;
    }

    // The real outgoing data object retains its local lease on DragLeave and
    // later DragEnter, just as when the OLE cursor goes to an external HWND.
    shell::drag_drop::with_local_payload_for_test(&lease, &items, |data, allowed| {
        let mut effect = allowed;
        unsafe {
            registered.DragEnter(data, MK_LBUTTON, external, &mut effect)?;
        }
        assert_eq!(effect, DROPEFFECT_NONE);
        unsafe {
            registered.DragLeave()?;
        }
        effect = allowed;
        unsafe {
            registered.DragEnter(data, MK_LBUTTON, native, &mut effect)?;
        }
        assert_eq!(effect, DROPEFFECT_MOVE);
        effect = allowed;
        unsafe {
            registered.Drop(data, no_keys, native, &mut effect)?;
        }
        assert!(effect == DROPEFFECT_NONE || effect == DROPEFFECT_MOVE);
        Ok(())
    })?;
    check_move_and_restore()?;

    shell::drag_drop::with_local_payload_for_test(&lease, &items, |data, allowed| {
        let mut effect = allowed;
        unsafe {
            registered.DragEnter(data, MK_LBUTTON, boxed, &mut effect)?;
        }
        // The token helper owns no actual pressed gesture. An authenticated
        // IDataObject alone cannot claim a managed return placement.
        assert_eq!(effect, DROPEFFECT_NONE);
        effect = allowed;
        unsafe {
            registered.Drop(data, no_keys, boxed, &mut effect)?;
        }
        assert_eq!(effect, DROPEFFECT_NONE);
        Ok(())
    })?;
    intact()?;

    shell::drag_drop::with_local_payload_for_test(&lease, &items, |data, allowed| {
        let mut effect = allowed;
        unsafe {
            registered.DragEnter(data, MK_LBUTTON | MK_CONTROL, native, &mut effect)?;
        }
        assert_eq!(effect, DROPEFFECT_COPY);
        effect = allowed;
        unsafe {
            registered.Drop(data, MK_CONTROL, native, &mut effect)?;
        }
        assert_eq!(effect, DROPEFFECT_COPY);
        Ok(())
    })?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while !copied.is_file() && Instant::now() < deadline {
        pump();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read(&source)?, bytes);
    assert_eq!(fs::read(&copied)?, bytes);
    assert_eq!(
        probe
            .state
            .model
            .borrow()
            .organizer
            .as_ref()
            .unwrap()
            .model
            .snapshot(),
        original_snapshot
    );
    let report = out.join("result.json");
    fs::write(
        &report,
        serde_json::to_vec_pretty(&json!({
            "same_registered_native_target":true, "same_outgoing_shell_data_identity":true,
            "physical_mouse_delivery":false, "source":source, "copied":copied,
            "release_ctrl_with_or_without_final_hover_moves_and_preserves_layout":true,
            "reenter_after_external_leave_without_modifier_moves_and_preserves_layout":true,
            "local_token_without_bound_source_cannot_organize":true,
            "hold_ctrl_explicit_copy_preserved_source_and_layout":true,
        }))?,
    )?;
    println!("{}", report.display());
    Ok(())
}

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

struct IsolatedDesktop {
    owned: HDESK,
    previous: HDESK,
    input: HDESK,
}
impl IsolatedDesktop {
    fn enter() -> Result<Self> {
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
    state: Box<Window>,
    host: Rc<LiveHost>,
    point: LPARAM,
    id: usize,
}
impl Probe {
    fn new(path: &Path, product: bool) -> Result<Self> {
        let work = RECT {
            left: 0,
            top: 0,
            right: 480,
            bottom: 320,
        };
        let area = Area {
            monitor: work,
            work,
        };
        let item: IShellItem =
            unsafe { SHCreateItemFromParsingName(PCWSTR(shell::wide(path).as_ptr()), None)? };
        let flags = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_FILESYSTEM)? };
        let row = NativeEntry {
            path: path.to_owned(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            item,
            desktop_pidl: Rc::new(Pidl(std::ptr::null_mut())),
            position: Point { x: 50, y: 50 },
            folder: flags.contains(SFGAO_FOLDER),
            filesystem: flags.contains(SFGAO_FILESYSTEM),
            renamed: None,
        };
        let host = Rc::new(LiveHost::for_open_check(
            Rc::new(RefCell::new(vec![row])),
            area,
            product,
        )?);
        let model = Model::new(&*host, area, 96)?;
        let icon = model.hits[0].icon;
        let id = model.hits[0].id;
        let (x, y) = ((icon.left + icon.right) / 2, (icon.top + icon.bottom) / 2);
        let state = Box::new(Window {
            host: host.clone(),
            model: RefCell::new(model),
            busy: Cell::new(false),
            inspect: None,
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
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(CLASS, Some(self.instance));
        }
        pump();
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

fn shortcut(path: &Path, target: &Path, arguments: Option<&Path>) -> Result<()> {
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

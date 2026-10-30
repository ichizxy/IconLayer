//! Own read-only DefView without an ExplorerBrowser container. No desktop changes.
use super::*;
mod browser;
mod painting;
struct View {
    shell: IShellView,
    _browser: IShellBrowser,
}
impl View {
    fn create(parent: HWND, state: Arc<State>) -> AppResult<Self> {
        unsafe {
            let folder = SHGetDesktopFolder()?;
            // Ask for a fresh default view, never an interface to Explorer's view.
            let mut creation = SFV_CREATE {
                cbSize: std::mem::size_of::<SFV_CREATE>() as u32,
                pshf: std::mem::ManuallyDrop::new(Some(folder.clone())),
                ..Default::default()
            };
            let created = SHCreateShellFolderView(&creation);
            std::mem::ManuallyDrop::drop(&mut creation.pshf);
            let shell: IShellView = created?;
            let browser: IShellBrowser = browser::Browser {
                parent,
                folder,
                state,
            }
            .into();
            let owner = Self {
                shell,
                _browser: browser,
            };
            owner.shell.CreateViewWindow(
                None,
                &FOLDERSETTINGS {
                    ViewMode: FVM_ICON.0 as u32,
                    fFlags: (FWF_DESKTOP
                        | FWF_TRANSPARENT
                        | FWF_NOSCROLL
                        | FWF_NOWEBVIEW
                        | FWF_NOBROWSERVIEWSTATE
                        | FWF_AUTOARRANGE)
                        .0 as u32,
                },
                &owner._browser,
                &RECT {
                    left: 0,
                    top: 0,
                    right: 600,
                    bottom: 400,
                },
            )?;
            let window = owner.shell.GetWindow()?;
            let mut process = 0;
            GetWindowThreadProcessId(window, Some(&mut process));
            if process != std::process::id() {
                return Err("直接视图不是本进程窗口".into());
            }
            owner.shell.UIActivate(SVUIA_ACTIVATE_NOFOCUS.0 as u32)?;
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            Ok(owner)
        }
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = self.shell.DestroyViewWindow();
        }
    }
}
pub(in crate::platform::windows) fn run() -> AppResult<serde_json::Value> {
    run_host(false)
}
pub(in crate::platform::windows) fn glass_run() -> AppResult<serde_json::Value> {
    run_host(true)
}
fn run_host(glass: bool) -> AppResult<serde_json::Value> {
    let _ole = crate::platform::windows::ole::Apartment::new()?;
    let before = super::super::super::appearance()?;
    let positions = super::super::super::layout_snapshot()?;
    let result = run_view(glass);
    if super::super::super::appearance()? != before
        || super::super::super::layout_snapshot()? != positions
    {
        return Err("直接视图试验前后原生桌面属性或位置发生变化".into());
    }
    result
}
fn run_view(glass: bool) -> AppResult<serde_json::Value> {
    let state = Arc::new(State::default());
    let source = source::Source::new(true, &state)?;
    let window = if glass {
        PreviewWindow::glass()?
    } else {
        PreviewWindow::create(true)?
    };
    let mut dwm = if glass {
        Some(glass::configure(window.handle())?)
    } else {
        None
    };
    let native = View::create(window.handle(), state.clone())?;
    let view: IFolderView = native.shell.cast()?;
    wait_items(&view, &source.expected)?;
    let mut filtered = source.expected.clone();
    filtered.pop_first().ok_or("没有可过滤的系统项目")?;
    *state.included.lock().map_err(|_| "过滤状态不可用")? = Some(filtered.clone());
    unsafe {
        native.shell.Refresh()?;
    }
    wait_items(&view, &filtered)?;
    unsafe {
        for index in 0..filtered.len() {
            view.SelectItem(index as i32, SVSI_SELECT.0 as u32)?;
        }
        if view.ItemCount(SVGIO_SELECTION)? != filtered.len() as i32 {
            return Err("直接视图选择包含过滤之外的项目".into());
        }
    }
    *state.included.lock().map_err(|_| "过滤状态不可用")? = Some(source.expected.clone());
    unsafe {
        native.shell.Refresh()?;
    }
    wait_items(&view, &source.expected)?;
    window.show(true)?;
    let visible = unsafe {
        IsWindowVisible(window.handle()).as_bool()
            && IsWindowVisible(native.shell.GetWindow()?).as_bool()
    };
    if !visible {
        return Err("原生宿主或子视图隐藏，不能进行可见宿主试验".into());
    }
    if let Some(dwm) = &mut dwm {
        dwm["host_and_view_visible"] = serde_json::json!(visible);
    }
    // Enumeration can finish while the Shell image worker is still returning
    // placeholders. Pump our own queue before assessing rendered content.
    let settle = Instant::now() + Duration::from_millis(800);
    while Instant::now() < settle && window.alive() {
        pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    pump();
    let mut controls = Vec::<serde_json::Value>::new();
    unsafe {
        let _ = EnumChildWindows(
            Some(window.handle()),
            Some(child_info),
            LPARAM(&mut controls as *mut _ as isize),
        );
    }
    let print_probe = paint::capture(window.handle(), &view, "direct")?;
    if print_probe["native_content_printed"] != true {
        return Err("原生直接视图没有绘出实际图标，不能把空画布算作透明通过".into());
    }
    let style_comparison = painting::compare(window.handle(), &view)?;
    while window.alive() {
        let mut msg = MSG::default();
        let code = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if code.0 < 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        if code.0 == 0 || window::is_closed_message(&msg) {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(view);
    drop(native);
    drop(window);
    pump();
    if Arc::strong_count(&state) != 1 {
        return Err("直接原生视图没有释放过滤回调".into());
    }
    Ok(
        serde_json::json!({"direct_native_view":"finished","dwm_host":dwm,"controls":controls,"native_items":source.expected.len(),"filtered_items":filtered.len(),"refresh_restores_items":true,"native_selection_filtered":true,"filter_callback_released":true,"include_calls":state.calls.load(Ordering::Relaxed),"read_only":true,"production_enabled":false,"real_desktop_unchanged":true,"original_icon_positions_unchanged":true,"print_probe":print_probe,"style_comparison":style_comparison}),
    )
}

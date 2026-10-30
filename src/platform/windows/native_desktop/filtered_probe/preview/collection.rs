use super::*;
mod fixture;
mod input;
use windows::Win32::System::Com::IDataObject;
pub(in crate::platform::windows) fn check() -> AppResult<serde_json::Value> {
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources,
    };
    let resources = || unsafe {
        (
            GetGuiResources(GetCurrentProcess(), GR_GDIOBJECTS),
            GetGuiResources(GetCurrentProcess(), GR_USEROBJECTS),
        )
    };
    // First view warms native Shell caches; subsequent complete lifetimes must
    // release their HWNDs and drawing resources, without a permanent view.
    let mut result = run(true)?;
    let before = resources();
    for _ in 0..6 {
        run(true)?;
    }
    let after = resources();
    if after.0 > before.0 || after.1 > before.1 {
        return Err(format!("原生集合重复释放后 GDI/USER 增长：{before:?} → {after:?}").into());
    }
    result["lifecycle"] = serde_json::json!({"measured_rounds":6,"gdi_before":before.0,"gdi_after":after.0,"user_before":before.1,"user_after":after.1,"passed":true});
    Ok(result)
}
pub(in crate::platform::windows) fn run(smoke: bool) -> AppResult<serde_json::Value> {
    let _ole = crate::platform::windows::ole::Apartment::new()?;
    let before = crate::platform::windows::native_desktop::appearance()?;
    let positions = crate::platform::windows::native_desktop::layout_snapshot()?;
    let result = run_view(smoke);
    if crate::platform::windows::native_desktop::appearance()? != before
        || crate::platform::windows::native_desktop::layout_snapshot()? != positions
    {
        return Err("原生集合试验改变了原桌面属性/位置".into());
    }
    result
}
fn run_view(smoke: bool) -> AppResult<serde_json::Value> {
    let mut shell_source = crate::platform::windows::shell::WindowsShell::create()?;
    let system: BTreeSet<_> = shell_source
        .desktop_items()?
        .into_iter()
        .filter_map(|item| match item.target {
            crate::domain::catalog::ItemTarget::Shell(id) => Some(id.to_lowercase()),
            _ => None,
        })
        .collect();
    let fixture = fixture::Fixture::create()?;
    let mut expected = system.clone();
    expected.extend(fixture.names.iter().cloned());
    let window = PreviewWindow::collection()?;
    let input_site =
        crate::platform::windows::native_desktop::input_site::InputSite::new(window.handle())?;
    let mut dwm = glass::configure(window.handle())?;
    let native = Host::attach_site(
        window.handle(),
        (FWF_TRANSPARENT | FWF_AUTOARRANGE | FWF_NOWEBVIEW | FWF_NOBROWSERVIEWSTATE).0 as u32,
        false,
        Some(input_site.site()),
    )?;
    let input = input::Session::new(window.handle(), input_site.connect(&native.browser)?)?;
    let options: IFolderViewOptions = native.browser.cast()?;
    unsafe {
        options.SetFolderViewOptions(FVO_VISTALAYOUT, FVO_VISTALAYOUT)?;
    }
    let targets = |names: &BTreeSet<String>| {
        names
            .iter()
            .map(|name| {
                if name.starts_with("::{") {
                    crate::domain::catalog::ItemTarget::Shell(name.clone())
                } else {
                    crate::domain::catalog::ItemTarget::FileSystem(name.into())
                }
            })
            .collect::<Vec<_>>()
    };
    // FillFromObject performs a namespace walk (containers can become their
    // contents). Seed with one fixture leaf, then add exact members directly.
    let seed = BTreeSet::from([fixture.excluded.clone()]);
    let data = crate::platform::windows::ole::item_data(&targets(&seed))?;
    unsafe {
        native.browser.SetOptions(
            EBO_NOBORDER | EBO_NOTRAVELLOG | EBO_NOPERSISTVIEWSTATE | EBO_NAVIGATEONCE,
        )?;
        native.browser.FillFromObject(&data, EBF_NODROPTARGET)?;
    }
    let view = wait(&native, &BTreeSet::new())?;
    let shell: IShellView = view.cast()?;
    let child = unsafe { shell.GetWindow()? };
    let mut child_process = 0;
    unsafe {
        GetWindowThreadProcessId(child, Some(&mut child_process));
    }
    if child_process != std::process::id() {
        return Err("原生集合试验拒绝修改外部视图".into());
    }
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow(child.0, 0);
    }
    if unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(child.0) != 0 } {
        return Err("只读原生集合未禁用文件操作输入".into());
    }
    let folder: IResultsFolder = unsafe { view.GetFolder()? };
    unsafe {
        folder.RemoveAll()?;
        for name in &expected {
            let text = crate::platform::windows::wide(name);
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(text.as_ptr()), None)?;
            folder.AddItem(&item)?;
        }
    }
    wait_items(&view, &expected)?;
    let mut filtered = expected.clone();
    filtered.remove(&fixture.excluded);
    if let Some(system) = system.first() {
        filtered.remove(system);
    }
    unsafe {
        for name in expected.difference(&filtered) {
            let text = crate::platform::windows::wide(name);
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(text.as_ptr()), None)?;
            folder.RemoveItem(&item)?;
        }
    }
    wait_items(&view, &filtered)?;
    unsafe {
        for index in 0..filtered.len() {
            view.SelectItem(index as i32, SVSI_SELECT.0 as u32)?;
        }
        if view.ItemCount(SVGIO_SELECTION)? != filtered.len() as i32 {
            return Err("原生集合选择包括已过滤项目".into());
        }
    }
    unsafe {
        for name in expected.difference(&filtered) {
            let text = crate::platform::windows::wide(name);
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(text.as_ptr()), None)?;
            folder.AddItem(&item)?;
        }
    }
    wait_items(&view, &expected)?;
    unsafe {
        view.SelectItem(0, (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0) as u32)?;
        for index in 1..expected.len() {
            view.SelectItem(index as i32, SVSI_SELECT.0 as u32)?;
        }
    }
    let data: IDataObject = unsafe { shell.GetItemObject(SVGIO_SELECTION)? };
    let read = crate::platform::windows::ole::read_items(&data)?;
    let actual: BTreeSet<_> = read
        .into_iter()
        .map(|t| match t {
            crate::domain::catalog::ItemTarget::FileSystem(p) => p
                .components()
                .collect::<std::path::PathBuf>()
                .to_string_lossy()
                .to_lowercase(),
            crate::domain::catalog::ItemTarget::Shell(s) => s.to_lowercase(),
        })
        .collect();
    if actual != expected {
        return Err(format!("原生集合数据对象丢失或改变身份：{actual:?}").into());
    }
    drop(data);
    let input_checks = input.check(&view)?;
    window.show(smoke)?;
    dwm["host_and_view_visible"] = serde_json::json!(unsafe {
        IsWindowVisible(window.handle()).as_bool() && IsWindowVisible(shell.GetWindow()?).as_bool()
    });
    let settle = Instant::now() + Duration::from_millis(800);
    while Instant::now() < settle && window.alive() {
        pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    let label = fixture
        .root
        .file_name()
        .ok_or("夹具名称不可用")?
        .to_string_lossy();
    let print_probe = if window.alive() {
        let probe = paint::capture(window.handle(), &view, &label)
            .map_err(|e| format!("集合已通过成员/选择/身份往返，但打印检查失败：{e}"))?;
        if probe["native_content_printed"] != true {
            return Err("原生集合没有绘出内容".into());
        }
        probe
    } else {
        serde_json::json!({"skipped":"preview closed before paint probe"})
    };
    while window.alive() {
        let mut message = MSG::default();
        let code = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if code.0 < 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        if code.0 == 0 || window::is_closed_message(&message) {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    drop(view);
    drop(folder);
    drop(shell);
    drop(input);
    drop(native);
    drop(window);
    pump();
    if unsafe { IsWindow(Some(child)).as_bool() } {
        return Err("原生集合子视图未随宿主释放".into());
    }
    if !fixture.unchanged()? {
        return Err("原生集合改变了夹具字节".into());
    }
    Ok(
        serde_json::json!({"native_collection":"passed","input_bridge":input_checks,"provider":"ExplorerBrowser.FillFromObject / IResultsFolder","items":expected.len(),"system_items":system.len(),"fixture_items":fixture.names.len(),"filtered_items":filtered.len(),"membership_roundtrip_selection":true,"native_data_object_all_identities":true,"fixture_bytes_unchanged":true,"real_desktop_unchanged":true,"read_only":true,"native_child_input_disabled":true,"close_caption_available":true,"smoke":smoke,"production_enabled":false,"dwm":dwm,"print_probe":print_probe}),
    )
}

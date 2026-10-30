//! Optional visible desktop-layer experiment. All interactive files are disposable
//! copies created by this process, never a replacement for the real desktop view.
use super::*;
mod collection;
mod direct;
pub(in crate::platform::windows) use collection::check as collection_check;
pub(in crate::platform::windows) use collection::run as collection_run;
pub(in crate::platform::windows) use direct::glass_run;
pub(in crate::platform::windows) use direct::run as direct_run;
mod glass;
mod paint;
mod source;
mod window;
use window::PreviewWindow;

struct Fixture {
    root: std::path::PathBuf,
    base: std::path::PathBuf,
}
impl Fixture {
    fn create() -> AppResult<Self> {
        let base = std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("test/output"))?;
        std::fs::create_dir_all(&base)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let fixture = Self {
            root: base.join(format!(
                "native-filter-preview-{}-{stamp}",
                std::process::id()
            )),
            base,
        };
        std::fs::create_dir(&fixture.root)?;
        std::fs::write(
            fixture.root.join("已入盒试验.txt"),
            b"excluded only in the native view",
        )?;
        std::fs::write(
            fixture.root.join("散放文件.tmp"),
            b"disposable native desktop preview",
        )?;
        std::fs::create_dir(fixture.root.join("散放目录"))?;
        Ok(fixture)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let (Ok(base), Ok(root)) = (self.base.canonicalize(), self.root.canonicalize()) {
            // Recursive cleanup is restricted to our unique direct output child.
            if root.parent() == Some(base.as_path())
                && root
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("native-filter-preview-"))
            {
                let _ = std::fs::remove_dir_all(root);
            }
        }
    }
}

pub(in crate::platform::windows) fn run(
    smoke: bool,
    system_namespace: bool,
) -> AppResult<serde_json::Value> {
    let smoke = smoke || system_namespace;
    let _ole = crate::platform::windows::ole::Apartment::new()?;
    let before = super::super::appearance()?;
    let layout_before = super::super::layout_snapshot()?;
    let result = run_preview(smoke, system_namespace);
    // Check the real desktop even if an experimental native view failed to load.
    if super::super::appearance()? != before || super::super::layout_snapshot()? != layout_before {
        return Err("试验前后原生桌面属性或位置发生变化".into());
    }
    result
}

fn run_preview(smoke: bool, system_namespace: bool) -> AppResult<serde_json::Value> {
    let state = Arc::new(State::default());
    let source = source::Source::new(system_namespace, &state)?;
    let window = PreviewWindow::create(source.read_only)?;
    let flags = (FWF_DESKTOP
        | FWF_TRANSPARENT
        | FWF_NOWEBVIEW
        | FWF_NOSCROLL
        | FWF_NOBROWSERVIEWSTATE
        | FWF_AUTOARRANGE)
        .0 as u32;
    let host = Host::attach(window.handle(), flags, false)?;
    let site: IFolderFilterSite = host.browser.cast()?;
    let filter: IFolderFilter = Filter(state.clone()).into();
    unsafe {
        site.SetFilter(&filter)?;
    }
    source.browse(&host)?;
    let view = wait(&host, &source.expected).map_err(|error| {
        let actual = unsafe { host.browser.GetCurrentView::<IFolderView>() }.ok()
            .and_then(|view| names(&view).ok()).map(|mut names| {
                names.retain(|name| name.starts_with("::{"));
                names
            });
        format!(
            "{error}；过滤回调 {} 次；枚举标志 {:?}；预期系统标识 {:?}；观察到系统标识 {:?}；实际视图 {:?}；原生桌面属性/位置退出前复查",
            state.calls.load(Ordering::Relaxed), state.enum_flags.lock().ok(),
            state.included.lock().ok(), state.namespace_seen.lock().ok(), actual
        )
    })?;
    let mut controls = Vec::<serde_json::Value>::new();
    unsafe {
        let _ = EnumChildWindows(
            Some(host.parent),
            Some(child_info),
            LPARAM(&mut controls as *mut _ as isize),
        );
    }
    window.show(smoke)?;
    pump();
    let print_probe = paint::capture(
        window.handle(),
        &view,
        if system_namespace {
            "system"
        } else {
            "fixture"
        },
    )?;
    let mut size = RECT::default();
    while window.alive() {
        let mut message = MSG::default();
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 < 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        if result.0 == 0 || window::is_closed_message(&message) {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if window.alive() {
            let mut current = RECT::default();
            unsafe {
                GetClientRect(window.handle(), &mut current)?;
            }
            if current != size {
                unsafe {
                    host.browser.SetRect(None, current)?;
                }
                size = current;
            }
        }
    }
    drop(view);
    drop(site);
    drop(filter);
    drop(host);
    drop(window);
    Ok(
        serde_json::json!({"native_filter_desktop_preview":"finished","smoke":smoke,"controls":controls,
        "initial_native_items":source.expected.len(),"excluded_fixture_hidden":!system_namespace,
        "namespace_only_read_only":system_namespace,"real_desktop_unchanged":true,"original_icon_positions_unchanged":true,
        "fixture_bytes_unchanged":source.unchanged(smoke)?,"print_probe":print_probe,
        "normal_application_occlusion_and_wallpaper":"requires visual verification",
        "production_enabled":false,"own_bitmap_rendering":false}),
    )
}

//! Explicit live session: own children of DefView; a separate watchdog owns
//! the exact Explorer list visibility. Neither process changes Shell settings.
use super::*;
use crate::{
    badge_settings::{Appearances, Choices, Control, Overrides, Store},
    desktop::NativeView,
    live::{Inventory, LiveHost, preserve_confirmed_renames},
    shell::background::{REFRESH_MESSAGE, explorer},
    takeover_recovery::{self, Recovery},
};
use windows::{Win32::Foundation::RECT, core::PCWSTR};
use windows_sys::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};

#[path = "desktop_changes.rs"]
mod desktop_changes;
use desktop_changes::{Changes, FileChanges, ShellChanges};

#[cfg(test)]
#[path = "settings_check.rs"]
mod settings_check;

const CONTROL: PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.Control.v1");
const LAYER: PCWSTR = w!("DesktopOrganizer.SelfDrawDesktop.Layer.v1");
const STATUS: u32 = WM_APP + 71;
const CHECK: usize = 25;
const PRODUCT_TRAY: usize = 1 << 29;

struct Class(PCWSTR, HINSTANCE);
impl Class {
    unsafe fn register(name: PCWSTR, procedure: WNDPROC) -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
                std::ptr::null(),
            ));
            if RegisterClassW(&WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: procedure,
                // The live layer is a desktop child, not a cursor owner.
                // Leave WM_SETCURSOR to the Win32 parent/default route; a
                // registered arrow would be reapplied during client hover.
                lpszClassName: name,
                ..Default::default()
            }) == 0
            {
                return Err(windows::core::Error::from_thread().into());
            }
            Ok(Self(name, instance))
        }
    }
}
impl Drop for Class {
    fn drop(&mut self) {
        unsafe {
            let _ = UnregisterClassW(self.0, Some(self.1));
        }
    }
}
struct WindowHandle(HWND);
impl Drop for WindowHandle {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.0)).as_bool() {
                SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
                let _ = ShowWindow(self.0, SW_HIDE);
                let _ = DestroyWindow(self.0);
            }
        }
    }
}
struct DesktopLayer {
    // Windows callbacks are detached before dropping their Model.
    window: WindowHandle,
    state: Box<Window>,
    host: Rc<LiveHost>,
    area: Area,
}
impl DesktopLayer {
    fn create(class: &Class, parent: HWND, host: LiveHost, area: Area, dpi: u32) -> Result<Self> {
        unsafe {
            // Cross-process child creation must match the actual parent's
            // awareness; restore our physical-coordinate context immediately.
            let parent_dpi = GetWindowDpiAwarenessContext(parent.0);
            let original_dpi = SetThreadDpiAwarenessContext(parent_dpi);
            if original_dpi.is_null() {
                return Err("不能按 Explorer 父窗口 DPI 创建桌面层".into());
            }
            let layer = (|| -> Result<WindowHandle> {
                let mut corners = [
                    POINT {
                        x: area.work.left,
                        y: area.work.top,
                    },
                    POINT {
                        x: area.work.right,
                        y: area.work.bottom,
                    },
                ];
                MapWindowPoints(None, Some(parent), &mut corners);
                Ok(WindowHandle(CreateWindowExW(
                    WS_EX_LAYERED,
                    class.0,
                    w!(""),
                    WS_CHILD | WS_CLIPSIBLINGS,
                    corners[0].x,
                    corners[0].y,
                    corners[1].x - corners[0].x,
                    corners[1].y - corners[0].y,
                    Some(parent),
                    None,
                    Some(class.1),
                    None,
                )?))
            })();
            SetThreadDpiAwarenessContext(original_dpi);
            let window = layer?;
            let mut bounds = RECT::default();
            GetWindowRect(window.0, &mut bounds)?;
            if bounds != area.work || GetParent(window.0)? != parent {
                return Err(format!("桌面子层物理工作区不符：{bounds:?} / {:?}", area.work).into());
            }
            let mut model = Model::new(&host, area, dpi)?;
            // Publish a complete alpha frame while hidden, before acquiring
            // permission to touch the Explorer list's visibility.
            model.paint(window.0)?;
            let host = Rc::new(host);
            let state = Box::new(Window {
                host: host.clone(),
                model: RefCell::new(model),
                busy: Cell::new(false),
                inspect: None,
                folder_icons: RefCell::new(None),
            });
            SetWindowLongPtrW(window.0, GWLP_USERDATA, &*state as *const Window as isize);
            Ok(Self {
                window,
                state,
                host,
                area,
            })
        }
    }
    fn show(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    fn prepare_badges(&self, next: Appearances) -> Result<Vec<(usize, Raster)>> {
        let model = self.state.model.borrow();
        self.host
            .badge_updates(&model.entries, model.profile.icon, next)
    }

    fn install_badges(&self, next: Appearances, updates: Vec<(usize, Raster)>) {
        self.host.set_badges(next);
        self.state.install_badge_rasters(self.window.0, updates);
    }
    fn hit_client(&self, p: POINT) -> bool {
        let mut result = 0;
        let coordinates = LPARAM(((p.x as u32 & 0xffff) | ((p.y as u32) << 16)) as isize);
        unsafe {
            SendMessageTimeoutW(
                self.window.0,
                WM_NCHITTEST,
                WPARAM(0),
                coordinates,
                SMTO_ABORTIFHUNG,
                100,
                Some(&mut result),
            )
            .0 != 0
                && result == HTCLIENT as usize
        }
    }
    fn hit_candidates(&self) -> Vec<(POINT, bool)> {
        let model = self.state.model.borrow();
        let to_screen = |p: Point| POINT {
            x: p.x + self.area.work.left,
            y: p.y + self.area.work.top,
        };
        let mut points: Vec<_> = model
            .visuals
            .iter()
            .map(|v| {
                let r = v.icon;
                (
                    to_screen(Point {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    }),
                    true,
                )
            })
            .filter(|(p, _)| point_in(self.area.work, *p))
            .collect();
        let bound = model.profile.grid.bounds;
        let layout = model.hit_layout();
        for y in (12..bound.bottom).step_by(91) {
            for x in (12..bound.right).step_by(81) {
                let p = Point { x, y };
                if model.input.hit(&layout, p).is_none() {
                    points.push((to_screen(p), false));
                }
            }
        }
        points
    }
}
fn point_in(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

// No foreign process is sent a pointer. Status replies are a packed scalar.
unsafe extern "system" fn control(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            STATUS => LRESULT(GetWindowLongPtrW(window, GWLP_USERDATA)),
            _ => DefWindowProcW(window, message, w, l),
        }
    }
}

pub(crate) fn status() -> Result<()> {
    let window = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, CONTROL, None) }.ok();
    let mut state = 0usize;
    let armed = takeover_recovery::is_armed();
    let responding = window.is_some_and(|window| unsafe {
        SendMessageTimeoutW(
            window,
            STATUS,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            800,
            Some(&mut state),
        )
        .0 != 0
    });
    let visible = NativeView::connect()
        .and_then(|v| v.handles())
        .ok()
        .map(|(_, icons)| raw_visible(icons));
    println!(
        "{}",
        json!({"active": armed && responding && state != 0 && visible == Some(false),
        "native_icons_visible":visible,"watchdog_armed":armed,"responding":responding,
        "monitors":state & 31, "items": (state >> 5) & 8191,
        "all_children_accept_client_hit":state & (1 << 28) != 0, "product_tray":state & PRODUCT_TRAY != 0,
        "monitors_with_exposed_blank_hit":(state >> 18) & 31, "monitors_with_exposed_icon_hit":(state >> 23) & 31})
    );
    Ok(())
}
fn raw_visible(window: HWND) -> bool {
    unsafe { GetWindowLongPtrW(window, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0 }
}

fn reconcile(
    native: &NativeView,
    inventory: &Inventory,
    layers: &[DesktopLayer],
    force_reload: bool,
) -> Result<bool> {
    let mut new = native.catalogue()?;
    let different = {
        let current = inventory.borrow();
        preserve_confirmed_renames(&current, &mut new, std::time::Instant::now());
        force_reload
            || new.len() != current.len()
            || new.iter().zip(current.iter()).any(|(a, b)| {
                a.path != b.path
                    || a.name != b.name
                    || a.position != b.position
                    || a.folder != b.folder
                    || a.filesystem != b.filesystem
                    || (a.renamed.is_none() && b.renamed.is_some())
            })
    };
    if different {
        if new
            .iter()
            .any(|row| !layers.iter().any(|layer| layer.area.contains(row.position)))
        {
            return Err("桌面加入工作区外项目；恢复原生桌面".into());
        }
        *inventory.borrow_mut() = new;
        for layer in layers {
            layer.state.model.borrow_mut().reload(&*layer.state.host)?;
            unsafe {
                let _ = InvalidateRect(Some(layer.window.0), None, false);
            }
        }
    }
    Ok(different)
}

fn choose_badge(
    store: &Store,
    choices: Choices,
    control: Control,
    layers: &[DesktopLayer],
) -> Result<Choices> {
    let after = choices.toggled(control);
    let next = after.appearance();
    // Prepare every monitor before saving or changing any of them. Keep the
    // current frame and configuration if the change cannot be saved.
    let updates = layers
        .iter()
        .map(|layer| layer.prepare_badges(next))
        .collect::<Result<Vec<_>>>()?;
    store.save_change(choices, after)?;
    for (layer, rasters) in layers.iter().zip(updates) {
        layer.install_badges(next, rasters);
    }
    Ok(after)
}

pub(crate) fn run_live(preflight: bool, product: bool, overrides: Overrides) -> Result<()> {
    if product && !preflight && takeover_recovery::is_armed() {
        return Err("已有接管会话。请先按 Ctrl+Alt+Shift+D 恢复原生桌面，再启动桌面绘制。".into());
    }
    let mut settings = (product && !preflight)
        .then(|| {
            let store = Store::for_user()?;
            let choices = store.load(overrides)?;
            Ok::<_, Box<dyn std::error::Error>>((store, choices))
        })
        .transpose()?;
    let appearance = settings.as_ref().map_or_else(
        || overrides.for_fixture(),
        |(_, choices)| choices.appearance(),
    );
    let native = Rc::new(NativeView::connect()?);
    let (parent, icons) = native.handles()?;
    if !raw_visible(icons) {
        return Err("原生桌面图标原本不可见；保留原状，不接管".into());
    }
    let areas = Area::all()?;
    if areas.len() > 31 {
        return Err("显示器数量超过本次接管限制".into());
    }
    let inventory: Inventory = Rc::new(RefCell::new(native.catalogue()?));
    if inventory
        .borrow()
        .iter()
        .any(|row| !areas.iter().any(|(area, _)| area.contains(row.position)))
    {
        return Err("存在不属于当前显示器的原生项目，不隐藏原图标".into());
    }
    unsafe {
        let control_class = Class::register(CONTROL, Some(control))?;
        let layer_class = Class::register(LAYER, Some(procedure))?;
        let controller = WindowHandle(CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CONTROL,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(control_class.1),
            None,
        )?);
        let explorer_background = (product && !preflight).then(|| {
            Rc::new(explorer::ExplorerBackground::new(
                controller.0,
                parent,
                icons,
            ))
        });
        let mut layers = Vec::new();
        for &(area, dpi) in &areas {
            let host = LiveHost::new(native.clone(), inventory.clone(), area, product)?
                .with_controller(controller.0)
                .with_explorer_background(explorer_background.clone());
            host.set_badges(appearance);
            layers.push(DesktopLayer::create(&layer_class, parent, host, area, dpi)?);
        }
        let item_count: usize = layers
            .iter()
            .map(|layer| layer.state.model.borrow().visuals.len())
            .sum();
        if item_count != inventory.borrow().len() {
            return Err("自绘项目数与真实桌面不一致，未接管".into());
        }
        let candidates: Vec<Vec<(POINT, bool)>> = layers
            .iter()
            .map(|layer| {
                layer
                    .hit_candidates()
                    .into_iter()
                    .filter(|(p, _)| WindowFromPoint(*p) == icons)
                    .collect()
            })
            .collect();
        if preflight {
            println!(
                "{}",
                json!({"ready":true,"native_icons_visible":true,"monitors":areas.len(),"items":item_count,
                "work_areas":areas.iter().map(|(area,dpi)| json!({"bounds":[area.work.left,area.work.top,area.work.right,area.work.bottom],"dpi":dpi})).collect::<Vec<_>>(),
                "exposed_samples":candidates.iter().map(Vec::len).collect::<Vec<_>>()})
            );
            return Ok(());
        }
        if takeover_recovery::is_armed() {
            return Err("已有接管会话；使用 --status-desktop 或 --restore-desktop".into());
        }
        let _shell = ShellChanges::desktop(controller.0)?;
        let mut files = FileChanges::new(controller.0)?;
        files.sync(&inventory.borrow());
        let mut recovery = Recovery::arm(icons, controller.0)?;
        // The product must have a working restoration control before the
        // watchdog is asked to hide Explorer. The prototype stays unchanged.
        let tray = product
            .then(|| application::TrayOwner::register(controller.0))
            .transpose()
            .map_err(|error| format!("无法添加通知区图标；保留原生桌面：{error}"))?;
        if tray.as_ref().is_some_and(|tray| !tray.ready()) {
            return Err("通知区图标未就绪；保留原生桌面".into());
        }
        let mut settings_window = settings::Presenter::default();
        let folder_paths = || {
            layers
                .iter()
                .flat_map(|layer| layer.state.model.borrow().folder_paths())
                .collect::<Vec<_>>()
        };
        let mut folders = folder_icons::FolderIcons::new(controller.0);
        folders.sync(folder_paths());
        let live = (|| -> Result<()> {
            recovery.hide()?;
            for layer in &layers {
                layer.show()?;
            }
            let mut blanks = 0;
            let mut item_hits = 0;
            for (layer, points) in layers.iter().zip(&candidates) {
                // Ordinary apps may cover a whole monitor. Verify our own
                // child hit-test there without activating or moving the apps.
                let work = layer.area.work;
                let local_probe = POINT {
                    x: work.left + (work.right - work.left) / 2,
                    y: work.top + (work.bottom - work.top) / 2,
                };
                if !layer.hit_client(local_probe) {
                    return Err("桌面子层未接收工作区内的客户区命中；恢复原生图标".into());
                }
                let mut blank = false;
                let mut item = false;
                for &(p, is_item) in points {
                    if WindowFromPoint(p) != layer.window.0 || !layer.hit_client(p) {
                        return Err("桌面自绘层未收到原生露出点的物理命中；恢复原生图标".into());
                    }
                    if is_item {
                        item = true;
                    } else {
                        blank = true;
                    }
                }
                blanks += usize::from(blank);
                item_hits += usize::from(item);
            }
            let report_count = |items| {
                let encoded = layers.len() | (items << 5) | (blanks << 18) | (item_hits << 23);
                SetWindowLongPtrW(
                    controller.0,
                    GWLP_USERDATA,
                    (encoded | (1usize << 28) | if tray.is_some() { PRODUCT_TRAY } else { 0 })
                        as isize,
                );
            };
            report_count(item_count);
            if SetTimer(Some(controller.0), CHECK, 750, None) == 0 {
                return Err("接管健康检查未能启动".into());
            }
            println!(
                "{}",
                json!({"active":true,"monitors":areas.len(),"items":item_count,"all_children_accept_client_hit":true,"product_tray":tray.is_some(),
                "monitors_with_exposed_blank_hit":blanks,"monitors_with_exposed_icon_hit":item_hits,"native_icons_visible":false})
            );
            let mut message = MSG::default();
            let mut changes = Changes::default();
            let mut refresh_requested = false;
            let mut background_sync = false;
            loop {
                match GetMessageW(&mut message, None, 0, 0).0 {
                    -1 => return Err(windows::core::Error::from_thread().into()),
                    0 => {
                        return match message.wParam.0 {
                            0 => Ok(()),
                            2 => Err("通知区图标不可用，已恢复原生桌面".into()),
                            _ => Err("接管绘制已停止".into()),
                        };
                    }
                    _ => {
                        if message.hwnd == controller.0
                            && let (Some(tray), Some((store, choices))) = (&tray, &mut settings)
                        {
                            match message.message {
                                settings::OPEN => {
                                    if let Err(error) = settings_window.show(
                                        tray.window(),
                                        controller.0,
                                        tray.icons(),
                                        choices.appearance(),
                                    ) {
                                        settings_window.error(tray.window(), &*error);
                                    }
                                    continue;
                                }
                                settings::CHANGE => {
                                    if let Some(control) = settings::control(message.wParam) {
                                        match choose_badge(store, *choices, control, &layers) {
                                            Ok(next) => {
                                                *choices = next;
                                                settings_window.sync(choices.appearance());
                                            }
                                            Err(error) => {
                                                settings_window.error(tray.window(), &*error)
                                            }
                                        }
                                    }
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        if message.hwnd == controller.0 && message.message == desktop_changes::SHELL
                        {
                            changes.read_shell(message.wParam, message.lParam);
                            continue;
                        }
                        if message.hwnd == controller.0 && message.message == desktop_changes::FILES
                        {
                            files.read(&mut changes);
                            continue;
                        }
                        if message.hwnd == controller.0 && message.message == folder_icons::CHANGED
                        {
                            folders.changed();
                            continue;
                        }
                        if message.hwnd == controller.0
                            && message.message == WM_TIMER
                            && message.wParam.0 == folder_icons::TIMER
                        {
                            let paths = folders.due();
                            for layer in &layers {
                                layer.state.refresh_folder_paths(layer.window.0, &paths);
                            }
                            continue;
                        }
                        let controller_message = message.hwnd == controller.0;
                        let health = controller_message
                            && message.message == WM_TIMER
                            && message.wParam.0 == CHECK;
                        let completed =
                            controller_message && message.message == explorer::COMPLETED;
                        let background_returned = (completed || health)
                            && explorer_background
                                .as_ref()
                                .is_some_and(|menu| menu.take_refresh());
                        background_sync |= background_returned;
                        let refresh = product
                            && controller_message
                            && (message.message == REFRESH_MESSAGE || background_returned);
                        refresh_requested |= refresh;
                        if refresh || health {
                            if tray.as_ref().is_some_and(|tray| !tray.ready()) {
                                return Err("通知区图标不可用，已恢复原生桌面".into());
                            }
                            if !recovery.healthy()
                                || raw_visible(icons)
                                || Area::all()? != areas
                                || layers.iter().any(|layer| {
                                    let mut rect = RECT::default();
                                    GetParent(layer.window.0).ok() != Some(parent)
                                        || !raw_visible(layer.window.0)
                                        || GetWindowRect(layer.window.0, &mut rect).is_err()
                                        || rect != layer.area.work
                                })
                            {
                                return Err("桌面宿主、工作区或守护发生变化；恢复原生桌面".into());
                            }
                            if !layers
                                .iter()
                                .any(|layer| layer.state.model.borrow().input.tracking())
                            {
                                let force_reload = std::mem::take(&mut refresh_requested);
                                let batch = files.on_health_check(&mut changes, |catalogue| {
                                    Ok((force_reload
                                        || catalogue
                                        || inventory
                                            .borrow()
                                            .iter()
                                            .any(|row| row.renamed.is_some())
                                        || native.item_count()? != inventory.borrow().len())
                                        && reconcile(&native, &inventory, &layers, force_reload)?)
                                })?;
                                if batch.reloaded {
                                    report_count(inventory.borrow().len());
                                    files.sync(&inventory.borrow());
                                    if std::mem::take(&mut background_sync) {
                                        println!(
                                            "{}",
                                            json!({"event":"explorer_background_sync","monitors":layers.len(),"items":inventory.borrow().len()})
                                        );
                                    }
                                }
                                if batch.reloaded || !batch.rebind.is_empty() {
                                    folders.sync_rebinding(folder_paths(), &batch.rebind);
                                }
                                if !batch.icons.is_empty() {
                                    let paths: Vec<_> = batch.icons.into_iter().collect();
                                    for layer in &layers {
                                        layer.state.refresh_item_paths(
                                            layer.window.0,
                                            &paths,
                                            |path, size| layer.host.item_icon(path, size),
                                        );
                                    }
                                }
                            }
                            continue;
                        }
                        if completed {
                            continue;
                        }
                        if !settings_window.route_keys(&message) {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            }
        })();
        SetWindowLongPtrW(controller.0, GWLP_USERDATA, 0);
        drop(files);
        drop(folders);
        drop(layers);
        drop(explorer_background);
        recovery.restore()?;
        live
    }
}

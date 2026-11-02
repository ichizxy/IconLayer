use super::{
    animation_clock::{AnimationClock, FRAME_READY},
    desktop, instance,
    notification::UiNotification,
    ole, recovery, render, shell,
    tooltip::Tooltip,
    wide,
};
mod checks;
mod context_menu;
mod desktop_drop;
mod dock_hover;
pub(super) mod drag_drop;
mod folder_drag;
mod folders;
mod host;
mod icon_check;
mod icons;
mod input;
mod layering;
mod layout_drag;
mod menu;
mod preview_layout;
mod rename;
mod scroll_check;
mod scrolling;
pub(super) mod workspace;
use crate::{
    application::{
        AppResult,
        box_session::BoxSession,
        icon_cache::{IconCachePool, IconDemand},
        ports::ConfigRepository,
        shell_worker::{IconRequest, ShellEvent, ShellWorker},
    },
    domain::{catalog::ItemTarget, layout::Rect, organizer::Config},
    infrastructure::{config::JsonConfig, save_worker::ConfigSaver, watch::CatalogFeed},
    ui::{
        box_view::{BoxView, Hit, Marquee},
        scroll::SmoothScroll,
    },
};
use std::{
    cell::RefCell,
    collections::{BTreeSet, VecDeque},
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    rc::{Rc, Weak},
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

struct Drag {
    start: POINT,
    rect: Rect,
    edges: (bool, bool, bool, bool),
}
struct State {
    shown: bool,
    standalone: bool,
    renderer: render::Renderer,
    region_input: bool,
    identity: *const RefCell<State>,
    weak: Weak<RefCell<State>>,
    app: BoxSession,
    view: BoxView,
    front: HWND,
    back: HWND,
    controller: HWND,
    drag: Option<Drag>,
    scroll_motion: SmoothScroll,
    dock_motion: crate::ui::dock_motion::DockMotion,
    dock_pointer: Option<(i32, i32)>,
    scroll_tick: Option<std::time::Instant>,
    scroll_clock: Option<AnimationClock>,
    scroll_epoch: usize,
    error: Option<String>,
    host: HWND,
    taskbar_created: u32,
    recovery_attempt: u32,
    feed: Option<CatalogFeed>,
    config: Config,
    classify: bool,
    saver: Option<ConfigSaver>,
    shell: Option<Rc<ShellWorker>>,
    icon_generation: u64,
    icon_size: u32,
    pending_icons: BTreeSet<IconRequest>,
    failed_icons: BTreeSet<ItemTarget>,
    icon_order: VecDeque<ItemTarget>,
    icon_demand: IconDemand,
    tooltip: Option<Tooltip>,
    marquee: Option<Marquee>,
    shell_target: Option<UiNotification>,
    workspace: Option<workspace::Port>,
    owner: u64,
    group_id: u64,
    group_kind: Option<crate::domain::organizer::GroupKind>,
    drop_registration: Option<ole::Registration>,
    pending_item_drag: Option<drag_drop::PendingDrag>,
    free_move: Option<crate::ui::free_move::FreeMove>,
    free_source: Option<drag_drop::PendingDrag>,
    pending_folder: Option<folders::Press>,
    pending_rename: Option<(ItemTarget, bool)>,
    preview_identities: crate::application::workspace::SnapshotIdentityTracker,
    preview_undo: crate::application::history::UndoHistory,
    preview_redo: crate::application::history::UndoHistory,
}
pub struct PreviewOptions {
    pub desktop_grid: bool,
    pub roots: Vec<PathBuf>,
    pub title: String,
    pub classify: bool,
}
const CATALOG_READY: u32 = WM_APP + 2;
const SAVE_READY: u32 = WM_APP + 3;
const SHELL_READY: u32 = WM_APP + 4;
const BACKUP_READY: u32 = WM_APP + 6;
impl State {
    fn new(app: BoxSession, host: HWND, config: Config, classify: bool) -> Self {
        Self {
            shown: true,
            standalone: false,
            renderer: render::Renderer::default(),
            region_input: true,
            identity: null(),
            weak: Weak::new(),
            app,
            host,
            config,
            classify,
            view: BoxView { scale: 1.0 },
            front: null_mut(),
            back: null_mut(),
            controller: null_mut(),
            drag: None,
            scroll_motion: SmoothScroll::default(),
            dock_motion: Default::default(),
            dock_pointer: None,
            scroll_tick: None,
            scroll_clock: None,
            scroll_epoch: 0,
            error: None,
            taskbar_created: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
            recovery_attempt: 0,
            feed: None,
            saver: None,
            shell: None,
            icon_generation: 0,
            icon_size: 0,
            pending_icons: BTreeSet::new(),
            failed_icons: BTreeSet::new(),
            icon_order: VecDeque::new(),
            icon_demand: IconDemand::default(),
            tooltip: None,
            marquee: None,
            shell_target: None,
            workspace: None,
            owner: 0,
            group_id: 0,
            group_kind: None,
            drop_registration: None,
            pending_item_drag: None,
            free_move: None,
            free_source: None,
            pending_folder: None,
            pending_rename: None,
            preview_identities: Default::default(),
            preview_undo: Default::default(),
            preview_redo: Default::default(),
        }
    }
    fn owns_surface(&self, window: HWND) -> bool {
        // HWNDs may be recycled after Explorer destroys a parent. User-data is
        // cleared at WM_NCDESTROY; a new box has a different live Rc allocation.
        !window.is_null()
            && unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) == self.identity as isize }
    }
    fn front_style(&self) -> u32 {
        (if self.standalone {
            WS_EX_APPWINDOW
        } else {
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
        }) | if self.region_input {
            WS_EX_NOREDIRECTIONBITMAP
        } else {
            WS_EX_LAYERED
        }
    }
    fn invalidate_icons(&mut self) {
        self.icon_generation = self.icon_generation.wrapping_add(1);
        self.app.icons.clear();
        self.pending_icons.clear();
        self.failed_icons.clear();
        self.icon_order.clear();
        self.icon_demand.clear();
        if let Some(shell) = &self.shell {
            shell.discard_pending_icons(self.owner);
        }
    }
    fn cancel_free_move(&mut self) {
        self.free_move = None;
        self.free_source = None;
        crate::ui::free_move::FreeMove::cancel(&mut self.app);
    }
    fn has_gesture(&self) -> bool {
        self.drag.is_some()
            || self.free_move.is_some()
            || self.pending_item_drag.is_some()
            || self.pending_folder.is_some()
            || self.marquee.is_some()
    }
    fn cancel_gesture(&mut self) {
        self.cancel_free_move();
        self.pending_item_drag = None;
        self.pending_folder = None;
        self.marquee = None;
        self.app.selection_box = None;
        if let Some(drag) = self.drag.take() {
            self.app.layout.rect = drag.rect;
            self.update_display(false);
        }
        // Clear state before ReleaseCapture: its synchronous callback may be
        // unable to borrow this RefCell while the caller is still handling input.
        unsafe {
            if !self.front.is_null() && GetCapture() == self.front {
                ReleaseCapture();
            }
        }
    }
    fn destroy_surfaces(&mut self) {
        self.cancel_gesture();
        self.renderer = render::Renderer::default();
        self.stop_scroll();
        self.app.dock_hover = Default::default();
        self.drop_registration = None;
        self.tooltip = None;
        // Even stale handles are only destroyed if still owned by this state.
        unsafe {
            for window in [self.front, self.back] {
                if self.owns_surface(window) {
                    DestroyWindow(window);
                }
            }
        }
        self.front = null_mut();
        self.back = null_mut();
    }
    fn save_layout(&mut self) {
        let fallback = self.config.fallback;
        if let Some(group) = self.config.groups.iter_mut().find(|g| g.id == fallback) {
            group.layout = self.app.layout.clone();
        }
        self.config
            .presentation
            .insert(fallback, self.app.presentation.clone());
        self.config.preferences.filenames = self.app.filenames.clone();
        if let Some(saver) = &self.saver {
            saver.submit(self.config.clone());
        }
    }
    fn schedule_save(&self) {
        if let Some(port) = &self.workspace {
            port.send(workspace::Action::Layout(
                self.group_id,
                self.app.layout.clone(),
            ));
            return;
        }
        if self.saver.is_some() {
            // One-shot debounce; no disk work occurs in the window callback.
            unsafe {
                SetTimer(self.controller, 3, 400, None);
            }
        }
    }
    fn redraw(&mut self) {
        if !self.shown || self.front.is_null() || self.back.is_null() {
            return;
        }
        if !self.owns_surface(self.front) || !self.owns_surface(self.back) {
            unsafe {
                PostMessageW(self.controller, recovery::HOST_CHANGED, 0, 0);
            }
            return;
        }
        if self.app.capture_desktop_drop {
            if let Err(error) =
                crate::platform::windows::input_region::update(self.front, &self.app, &self.view)
            {
                self.error = Some(error.to_string());
            }
            return;
        }
        self.request_visible_icons();
        if let Err(error) = self.renderer.draw(
            self.back,
            self.front,
            &self.app,
            &self.view,
            self.region_input,
        ) {
            self.error = Some(error.to_string());
            // SAFETY: private controller belongs to this message loop.
            unsafe {
                PostMessageW(self.controller, WM_CLOSE, 0, 0);
            }
        }
    }

    fn set_shown(&mut self, shown: bool) {
        self.shown = shown;
        if !shown {
            self.cancel_gesture();
            self.renderer.release_surfaces();
            self.app.folder_drop_marker = None;
            self.icon_demand.clear();
            self.stop_scroll();
            self.app.dock_hover = Default::default();
            self.drag = None;
            self.pending_item_drag = None;
            self.pending_folder = None;
            self.marquee = None;
            self.app.selection_box = None;
            if let Some(tip) = &mut self.tooltip {
                tip.clear();
            }
            unsafe {
                if GetCapture() == self.front {
                    ReleaseCapture();
                }
            }
        } else {
            self.redraw();
        }
        unsafe {
            for surface in [self.back, self.front] {
                if self.owns_surface(surface) {
                    ShowWindow(surface, if shown { SW_SHOWNOACTIVATE } else { SW_HIDE });
                }
            }
        }
    }

    fn update_display(&mut self, recover_position: bool) {
        let monitors = desktop::monitors();
        if recover_position {
            self.app.layout.recover(&monitors);
        }
        let r = self.app.layout.rect;
        if let Some(monitor) = monitors.iter().find(|m| {
            m.bounds
                .contains(r.x.saturating_add(r.width / 2), r.y.saturating_add(20))
        }) {
            self.view.scale = monitor.dpi as f32 / 96.0;
            self.app.layout.monitor.clone_from(&monitor.name);
        }
        if self.app.desktop_preview && self.feed.is_some() {
            if !self.app.presentation.view.grid() {
                self.app.presentation.view = crate::domain::presentation::ViewMode::SmallIcons;
            }
            self.app
                .presentation
                .desktop
                .get_or_insert_with(Default::default);
            let columns = self.view.columns(&self.app) as i32;
            let cell = (
                self.app.presentation.view.icon_size() + 48,
                self.app.presentation.view.icon_size() + 52,
            );
            let targets: Vec<_> = self.app.items.iter().map(|i| i.target.clone()).collect();
            if let Some(desktop) = &mut self.app.presentation.desktop {
                if let Err(error) = desktop.reflow(&targets, columns, cell) {
                    self.error = Some(error);
                    if !self.controller.is_null() {
                        unsafe {
                            PostMessageW(self.controller, WM_CLOSE, 0, 0);
                        }
                    }
                    return;
                }
            }
        }
        if !self.app.layout.collapsed {
            self.app.set_scroll_position(
                self.app
                    .scroll_position()
                    .min(self.view.maximum_scroll(&self.app)),
            );
        }
    }
}

pub fn run(
    smoke: bool,
    native_check: bool,
    preview: Option<PreviewOptions>,
    config_path: Option<PathBuf>,
    region_input: bool,
    standalone: bool,
) -> AppResult<()> {
    let _ole = ole::Apartment::new()?;
    let parent = if standalone {
        null_mut()
    } else {
        desktop::find_host()
            .ok_or("未找到 Explorer 桌面宿主；未创建普通置顶窗口作为替代")?
            .parent
    };
    let displays = desktop::monitors();
    let repository = if preview.is_some() || config_path.is_some() {
        let path = config_path.unwrap_or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("RustDesktopOrganizer")
                .join("preview.json")
        });
        Some(JsonConfig::new(path))
    } else {
        None
    };
    let loaded = repository
        .as_ref()
        .map(|store| store.load())
        .transpose()?
        .flatten();
    let config = loaded.map_or_else(Config::default, |loaded| {
        if loaded.recovered_backup {
            eprintln!("主配置损坏，已从有效备份恢复布局");
        }
        loaded.config
    });
    let mut app = preview.as_ref().map_or_else(BoxSession::default, |p| {
        BoxSession::preview(p.title.clone())
    });
    if region_input && app.synthetic {
        app.title = "透明输入验证 · 测试项目".into();
    }
    app.layout = config
        .groups
        .iter()
        .find(|g| g.id == config.fallback)
        .map(|g| g.layout.clone())
        .unwrap_or_default();
    app.layout.recover(&displays);
    app.presentation = config
        .presentation
        .get(&config.fallback)
        .cloned()
        .unwrap_or_default();
    if preview.as_ref().is_some_and(|p| p.desktop_grid) {
        app.desktop_preview = true;
        app.presentation
            .desktop
            .get_or_insert_with(Default::default);
        app.presentation.dock = None;
        if !app.presentation.view.grid() {
            app.presentation.view = crate::domain::presentation::ViewMode::MediumIcons;
        }
        app.presentation.locked = false;
        app.layout.pass_blank = false;
        app.layout.opacity = 0;
        app.layout.collapsed = false;
    }
    app.filenames = config.preferences.filenames.clone();
    app.appearance = config.effective_appearance(config.fallback);
    if app.desktop_preview {
        app.appearance.title_visible = true;
    }
    let state = Rc::new(RefCell::new(State::new(
        app,
        parent,
        config,
        preview.as_ref().is_some_and(|p| p.classify),
    )));
    state.borrow_mut().update_display(true);
    let pointer = &*state as *const RefCell<State>;
    state.borrow_mut().identity = pointer;
    state.borrow_mut().weak = Rc::downgrade(&state);
    state.borrow_mut().region_input = region_input;
    state.borrow_mut().standalone = standalone;
    let bitmap_metrics;
    // SAFETY: all HWNDs and state live on this thread. Windows are destroyed before
    // state is dropped. Callbacks use try_borrow_mut to avoid reentrant Rust aliases.
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = wide(instance::CLASS);
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class_name.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let controller = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            wide(instance::CONTROLLER).as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            pointer.cast(),
        );
        if controller.is_null() {
            UnregisterClassW(class_name.as_ptr(), instance);
            return Err(std::io::Error::last_os_error().into());
        }
        state.borrow_mut().controller = controller;
        if let Some(preview) = preview {
            let destination = controller as usize;
            match CatalogFeed::start_with_catalog(
                preview.roots,
                super::catalog::WindowsCatalog,
                move || {
                    // Feed drop serializes callback invalidation before destruction;
                    // a slow scan may finish later but cannot post another message.
                    PostMessageW(destination as HWND, CATALOG_READY, 0, 0);
                },
            ) {
                Ok(feed) => state.borrow_mut().feed = Some(feed),
                Err(error) => {
                    DestroyWindow(controller);
                    UnregisterClassW(class_name.as_ptr(), instance);
                    return Err(error);
                }
            }
        }
        // Match the external desktop parent's DPI context at child creation time.
        let previous = if standalone {
            null_mut()
        } else {
            SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(parent))
        };
        let back = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            wide("Desktop Organizer visual").as_ptr(),
            if standalone { WS_POPUP } else { WS_CHILD },
            0,
            0,
            420,
            440,
            parent,
            null_mut(),
            instance,
            pointer.cast(),
        );
        let front = CreateWindowExW(
            state.borrow().front_style(),
            class_name.as_ptr(),
            wide(if standalone {
                "统一自绘 · M0 验证"
            } else {
                "桌面整理 · 原型"
            })
            .as_ptr(),
            if standalone { WS_POPUP } else { WS_CHILD },
            0,
            0,
            420,
            440,
            parent,
            null_mut(),
            instance,
            pointer.cast(),
        );
        if !previous.is_null() {
            SetThreadDpiAwarenessContext(previous);
        }
        if back.is_null() || front.is_null() {
            let error = std::io::Error::last_os_error();
            // Stop the posting worker while its target controller still exists.
            let feed = state.borrow_mut().feed.take();
            drop(feed);
            if !back.is_null() {
                DestroyWindow(back);
            }
            if !front.is_null() {
                DestroyWindow(front);
            }
            DestroyWindow(controller);
            UnregisterClassW(class_name.as_ptr(), instance);
            return Err(error.into());
        }
        {
            let mut data = state.borrow_mut();
            data.front = front;
            data.back = back;
            data.tooltip = match Tooltip::new(front) {
                Ok(tooltip) => Some(tooltip),
                Err(error) => {
                    eprintln!("完整名称提示初始化失败：{error}");
                    None
                }
            };
            data.redraw();
        }
        SetWindowPos(
            back,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let events = recovery::HostEvents::register(controller);
        if let Err(error) = &events {
            state.borrow_mut().error = Some(error.to_string());
            PostQuitMessage(0);
        }
        SetWindowPos(
            front,
            HWND_TOP,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if native_check {
            if let Err(error) = checks::run(&state).and_then(|()| scroll_check::run(&state)) {
                state.borrow_mut().error = Some(error.to_string());
                PostQuitMessage(0);
            }
        }
        if let Some(repository) = repository {
            let destination = controller as usize;
            match ConfigSaver::start(repository, move || {
                PostMessageW(destination as HWND, SAVE_READY, 0, 0);
            }) {
                Ok(saver) => {
                    let mut state = state.borrow_mut();
                    state.saver = Some(saver);
                    state.save_layout();
                }
                Err(error) => {
                    state.borrow_mut().error = Some(error.to_string());
                    PostQuitMessage(0);
                }
            }
        }
        if !state.borrow().app.synthetic {
            let target = UiNotification::new(controller, SHELL_READY);
            match ShellWorker::start(shell::WindowsShell::create, target.notifier()) {
                Ok(worker) => {
                    state.borrow_mut().shell = Some(Rc::new(worker));
                    state.borrow_mut().request_visible_icons();
                }
                Err(error) => {
                    state.borrow_mut().app.status = format!("Shell 服务启动失败：{error}");
                }
            }
            state.borrow_mut().shell_target = Some(target);
        }
        if smoke {
            SetTimer(controller, 1, 3000, None);
        }
        let mut message: MSG = zeroed();
        loop {
            let result = GetMessageW(&mut message, null_mut(), 0, 0);
            if result <= 0 {
                if result < 0 {
                    state.borrow_mut().error = Some(std::io::Error::last_os_error().to_string());
                }
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        bitmap_metrics = state.borrow().renderer.bitmap_metrics();
        drop(events);
        let shell_target = state.borrow_mut().shell_target.take();
        drop(shell_target);
        let tooltip = state.borrow_mut().tooltip.take();
        drop(tooltip);
        let shell = state.borrow_mut().shell.take();
        drop(shell);
        let feed = state.borrow_mut().feed.take();
        drop(feed);
        state.borrow_mut().save_layout();
        let saver = state.borrow_mut().saver.take();
        if let Some(saver) = saver {
            if let Err(error) = saver.finish() {
                state.borrow_mut().error = Some(error.to_string());
            }
        }
        state.borrow_mut().destroy_surfaces();
        if IsWindow(controller) != 0 {
            DestroyWindow(controller);
        }
        UnregisterClassW(class_name.as_ptr(), instance);
    }
    if smoke && !native_check {
        let state = state.borrow();
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"synthetic": state.app.synthetic, "item_count": state.app.items.len(), "system_icons": state.app.icons.len(), "status": state.app.status, "desktop_grid_preview": state.app.desktop_preview, "desktop_positions": state.app.presentation.desktop.as_ref().map(|d| d.positions.len()), "d2d_bitmap_cache_before_teardown":bitmap_metrics})
            )?
        );
    }
    if let Some(error) = state.borrow_mut().error.take() {
        return Err(error.into());
    }
    Ok(())
}

unsafe extern "system" fn window_proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: pointer originates at CreateWindowExW and lives until all windows die.
    unsafe {
        if message == WM_NCCREATE {
            let creation = &*(l as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, creation.lpCreateParams as isize);
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            return DefWindowProcW(window, message, w, l);
        }
        if message == WM_DESTROY {
            ole::window_destroying(windows::Win32::Foundation::HWND(window));
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const RefCell<State>;
        if pointer.is_null() {
            return DefWindowProcW(window, message, w, l);
        }
        // A nested menu can remove its box. Keep its state alive until this
        // callback returns, even after WM_NCDESTROY clears the native pointer.
        Rc::increment_strong_count(pointer);
        let lifetime = Rc::from_raw(pointer);
        let Ok(mut state) = lifetime.try_borrow_mut() else {
            return DefWindowProcW(window, message, w, l);
        };
        if message == WM_CLOSE {
            state.cancel_gesture();
            PostQuitMessage(0);
            return 0;
        }
        if message == WM_SETTINGCHANGE || message == WM_THEMECHANGED {
            state.renderer.settings_changed();
            state.redraw();
            return 0;
        }
        if window == state.controller {
            if message == state.taskbar_created
                || message == recovery::HOST_CHANGED
                || message == WM_POWERBROADCAST
            {
                state.recovery_attempt = 0;
                SetTimer(window, 2, 250, None);
                return 0;
            }
            match message {
                recovery::FOREGROUND_CHANGED => {
                    if let Some(tooltip) = &mut state.tooltip {
                        tooltip.clear();
                    }
                    return 0;
                }
                SHELL_READY => {
                    state.apply_shell_events();
                    return 0;
                }
                SAVE_READY => {
                    if let Some(Err(error)) = state.saver.as_ref().and_then(|s| s.take_outcome()) {
                        state.app.status = format!("保存失败：{error}");
                        state.redraw();
                    }
                    return 0;
                }
                CATALOG_READY => {
                    let update = state.take_preview_update();
                    if let Some(update) = update {
                        if state.marquee.take().is_some() {
                            state.app.selection_box = None;
                            ReleaseCapture();
                        }
                        if let Some(tooltip) = &mut state.tooltip {
                            tooltip.clear();
                        }
                        state.invalidate_icons();
                        state.apply_preview_snapshots(update.snapshots);
                        if !update.watch_errors.is_empty() {
                            state.app.status.push_str(" · 监听异常，请右键刷新");
                        }
                        state.update_display(false);
                        state.redraw();
                    }
                    return 0;
                }
                WM_TIMER if w == 1 => {
                    KillTimer(window, w);
                    PostQuitMessage(0);
                    return 0;
                }
                WM_TIMER if w == 2 => {
                    KillTimer(window, 2);
                    drop(state);
                    host::recover(&*pointer);
                    return 0;
                }
                WM_TIMER if w == 3 => {
                    KillTimer(window, 3);
                    state.save_layout();
                    return 0;
                }
                WM_DISPLAYCHANGE => {
                    state.update_display(true);
                    state.schedule_save();
                    state.redraw();
                    return 0;
                }
                _ => {}
            }
        }
        if window != state.front {
            return DefWindowProcW(window, message, w, l);
        }
        drop(state);
        input::handle(window, message, w, l, &*pointer)
    }
}

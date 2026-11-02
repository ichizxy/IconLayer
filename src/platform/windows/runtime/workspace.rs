use super::*;
use crate::platform::windows::{
    hotkey::Hotkey,
    tray::{self, Tray},
};
use crate::{
    application::{desktop_session::DesktopSession, workspace::Workspace},
    domain::{
        layout::BoxLayout,
        organizer::{GroupId, GroupKind},
    },
};
use std::collections::BTreeMap;
mod appearance;
mod backup_workflow;
mod blank_desktop;
mod checks;
mod commands;
mod controller;
mod dock;
mod drop_session;
mod file_sync;
mod folders;
pub(super) mod history;
mod takeover;
use controller::controller_proc;
mod images;
mod layers;
mod lifecycle;
mod port;
mod settings;

pub(super) const CLASS: &str = "DesktopOrganizer.Workspace.Controller.v1";
const ACTION_READY: u32 = WM_APP + 5;

#[derive(Clone)]
pub(super) struct Port {
    queue: Rc<RefCell<VecDeque<Action>>>,
    targets: Rc<RefCell<Vec<(GroupId, String)>>>,
    controller: HWND,
    manager: Weak<RefCell<Manager>>,
    drag_source: Rc<RefCell<Option<DragSource>>>,
    catalog_ready: Option<Rc<dyn Fn()>>,
    pub(super) native_regions: crate::platform::windows::native_desktop::regions::Reader,
}
pub(super) struct Selection {
    pub targets: Vec<ItemTarget>,
    pub classification_only: bool,
}
enum DragSource {
    Items {
        group: Option<GroupId>,
        targets: Vec<ItemTarget>,
    },
    Folder {
        ticket: crate::application::folder_drag::FolderTicket,
        committed: bool,
        object: windows::Win32::System::Com::IDataObject,
    },
}

pub(super) enum Action {
    NewFolder(GroupId),
    OpenFolder(GroupId),
    CloseFolder(GroupId),
    ReparentFolder(GroupId, Option<GroupId>, Option<GroupId>),
    SetFoldersHidden(GroupId, Vec<GroupId>, bool),
    EditAppearance(GroupId),
    ConfigureDock(GroupId, Option<crate::domain::dock::DockOptions>),
    EditDock(GroupId),
    NewDock,
    BackupSave,
    BackupLoad,
    BackupConfirm(Box<Config>, PathBuf),
    BackupRestore {
        incoming: Box<Config>,
        expected: Box<Config>,
        safety_backup: PathBuf,
    },
    CleanMissing,
    Layer(GroupId, crate::domain::layers::LayerChange),
    ResetLayers,
    Display(GroupId, crate::application::workspace::DisplayEdit),
    ResetDisplay(GroupId),
    Filenames(crate::domain::presentation::FilenameVisibility),
    Undo,
    Layout(GroupId, BoxLayout),
    NewClassification,
    NewDirectory,
    EditRules,
    Settings,
    AnimationFps(crate::domain::preferences::FrameRate),
    ToggleBoxes,
    ToggleEnabled,
    Exit,
    Rename(GroupId),
    Remove(GroupId),
    Assign(Vec<ItemTarget>, GroupId),
    RemoveMappings(GroupId, Vec<ItemTarget>),
    Refresh,
}

struct Manager {
    diagnostic_fixture: Option<checks::fixture::Fixture>,
    folder_tracker: crate::application::folder_drag::FolderDragTracker,
    folder_open: BTreeSet<GroupId>,
    blank: Option<crate::platform::windows::blank_input::Feature>,
    history: crate::application::history::UndoHistory,
    pending_selection: Option<crate::application::history::SelectionSnapshot>,
    deferred_selection: crate::application::history::SelectionSnapshot,
    desktop_session: DesktopSession,
    requested_enabled: bool,
    requested_shown: bool,
    catalog_ready: bool,
    include_shell: bool,
    shell_ready: bool,
    native_layout_ready: bool,
    native_layout: Option<Vec<crate::domain::desktop_surface::NativeDesktopPosition>>,
    shell_catalog_error: Option<String>,
    shell_changes: Option<crate::platform::windows::shell_changes::ShellChanges>,
    shell_refresh_pending: bool,
    tray: Option<Tray>,
    hotkey: Option<Hotkey>,
    startup: Option<Box<dyn crate::application::ports::StartupRegistration>>,
    model: Workspace,
    boxes: BTreeMap<GroupId, Rc<RefCell<State>>>,
    icon_cache: IconCachePool,
    controller: HWND,
    port: Port,
    next_owner: u64,
    feed: Option<CatalogFeed>,
    deferred_catalog: Option<crate::infrastructure::watch::CatalogUpdate>,
    saver: Option<ConfigSaver>,
    shell: Option<Rc<ShellWorker>>,
    targets: Vec<UiNotification>,
    taskbar_created: u32,
    recovery_attempt: u32,
    error: Option<String>,
    dialog_active: bool,
    backup: Option<crate::application::backup_worker::BackupWorker>,
    backup_directory: PathBuf,
    themes: crate::application::themes::ThemeExchange,
    images: crate::application::images::ImageLibrary,
    image_cache: crate::application::image_cache::ImageCache,
    image_target: Option<UiNotification>,
}
impl Manager {
    fn boxes_visible(&self) -> bool {
        self.desktop_session.boxes_visible() && !self.blank.as_ref().is_some_and(|b| b.hidden())
    }
    fn update_visibility(&mut self) {
        let enabled = self.include_shell
            && self.desktop_session.enabled()
            && self.model.config().preferences.double_click_desktop;
        if let Some(blank) = &mut self.blank {
            if !enabled {
                if let Err(error) = blank.disable() {
                    eprintln!("{error}");
                }
            }
            if let Err(error) = blank.observe(enabled, self.controller) {
                eprintln!("{error}");
            }
        }
        let shown = self.boxes_visible();
        for cell in self.boxes.values() {
            let mut state = cell.borrow_mut();
            let visible = if state.app.desktop_surface {
                self.desktop_session.enabled()
            } else {
                shown
            };
            // Sync already paints visible state. Repeating ShowWindow/redraw on
            // unchanged visibility needlessly composes full desktop frames.
            if !visible || !state.shown {
                state.set_shown(visible);
            }
        }
        if let Err(error) = self.restack() {
            self.report(&error.to_string());
        }
    }
    fn set_enabled(&mut self, enabled: bool) -> AppResult<()> {
        if self.requested_enabled != enabled {
            self.requested_shown = enabled;
        }
        self.requested_enabled = enabled;
        let result =
            if enabled && self.catalog_ready && self.shell_ready && self.native_layout_ready {
                if !self.desktop_session.enabled()
                    && !self
                        .saver
                        .as_ref()
                        .is_some_and(|s| s.is_saved(self.model.config()))
                {
                    self.save();
                    Ok(())
                } else if self.desktop_session.enabled() {
                    self.desktop_session.enable()
                } else {
                    self.prepare_takeover()
                        .and_then(|()| self.desktop_session.enable())
                }
            } else if !enabled {
                self.desktop_session.disable()
            } else {
                Ok(())
            };
        if result.is_err() && enabled {
            self.requested_enabled = false;
            self.requested_shown = false;
            let _ = self.desktop_session.disable();
        }
        self.desktop_session.set_boxes_visible(self.requested_shown);
        self.update_visibility();
        result
    }
    fn set_boxes_visible(&mut self, shown: bool) {
        if shown {
            if let Some(blank) = &mut self.blank {
                if let Err(error) = blank.show() {
                    eprintln!("{error}");
                }
            }
        }
        self.requested_shown = self.requested_enabled && shown;
        self.desktop_session.set_boxes_visible(self.requested_shown);
        self.update_visibility();
    }
    fn toggle_boxes(&mut self) {
        if self.requested_enabled {
            let restore = self
                .blank
                .as_ref()
                .is_some_and(|b| b.phase() != crate::application::desktop_toggle::Phase::Visible);
            self.set_boxes_visible(restore || !self.requested_shown);
        }
    }
    fn capture_layouts(&mut self) -> Result<(), String> {
        let monitors = desktop::monitors();
        for (id, cell) in &self.boxes {
            if cell.borrow().app.desktop_surface {
                continue;
            }
            self.model
                .update_layout(*id, cell.borrow().app.layout.clone(), &monitors)?;
        }
        Ok(())
    }
    fn save(&mut self) {
        if let Err(error) = self.capture_layouts() {
            self.report(&error);
            return;
        }
        if let Some(saver) = &self.saver {
            saver.submit(self.model.config().clone());
        }
    }
    fn report(&self, error: &str) {
        eprintln!("{error}");
        for cell in self.boxes.values() {
            let mut state = cell.borrow_mut();
            state.app.status = error.to_owned();
            state.redraw();
        }
    }
    fn sync_boxes(&mut self, invalidate: bool) -> AppResult<()> {
        let result = self.sync_boxes_inner(invalidate);
        if result.is_err() && self.include_shell {
            let _ = self.desktop_session.disable();
            self.update_visibility();
        }
        result
    }
    fn sync_boxes_inner(&mut self, invalidate: bool) -> AppResult<()> {
        self.folder_tracker.observe(self.model.config())?;
        self.folder_open.retain(|id| {
            self.model.config().folder_parent(*id).is_some()
                && self.model.config().folder_path_visible(*id)
        });
        let monitors = desktop::monitors();
        let surfaces_changed = if self.include_shell {
            self.model.prepare_desktop_surfaces(&monitors)?
        } else {
            false
        };
        let native_reference_changes = self.model.reconcile_native_references(&monitors)?;
        self.model.layout_docks(&monitors)?;
        let mut desktop_layout_changed = false;
        if self.native_layout_ready && self.shell_ready && self.model.desktop_sources_ready() {
            desktop_layout_changed = if let Some(positions) = &self.native_layout {
                self.model.migrate_desktop_layout(positions, &monitors)?
            } else {
                self.model.layout_desktops(&monitors)?
            };
            self.native_layout = None;
        }
        // Preserve local keyboard access when undo/removal destroys the focused
        // box. Never acquire focus if it belonged to another application/window.
        let focus = unsafe { GetFocus() };
        let had_focus = self.boxes.values().any(|c| c.borrow().front == focus);
        let ids: BTreeSet<_> = self
            .model
            .config()
            .groups
            .iter()
            .filter(|g| self.folder_window(g.id))
            .map(|g| g.id)
            .collect();
        let removed: Vec<_> = self
            .boxes
            .keys()
            .filter(|id| !ids.contains(id))
            .copied()
            .collect();
        for id in removed {
            if let Some(cell) = self.boxes.remove(&id) {
                lifecycle::destroy_box(&cell);
            }
        }
        *self.port.targets.borrow_mut() = self
            .model
            .config()
            .groups
            .iter()
            .filter(|g| matches!(g.kind, GroupKind::Classification))
            .filter(|g| {
                self.model
                    .config()
                    .presentation
                    .get(&g.id)
                    .is_none_or(|p| p.desktop.is_none())
            })
            .map(|g| (g.id, self.model.config().folder_label(g.id)))
            .collect();
        let host = desktop::find_host().ok_or("桌面宿主暂不可用")?;
        for projection in self.model.project() {
            if !ids.contains(&projection.group.id) {
                continue;
            }
            let id = projection.group.id;
            if !self.boxes.contains_key(&id) {
                let mut app = BoxSession::preview(projection.group.name.clone());
                app.icons = self.icon_cache.session();
                app.layout = projection.group.layout.clone();
                app.apply_projection(projection.clone());
                let mut state = State::new(app, host.parent, Config::default(), false);
                // Share M0's alpha-composited input surface. An unredirected
                // child can exclude Explorer sibling painting in its region.
                state.region_input = false;
                state.shown = if state.app.desktop_surface {
                    self.desktop_session.enabled()
                } else {
                    self.boxes_visible()
                };
                state.controller = self.controller;
                state.workspace = Some(self.port.clone());
                state.owner = self.next_owner;
                self.next_owner = self.next_owner.checked_add(1).ok_or("窗口标识已耗尽")?;
                state.group_id = id;
                state.group_kind = Some(projection.group.kind.clone());
                state.shell = self.shell.clone();
                let cell = Rc::new(RefCell::new(state));
                cell.borrow_mut().identity = Rc::as_ptr(&cell);
                cell.borrow_mut().weak = Rc::downgrade(&cell);
                host::recover(&cell);
                let error = cell.borrow().error.clone();
                if let Some(error) = error {
                    lifecycle::destroy_box(&cell);
                    return Err(error.into());
                }
                self.boxes.insert(id, cell);
            }
            let cell = &self.boxes[&id];
            let mut state = cell.borrow_mut();
            state.set_animation_fps(self.model.config().preferences.animation_fps);
            if let Some(tip) = &mut state.tooltip {
                tip.clear();
            }
            if invalidate {
                state.invalidate_icons();
            }
            state.stop_scroll();
            if state.marquee.take().is_some() {
                state.app.selection_box = None;
                unsafe {
                    ReleaseCapture();
                }
            }
            if (state.app.desktop_surface
                || state.app.presentation.dock.is_some()
                || projection.presentation.dock.is_some())
                && state.drag.is_none()
            {
                state.app.layout = projection.group.layout.clone();
                state.app.layout.recover(&desktop::monitors());
            }
            state.app.apply_projection(projection);
            if state.app.folder_parent.is_some() {
                state.app.title = self.model.config().folder_label(id);
            }
            state.update_display(false);
            state.redraw();
        }
        self.sync_images()?;
        self.restore_deferred_selection();
        if surfaces_changed || native_reference_changes.changed() || desktop_layout_changed {
            self.save();
        }
        self.restack()?;
        if had_focus && !self.boxes.values().any(|c| c.borrow().front == focus) {
            let next = self.boxes.values().find_map(|cell| {
                let state = cell.borrow();
                state.shown.then_some(state.front)
            });
            if let Some(next) = next {
                unsafe { SetFocus(next) };
            }
        }
        Ok(())
    }
    fn apply_shell_events(&mut self) {
        let events = self.shell.as_ref().map(|s| s.drain()).unwrap_or_default();
        let mut dirty = BTreeSet::new();
        for event in events {
            match &event {
                ShellEvent::Renamed { result, .. } => match result {
                    Ok(_) => {
                        if let Some(feed) = &self.feed {
                            feed.refresh();
                        }
                    }
                    Err(error) => self.report(&format!("重命名失败：{error}")),
                },
                ShellEvent::DesktopPositioned(Err(error)) => {
                    self.report(&format!("已解除盒内归属，Windows 桌面定位未完成：{error}"))
                }
                ShellEvent::DesktopLayout(result) => {
                    self.native_layout_ready = true;
                    match result {
                        Ok(positions) => self.native_layout = Some(positions.clone()),
                        Err(error) => self.report(&format!(
                            "原生布局读取失败，使用已保存坐标或默认网格：{error}"
                        )),
                    }
                    if let Err(error) = self.sync_boxes(false) {
                        self.report(&error.to_string());
                    } else if self.requested_enabled {
                        if let Err(error) = self.set_enabled(true) {
                            self.report(&error.to_string());
                        }
                    }
                }
                ShellEvent::DesktopItems(result) => match result {
                    Ok(items) => {
                        self.model.refresh_shell(items.clone());
                        self.shell_catalog_error = None;
                        self.shell_ready = true;
                        if let Err(error) = self.sync_boxes(true) {
                            self.shell_ready = false;
                            self.report(&error.to_string());
                        }
                        if self.requested_enabled && self.shell_ready {
                            if let Err(error) = self.set_enabled(true) {
                                self.report(&error.to_string());
                            }
                        }
                    }
                    Err(error) => {
                        self.shell_ready = false;
                        self.shell_catalog_error =
                            Some(format!("系统项目读取失败，已保留系统图标：{error}"));
                        if let Err(error) = self.desktop_session.disable() {
                            self.report(&error.to_string());
                        }
                        self.update_visibility();
                        self.report(self.shell_catalog_error.as_deref().unwrap());
                    }
                },
                ShellEvent::Icon { request, .. } => {
                    if let Some((id, cell)) = self
                        .boxes
                        .iter()
                        .find(|(_, c)| c.borrow().owner == request.owner)
                    {
                        cell.borrow_mut().apply_shell_event(event);
                        dirty.insert(*id);
                    }
                }
                ShellEvent::Opened {
                    target,
                    result: Err(error),
                } => {
                    for (id, cell) in &self.boxes {
                        let mut state = cell.borrow_mut();
                        if state.app.items.iter().any(|i| &i.target == target) {
                            state.app.status = format!("打开失败：{error}");
                            dirty.insert(*id);
                        }
                    }
                }
                ShellEvent::Failed(error) => {
                    if self.include_shell {
                        self.shell_ready = false;
                        let _ = self.desktop_session.disable();
                        self.update_visibility();
                    }
                    for cell in self.boxes.values() {
                        cell.borrow_mut().shell = None;
                    }
                    self.shell = None;
                    self.report(&format!("Shell 服务不可用：{error}"));
                }
                _ => {}
            }
        }
        for (id, cell) in &self.boxes {
            let mut state = cell.borrow_mut();
            // A full bounded queue may have delayed another box's requests.
            if dirty.contains(id) {
                state.redraw();
            } else {
                state.request_visible_icons();
            }
        }
    }
    fn recover(&mut self) {
        // Rebuild hidden surfaces and pass the same saved-config gate as startup.
        // Never keep takeover committed while the host is absent or changing.
        if let Err(error) = self.desktop_session.suspend() {
            self.report(&error.to_string());
        }
        self.update_visibility();
        if let Some(blank) = &mut self.blank {
            if let Err(error) = blank.host_changed() {
                eprintln!("{error}");
            }
        }
        if desktop::find_host().is_none() {
            self.recovery_attempt += 1;
            if self.recovery_attempt <= 8 {
                unsafe {
                    SetTimer(self.controller, 2, self.recovery_attempt * 500, None);
                }
            }
            return;
        }
        for cell in self.boxes.values() {
            host::recover(cell);
        }
        if let Err(error) = self
            .sync_boxes(false)
            .and_then(|()| self.prepare_takeover())
        {
            let _ = self.desktop_session.disable();
            self.update_visibility();
            self.report(&error.to_string());
            return;
        }
        self.save();
        if self.requested_enabled {
            if let Err(error) = self.set_enabled(true) {
                self.report(&error.to_string());
            }
        }
        self.update_visibility();
        self.refresh_shell();
    }
    fn refresh_shell(&self) {
        if self.include_shell {
            if let Some(shell) = &self.shell {
                shell.refresh_desktop();
            }
        }
    }
}

pub(in crate::platform::windows) fn run(
    roots: Vec<PathBuf>,
    smoke: bool,
    native_check: bool,
    config_path: Option<PathBuf>,
    manage_icons: bool,
) -> AppResult<()> {
    lifecycle::run(roots, smoke, native_check, config_path, manage_icons)
}

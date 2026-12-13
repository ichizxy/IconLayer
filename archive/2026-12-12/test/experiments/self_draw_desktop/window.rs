//! Win32 message/capture adapter; gesture semantics stay in input.rs.
use crate::{
    Result,
    desktop::{Area, Background, Profile, Raster},
    fixture::report_path,
    host::{Entry, Host, Ids},
    input::{
        Action, ContextTarget, Event, Input, Item, Key, Layout, Modifiers, Placement, Point, Rect,
    },
    render::{DropBadge, Render, Scene, Text, Visual},
    shell::{self, FolderDrag},
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::*,
        System::Ole::*,
        UI::WindowsAndMessaging::*,
    },
    core::{PCWSTR, w},
};
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse as keys,
};

#[path = "window/appearance.rs"]
mod appearance;
#[path = "window/application.rs"]
mod application;
#[path = "window/dock.rs"]
pub(crate) mod dock;
#[path = "window/organization.rs"]
pub(crate) mod organization;
#[path = "window/organizer_ipc.rs"]
pub(crate) mod organizer_ipc;
#[cfg(test)]
#[path = "window/placement_startup_tests.rs"]
mod placement_startup_tests;
#[path = "window/loose.rs"]
mod loose;
#[path = "window/transfer.rs"]
mod transfer;
#[path = "window/visibility.rs"]
mod visibility;
use organization::{Geometry, Workspace};
use organizer::{Home, Organizer};
#[path = "window/attached.rs"]
mod attached;
#[cfg(test)]
#[path = "window/drag_replay.rs"]
mod drag_replay;
#[path = "window/folder_icons.rs"]
mod folder_icons;
#[cfg(test)]
#[path = "window/folder_refresh_check.rs"]
mod folder_refresh_check;
#[cfg(test)]
#[path = "window/live_open_check.rs"]
mod live_open_check;
#[cfg(test)]
#[path = "window/real_replay.rs"]
mod real_replay;
#[path = "window/settings.rs"]
mod settings;
#[path = "window/tray.rs"]
mod tray;
pub(crate) use attached::{run_live, status};

struct Window {
    host: Rc<dyn Host>,
    model: RefCell<Model>,
    busy: Cell<bool>,
    inspect: Option<PathBuf>,
    folder_icons: RefCell<Option<folder_icons::FolderIcons>>,
    transfer: RefCell<Option<shell::drag_drop::Registration>>,
    target_cache: RefCell<Option<transfer::CachedTarget>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct OleHover {
    point: Point,
    effect: DROPEFFECT,
    physical: bool,
}

const LABEL_EDIT_TIMER: usize = 907;

#[path = "window/cross_screen.rs"]
pub(crate) mod cross_screen;

struct Model {
    screens: Option<Rc<cross_screen::Screens>>,
    visiting: Vec<cross_screen::Ghost>,
    keyboard_on_container: bool,
    search: loose::NameSearch,
    editing_label: Option<usize>,
    pending_label_edit: Option<(usize, organizer::ItemId, PathBuf)>,
    live: bool,
    visibility: Option<Rc<visibility::Session>>,
    blank: visibility::Clicks,
    organizer: Option<Workspace>,
    artwork: appearance::Cache,
    external_cache: BTreeMap<organizer::ItemId, Entry>,
    ole_feedback: Option<OleHover>,
    native_image: Option<organization::NativeDragImage>,
    ole_placement: Option<organization::PlacementPreview>,
    outbound_drag: Option<Rc<transfer::LocalDrag>>,
    outbound_press: BTreeMap<usize, shell::drag_drop::PressWitness>,
    page_drag: Option<organization::DragGrip>,
    reference_ids: RefCell<BTreeMap<(organizer::BoxId, organizer::ItemId), usize>>,
    tray_placement: Option<Rc<Cell<organizer::DesktopPlacementMode>>>,
    geometry: Geometry,
    dock: dock::Controller,
    organizer_press: Option<organization::Press>,
    organizer_aim: Option<Rect>,
    open_dispatches: u64,
    area: Area,
    profile: Profile,
    background: Background,
    entries: Vec<Entry>,
    visuals: Vec<Visual>,
    hits: Vec<Item>,
    label_mask: Option<(Option<usize>, BTreeSet<usize>)>,
    ids: Ids,
    positions: BTreeMap<usize, Point>,
    reordered: BTreeSet<usize>,
    text: Text,
    render: Render,
    input: Input,
    pointer: Option<Point>,
    hover: Option<usize>,
    modifiers: Modifiers,
    drag: Option<(usize, FolderDrag)>,
    effect: DROPEFFECT,
    last: Value,
}

struct Projection {
    geometry: Geometry,
    positions: BTreeMap<usize, Point>,
    visuals: Vec<Visual>,
}

struct PreparedReload {
    ids: Ids,
    entries: Vec<Entry>,
    organizer: Option<Organizer>,
    projection: Projection,
}

impl Model {
    #[cfg(test)]
    fn new(host: &dyn Host, area: Area, dpi: u32) -> Result<Self> {
        Self::with_organizer(host, area, dpi, None)
    }

    fn with_organizer(
        host: &dyn Host,
        area: Area,
        dpi: u32,
        store: Option<Option<PathBuf>>,
    ) -> Result<Self> {
        let profile = host
            .profile(area, dpi)
            .map_err(|error| format!("读取桌面几何：{error}"))?;
        let mut organizer = store
            .map(|store| Workspace::load(&[], store, host.native_placement()))
            .transpose()?;
        let mut ids = Ids::default();
        if let Some(workspace) = &organizer {
            ids.restore_origins(workspace.model.layout());
        }
        let mut entries = host
            .entries(profile.icon, &mut ids)
            .map_err(|error| format!("读取桌面项目：{error}"))?;
        let external_cache = if let Some(workspace) = &organizer {
            let resolved = transfer::restore(
                host,
                workspace.model.layout().external(),
                profile.icon,
                &mut ids,
            );
            entries = transfer::combined(entries, &resolved, workspace.model.layout().external());
            host.install_external(&entries);
            resolved
        } else {
            BTreeMap::new()
        };
        let background = host
            .background(area)
            .map_err(|error| format!("读取桌面背景：{error}"))?;
        let text = Text::new(&profile).map_err(|error| format!("读取图标字体：{error}"))?;
        if let Some(workspace) = &mut organizer {
            workspace
                .model
                .update_catalog(organization::catalogue(&entries))?;
        }
        let mut state = Self {
            pending_label_edit: None,
            screens: None,
            visiting: Vec::new(),
            keyboard_on_container: false,
            search: Default::default(),
            editing_label: None,
            organizer,
            visibility: None,
            blank: visibility::Clicks::default(),
            artwork: appearance::Cache::default(),
            external_cache,
            ole_feedback: None,
            native_image: None,
            ole_placement: None,
            outbound_drag: None,
            outbound_press: BTreeMap::new(),
            page_drag: None,
            reference_ids: RefCell::default(),
            tray_placement: None,
            geometry: Geometry::default(),
            dock: dock::Controller::default(),
            organizer_press: None,
            organizer_aim: None,
            open_dispatches: 0,
            live: host.is_live(),
            area,
            profile,
            background,
            entries,
            visuals: Vec::new(),
            hits: Vec::new(),
            label_mask: None,
            ids,
            positions: BTreeMap::new(),
            reordered: BTreeSet::new(),
            text,
            render: Render::new()?,
            input: Input::default(),
            pointer: None,
            hover: None,
            modifiers: Modifiers::default(),
            drag: None,
            effect: DROPEFFECT_NONE,
            last: json!({"kind":"ready"}),
        };
        state.layout()?;
        Ok(state)
    }
    fn tracking(&self) -> bool {
        self.input.tracking()
            || self.organizer_press.is_some()
            || self.dock.tracking()
            || self.blank.tracking()
            || self.outbound_drag.is_some()
    }

    fn box_gesture_tracking(&self) -> bool {
        matches!(
            self.organizer_press,
            Some(organization::Press::Shape { .. })
        ) || self.input.box_marquee()
    }

    fn client_cursor(&self, point: Point) -> PCWSTR {
        use organization::Press;
        if !self.content_visible() {
            return IDC_ARROW;
        }
        if let Some(Press::Shape { resize, .. }) = self.organizer_press {
            return if resize { IDC_SIZENWSE } else { IDC_SIZEALL };
        }
        if self.input.tracking() {
            return IDC_ARROW;
        }
        if self.dock_furniture_at(point) {
            return IDC_HAND;
        }
        if let Some(panel) = self.geometry.panel_at(point) {
            if panel.resize.contains(point) {
                return IDC_SIZENWSE;
            }
            if panel.header.contains(point) && !panel.menu.contains(point) {
                return IDC_SIZEALL;
            }
        }
        IDC_ARROW
    }

    fn layout(&mut self) -> Result<()> {
        let projection = self.project(&self.entries, self.organizer.as_ref().map(|o| &o.model))?;
        self.install(projection);
        Ok(())
    }
    fn project(&self, entries: &[Entry], organizer: Option<&Organizer>) -> Result<Projection> {
        self.project_on_pages(entries, organizer, &self.dock.box_pages)
    }
    fn project_on_pages(
        &self,
        entries: &[Entry],
        organizer: Option<&Organizer>,
        box_pages: &BTreeMap<organizer::BoxId, usize>,
    ) -> Result<Projection> {
        let slots: Vec<_> = organization::grid_slots(&self.profile).collect();
        let base_entries: Vec<_> = entries
            .iter()
            .filter(|entry| {
                entry.external.is_none()
                    || !organizer
                        .is_some_and(|model| model.layout().is_reference_only(&entry.identity))
            })
            .collect();
        let positions = if self.live {
            self.native_cells(&base_entries, &slots)?
        } else {
            if slots.is_empty() && !base_entries.is_empty() {
                return Err("工作区没有可用的图标位置".into());
            }
            let mut occupied = BTreeSet::new();
            let mut positions: BTreeMap<_, _> = self
                .positions
                .iter()
                .filter_map(|(&id, &cell)| {
                    (base_entries.iter().any(|entry| entry.id == id)
                        && slots.contains(&cell)
                        && occupied.insert(cell))
                    .then_some((id, cell))
                })
                .collect();
            let mut free = slots.iter().filter(|cell| !occupied.contains(cell));
            for entry in base_entries {
                if let std::collections::btree_map::Entry::Vacant(position) =
                    positions.entry(entry.id)
                {
                    let Some(&cell) = free.next() else { break };
                    position.insert(cell);
                }
            }
            positions
        };
        let base = positions;
        let (mut geometry, positions) = if let Some(organizer) = organizer {
            Geometry::arrange(
                &self.profile,
                &self.text,
                entries,
                &organizer.snapshot(),
                organization::BaseGrid {
                    positions: &base,
                    native_anchors: entries
                        .iter()
                        .filter_map(|entry| Some((entry.id, self.native_anchor(entry)?)))
                        .collect(),
                    slots: &slots,
                },
                &self.visuals,
                box_pages,
            )?
        } else {
            (Geometry::default(), base.clone())
        };
        geometry.bind_references(&mut self.reference_ids.borrow_mut());
        let visuals = entries
            .iter()
            .filter_map(|entry| positions.get(&entry.id).map(|&cell| (entry, cell)))
            .map(|(entry, cell)| {
                Visual::new(
                    entry.id,
                    &entry.name,
                    entry.folder,
                    cell,
                    &self.profile,
                    &self.text,
                )
                .map_err(|error| {
                    if self.live {
                        error
                    } else {
                        format!("排布 {}：{error}", entry.name).into()
                    }
                })
            })
            .collect::<Result<_>>()?;
        Ok(Projection {
            positions: base,
            visuals,
            geometry,
        })
    }
    fn native_anchor(&self, entry: &Entry) -> Option<Point> {
        entry.native_position.map(|p| Point {
            x: p.x - self.area.work.left - self.profile.inset.x,
            y: p.y - self.area.work.top,
        })
    }

    fn native_cells(&self, entries: &[&Entry], slots: &[Point]) -> Result<BTreeMap<usize, Point>> {
        let old_native: BTreeMap<_, _> = self
            .entries
            .iter()
            .map(|entry| (entry.id, entry.native_position))
            .collect();
        let bounds = self.profile.grid.bounds;
        let visible = |cell| Visual::icon_rect(cell, &self.profile).intersection(bounds);
        let overlaps = |image: Rect, used: &[Rect]| {
            used.iter()
                .any(|other| image.intersection(*other).is_some())
        };
        let obscures = |image: Rect, used: &[Rect]| {
            used.iter().any(|&other| {
                image
                    .intersection(other)
                    .is_some_and(|common| common == image || common == other)
            })
        };
        let mut positions = BTreeMap::new();
        let mut used = Vec::with_capacity(entries.len());
        let mut local = Vec::new();
        let mut ids = BTreeSet::new();
        // Keep session edits and stable projections before looking at arrivals.
        for entry in entries {
            if !ids.insert(entry.id) {
                return Err("桌面项目标识重复，无法安全排布".into());
            }
            if let Some(&cell) = self.positions.get(&entry.id).filter(|_| {
                self.reordered.contains(&entry.id)
                    || old_native.get(&entry.id) == Some(&entry.native_position)
            }) && let Some(image) = visible(cell)
            {
                used.push(image);
                positions.insert(entry.id, cell);
                if self.reordered.contains(&entry.id) || Some(cell) != self.native_anchor(entry) {
                    local.push(image);
                }
            }
        }
        let mut conflicts = Vec::new();
        for entry in entries {
            if positions.contains_key(&entry.id) {
                continue;
            }
            let preferred = self
                .native_anchor(entry)
                .unwrap_or(self.profile.grid.origin);
            let arrival = !old_native.contains_key(&entry.id);
            // Explorer's own partially overlapping free positions are still
            // valid. Do not let a new item cover a displayed item, or any
            // native position overlap a placement owned by this session.
            if let Some(image) = visible(preferred).filter(|&image| {
                !overlaps(image, if arrival { &used } else { &local }) && !obscures(image, &used)
            }) {
                used.push(image);
                positions.insert(entry.id, preferred);
            } else {
                conflicts.push((entry.id, preferred));
            }
        }
        // Only relocate actual conflicts, after all usable native anchors have
        // been claimed. If we cannot show every item, leave Explorer in charge.
        for (id, preferred) in conflicts {
            let position = slots
                .iter()
                .copied()
                .filter_map(|cell| {
                    visible(cell)
                        .filter(|&image| !overlaps(image, &used))
                        .map(|image| (cell, image))
                })
                .min_by_key(|(cell, _)| {
                    let dx = i128::from(cell.x) - i128::from(preferred.x);
                    let dy = i128::from(cell.y) - i128::from(preferred.y);
                    (dx * dx + dy * dy, cell.y, cell.x)
                });
            let Some((cell, image)) = position else {
                // The primary organizer retains saturated rows as a
                // reachable overflow list. Legacy layers keep their gate.
                if self.organizer.is_some() {
                    continue;
                }
                return Err("当前工作区没有可安置全部原生项目的空位".into());
            };
            used.push(image);
            positions.insert(id, cell);
        }
        Ok(positions)
    }
    fn install(&mut self, projection: Projection) {
        self.install_projection(projection, None);
    }
    fn install_projection(
        &mut self,
        Projection {
            positions,
            visuals,
            geometry,
        }: Projection,
        keep_drag_at: Option<Point>,
    ) {
        let at = self.ole_feedback.map(|hover| hover.point).or(self.pointer);
        self.dock
            .motion
            .reproject(&self.geometry.docks, &geometry.docks, at);
        self.geometry = geometry;
        if let Some(mode) = &self.tray_placement {
            mode.set(self.geometry.desktop_mode);
        }
        self.artwork.dirty();
        self.organizer_press = None;
        self.organizer_aim = None;
        self.reordered.retain(|id| positions.contains_key(id));
        self.positions = positions;
        self.visuals = visuals;
        if let Some(point) = keep_drag_at {
            self.pointer = Some(point);
            self.rebuild_hits();
            self.send(Event::Move(point, self.modifiers));
        } else {
            self.sync_hit_layout();
        }
    }
    fn rebuild_hits(&mut self) {
        self.label_mask = None;
        // Both consumers see the same row order, including after a reorder.
        self.visuals
            .sort_by_key(|visual| (visual.item.cell.y, visual.item.cell.x));
        self.hits.clear();
        self.hits
            .extend(self.visuals.iter().map(|visual| visual.item));
        self.hits.extend(
            self.geometry
                .references
                .values()
                .map(|instance| instance.hit),
        );
        if !self.geometry.layers.desktop_stack.is_empty() {
            self.hits.sort_by_key(|item| {
                (
                    self.geometry.boxed(item.id),
                    self.geometry
                        .layers
                        .desktop_stack
                        .get(&item.id)
                        .copied()
                        .unwrap_or(0),
                )
            });
        }
    }
    fn sync_hit_layout(&mut self) {
        self.rebuild_hits();
        self.send(Event::LayoutChanged);
    }

    fn turn_box_page(
        &mut self,
        id: organizer::BoxId,
        forward: bool,
        drag_at: Option<Point>,
    ) -> Result<()> {
        let Some(view) = self.geometry.panels.iter().find(|view| view.id == id) else {
            return Ok(());
        };
        let page = if forward {
            view.page.saturating_add(1).min(view.last_page)
        } else {
            view.page.saturating_sub(1)
        };
        if page == view.page {
            return Ok(());
        }
        let mut pages = self.dock.box_pages.clone();
        pages.insert(id, page);
        let projection = self.project_on_pages(
            &self.entries,
            self.organizer.as_ref().map(|o| &o.model),
            &pages,
        )?;
        // Only an explicit wheel turn retains the press. A source may now
        // be on another page, but its stable identity and owner must survive.
        let keep = drag_at.and_then(|point| {
            self.input.drag()?;
            let delta = self.input.organized_drag(point, self.profile.limits)?;
            let grip = self.drag_grip(point, delta)?;
            grip.still_owned(&projection.geometry)
                .then_some((point, grip))
        });
        let keep_at = keep.as_ref().map(|(point, ..)| *point);
        if let Some((_, grip)) = keep {
            self.page_drag = Some(grip);
        }
        self.dock.box_pages = pages;
        self.install_projection(projection, keep_at);
        Ok(())
    }
    fn hit_layout(&self) -> Layout<'_> {
        Layout {
            items: &self.hits,
            grid: self.profile.grid,
            padded_drop_targets: !self.live,
            layers: self.organizer.as_ref().map(|_| &self.geometry.layers),
        }
    }
    fn reorder(&mut self, placements: &[Placement]) -> Result<()> {
        let mut changes = Vec::with_capacity(placements.len());
        for p in placements {
            let index = self
                .visuals
                .iter()
                .position(|visual| visual.item.id == p.id)
                .ok_or("拖动项目已不在当前工作区")?;
            changes.push((
                index,
                self.visuals[index].relocated(p.cell, &self.profile)?,
            ));
        }
        if let Some(screens)=&self.screens {screens.follow_local_move(self,placements)?;}
        for (index, visual) in changes {
            if self.live {
                self.reordered.insert(visual.item.id);
            }
            self.positions.insert(visual.item.id, visual.item.cell);
            self.visuals[index] = visual;
        }
        self.sync_hit_layout();
        Ok(())
    }
    fn reload(&mut self, host: &dyn Host) -> Result<()> {
        let prepared = self.prepare_reload(|size, ids| host.entries(size, ids))?;
        self.persist_reload(&prepared)?;
        self.commit_reload(prepared);
        Ok(())
    }
    fn prepare_reload(
        &self,
        read: impl FnOnce(i32, &mut Ids) -> Result<Vec<Entry>>,
    ) -> Result<PreparedReload> {
        let mut ids = self.ids.clone();
        let mut entries = read(self.profile.icon, &mut ids)?;
        if let Some(workspace) = &self.organizer {
            entries = transfer::combined(
                entries,
                &self.external_cache,
                workspace.model.layout().external(),
            );
        }
        let mut organizer = self
            .organizer
            .as_ref()
            .map(|workspace| workspace.model.clone());
        if let Some(organizer) = &mut organizer {
            // A roster may temporarily contain both names of the same file.
            // Let the controller retry without publishing either speculative binding.
            let mut identities = BTreeSet::new();
            for entry in &entries {
                if !identities.insert(entry.identity.clone()) {
                    return Err(organizer::ModelError::DuplicateItem(entry.identity.clone()).into());
                }
            }
            let incoming_paths: BTreeSet<_> = entries.iter().map(|row| row.path.clone()).collect();
            for entry in &mut entries {
                if let Some(before) = self.entries.iter().find(|before| {
                    before.identity == entry.identity
                        && before.path != entry.path
                        && !incoming_paths.contains(&before.path)
                }) {
                    ids.carry_renamed_binding(&before.path, &entry.path, before.id, entry.id);
                    entry.id = before.id;
                } else if self.entries.iter().any(|before| {
                    before.id == entry.id
                        && before.path == entry.path
                        && before.identity != entry.identity
                }) {
                    entry.id = ids.replace_render_binding(&entry.path, entry.id);
                }
            }
            for row in &self.entries {
                if row.external.is_none()
                    && row.path.is_absolute()
                    && !incoming_paths.contains(&row.path)
                    && matches!(row.path.try_exists(), Ok(false))
                    && let Some(id) = ids.retire_unverified_name(&row.path)
                {
                    organizer.retire_tentative(&id);
                }
            }
            organizer.remember_origins(ids.origins(&entries));
            organizer.update_catalog(organization::catalogue(&entries))?;
        }
        let projection = self.project(&entries, organizer.as_ref())?;
        Ok(PreparedReload {
            ids,
            entries,
            organizer,
            projection,
        })
    }
    fn persist_reload(&self, prepared: &PreparedReload) -> Result<()> {
        if let (Some(workspace), Some(model)) = (&self.organizer, &prepared.organizer)
            && workspace.model.layout() != model.layout()
        {
            workspace.save(model)?;
        }
        Ok(())
    }
    fn commit_reload(&mut self, prepared: PreparedReload) {
        self.render.reset();
        self.install_reload(prepared);
    }

    // An inventory change doesn't resize the layered HWND, change its DPI or
    // replace its wallpaper. Keep its DIB and unchanged Direct2D bitmaps alive.
    fn commit_catalogue(&mut self, prepared: PreparedReload) {
        let previous: BTreeMap<_, _> = self.entries.iter().map(|row| (row.id, row)).collect();
        self.render.retain_icons(&prepared.entries.iter().map(|row| row.id).collect());
        for row in &prepared.entries {
            if previous.get(&row.id).is_some_and(|old|
                old.path == row.path && old.identity == row.identity &&
                old.icon.width == row.icon.width && old.icon.height == row.icon.height &&
                old.icon.bytes == row.icon.bytes) {
                continue;
            }
            if self.artwork.raster(row.id).is_some() {
                self.artwork.invalidate(row.id);
            } else if self.render.replace_icon(row.id, &row.icon).is_err() {
                self.render.reset();
                break;
            }
        }
        self.install_reload(prepared);
    }

    fn install_reload(&mut self, prepared: PreparedReload) {
        self.ids = prepared.ids;
        self.entries = prepared.entries;
        if let (Some(workspace), Some(organizer)) = (&mut self.organizer, prepared.organizer) {
            workspace.model = organizer;
        }
        self.install(prepared.projection);
    }
    fn install_rename(
        &mut self,
        host: &dyn Host,
        id: usize,
        before: &Path,
        result: shell::Rename,
    ) -> Result<()> {
        if self
            .entries
            .iter()
            .any(|entry| entry.id != id && entry.path == result.path)
        {
            return Err("改名后的项目已由另一个项目占用；请刷新桌面".into());
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|entry| entry.id == id && entry.path == before)
            .ok_or("原选定项目已经改变；请刷新桌面")?;
        // A rename changes glyphs, not just the cell position. A box-only
        // reference may have no owner visual on the current page.
        let update = self.visuals.iter().enumerate().find(|(_, v)| v.item.id == id)
            .map(|(index, v)| Visual::new(id, &result.name, 
                entry.folder,v.item.cell,&self.profile,&self.text).map(|visual| (index,visual))).transpose()?;
        // Move only the exact selected binding returned from SetNameOf. The
        // old path no longer aliases this ID if a new item arrives there.
        host.retain_renamed_id(&mut self.ids, before, &result, id)?;
        let old_identity = entry.identity.clone();
        self.ids.rename_origin(before, &result.path);
        entry.identity = host.organizer_identity(&result.path, &mut self.ids);
        entry.native_order = None;
        let identity = entry.identity.clone();
        if let Some(binding) = &mut entry.external {
            binding.item = result.item.clone();
        }
        let routed = self.screens.as_ref().map(|s|s.rename(before,&result.path)).transpose();
        entry.path = result.path;
        entry.name = result.name;
        if let Some((index, visual)) = update { self.visuals[index] = visual; }
        if let Some(workspace) = &mut self.organizer {
            let mut organizer = workspace.model.clone();
            organizer.retain_renamed_identity(&old_identity, &identity)?;
            organizer.update_external_locator(&identity, &entry.path);
            if entry.external.is_some() {
                self.external_cache.remove(&old_identity);
                self.external_cache.insert(identity.clone(), entry.clone());
            }
            organizer.update_catalog(organization::catalogue(&self.entries))?;
            organizer.remember_origins(self.ids.origins(&self.entries));
            // The confirmed Shell operation cannot be undone by reverting a
            // layout save. Retain its identity in memory even on disk error.
            let saved = if organizer.layout() != workspace.model.layout() {
                workspace.save(&organizer)
            } else {
                Ok(())
            };
            workspace.model = organizer;
            self.layout()?;
            host.install_external(&self.entries);
            saved?;
        } else if self.live {
            // Native re-sorting/refresh may move the Explorer slot. Our
            // successfully renamed item stays where the user was editing it.
            self.reordered.insert(id);
            self.sync_hit_layout();
        } else {
            self.reload(host)?;
        }
        routed?;
        Ok(())
    }
    fn reconcile(&mut self, host: &dyn Host) -> Result<bool> {
        let paths = host.item_paths()?;
        if paths
            .iter()
            .map(PathBuf::as_path)
            .eq(self.entries.iter().map(|entry| entry.path.as_path()))
        {
            return Ok(false);
        }
        self.reload(host)?;
        Ok(true)
    }
    fn folder_paths(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter(|entry| entry.folder)
            .map(|entry| entry.path.clone())
            .collect()
    }
    fn refresh_icon(
        &mut self,
        path: &Path,
        folders_only: bool,
        load: impl FnOnce(&Path, i32) -> Result<Raster>,
    ) -> Result<bool> {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| (!folders_only || entry.folder) && entry.path == path)
        else {
            return Ok(false);
        };
        let image = load(path, self.profile.icon)?;
        if (image.width, image.height) == (entry.icon.width, entry.icon.height)
            && image.bytes == entry.icon.bytes
        {
            return Ok(false);
        }
        if self.artwork.raster(entry.id).is_some() {
            self.artwork.invalidate(entry.id);
        } else {
            self.render.replace_icon(entry.id, &image)?;
        }
        entry.icon = image;
        Ok(true)
    }
    fn send(&mut self, event: Event) -> Option<Action> {
        let reconcile_page_selection = matches!(
            event,
            Event::Cancel
                | Event::Focus(false)
                | Event::LeftUp(..)
                | Event::Key(Key::Escape, _)
                | Event::LayoutChanged
        ) && self.page_drag.take().is_some()
            && !matches!(event, Event::LayoutChanged);
        match event {
            Event::LeftDown(_, mods, _)
            | Event::LeftUp(_, mods, _)
            | Event::Move(_, mods)
            | Event::Key(_, mods)
            | Event::Modifiers(mods) => self.modifiers = mods,
            _ => {}
        }
        if self.input.box_marquee()
            && matches!(
                event,
                Event::Move(..) | Event::LeftUp(..) | Event::Modifiers(..)
            )
        {
            let covers = self
                .dock
                .motion
                .frames(&self.geometry.docks)
                .flat_map(|frame| {
                    [
                        (frame.opacity > 0.0).then_some(frame.plate),
                        frame.dock.settings.auto_hide.then_some(frame.handle),
                    ]
                    .into_iter()
                    .flatten()
                })
                .collect();
            self.input.set_marquee_covers(covers);
        }
        let layout = Layout {
            items: &self.hits,
            grid: self.profile.grid,
            padded_drop_targets: !self.live,
            layers: self.organizer.as_ref().map(|_| &self.geometry.layers),
        };
        let event = match event {
            Event::LeftDown(point, mut mods, time)
                if !mods.ctrl && !mods.shift && !mods.alt && self.profile.checkboxes =>
            {
                if self
                    .input
                    .hit(&layout, point)
                    .and_then(|id| self.visuals.iter().find(|v| v.item.id == id))
                    .and_then(|v| v.checkbox)
                    .is_some_and(|hit| hit.contains(point))
                {
                    mods.ctrl = true;
                }
                Event::LeftDown(point, mods, time)
            }
            event => event,
        };
        let action = self.input.handle(&layout, self.profile.limits, event);
        if reconcile_page_selection {
            self.input
                .handle(&layout, self.profile.limits, Event::LayoutChanged);
        }
        self.hover = self
            .pointer
            .filter(|_| self.input.active() && self.input.drag().is_none())
            .and_then(|point| self.input.hit(&layout, point));
        action
    }
    fn paint(&mut self, window: HWND, host: &dyn Host) -> Result<()> {
        self.sync_dock(window);
        if let Some(workspace) = &self.organizer {
            self.artwork.sync(
                host,
                workspace,
                &self.entries,
                self.profile.icon,
                &mut self.render,
            )?;
        }
        let content_visible = self.content_visible();
        let outside=self.screens.as_ref().is_some_and(|s|s.dragging_from(window));
        let placement_preview = (!outside).then(||self.organizer_placement_preview()).flatten();
        let logical_ole_placement = self.ole_placement.is_some();
        let ole_point = self
            .ole_feedback
            .filter(|hover| hover.effect != DROPEFFECT_NONE)
            .map(|hover| hover.point);
        let ole_target = ole_point
            .filter(|_| self.ole_feedback.is_some_and(|hover| hover.physical))
            .and_then(|at| self.shell_item_hit(at))
            .map(|entry| entry.id);
        let box_hot = self.hovered_box_decoration();
        // Pointer motion doesn't change which resting labels overlap. Rebuild
        // only when the projected geometry or the expanded label changes.
        let raised = self.input.raised();
        if self.label_mask.as_ref().is_none_or(|(cached, _)| *cached != raised) {
            let layout = self.hit_layout();
            self.label_mask = Some((raised, self.hits.iter()
                .filter(|hit| layout.suppresses_label(hit, raised))
                .map(|hit| hit.id).collect()));
        }
        let Self {
            profile,
            background,
            entries,
            visuals,
            input,
            pointer,
            effect,
            hover,
            render,
            live,
            geometry,
            artwork,
            ole_feedback,
            native_image,
            organizer_aim,
            dock,
            ..
        } = self;
        let docks: Vec<_> = dock.motion.frames(&geometry.docks).collect();
        let drag = input.drag().filter(|_| !outside);
        let target = drag.and_then(|drag| drag.target);
        let painted_effect = ole_feedback.map_or(*effect, |hover| hover.effect);
        let drop_badge = if painted_effect.contains(DROPEFFECT_COPY) {
            Some(DropBadge::Copy)
        } else if painted_effect.contains(DROPEFFECT_LINK) && !logical_ole_placement {
            Some(DropBadge::Link)
        } else if target.is_some() && *effect == DROPEFFECT_NONE && placement_preview.is_none() {
            Some(DropBadge::Blocked)
        } else {
            None
        };
        render.draw(
            window,
            &Scene {
                content_visible,
                visitors: &self.visiting,
                profile,
                background,
                visuals,
                pointer: ole_point.or(*pointer),
                active: input.active(),
                selected: input.selected(),
                focus: input.focus(),
                expanded: input.raised(),
                editing_label: self.editing_label,
                hot: if box_hot.is_some() { None } else { *hover },
                box_hot: box_hot.as_ref(),
                hidden_labels: &self.label_mask.as_ref().unwrap().1,
                // A box outline must not tint loose icons visible through it.
                marquee: input.marquee().map(|rect| (rect, !input.box_marquee())),
                drag,
                pointer_image: native_image.as_ref().and_then(|image| image.visible())
                    .or_else(|| {
                        let preview = placement_preview.as_ref()?;
                        Some((preview.pointer_drag?.delta, preview.dragged_ids.as_slice()))
                    }),
                folder_highlight: ole_target
                    .or_else(|| target.filter(|_| *effect != DROPEFFECT_NONE)),
                drop_badge,
                organizer: geometry,
                docks: &docks,
                dock_target: ole_point
                    .or_else(|| drag.and(*pointer))
                    .and_then(|p| dock.motion.hit(&geometry.docks, p).map(|row| row.id)),
                box_preview: *organizer_aim,
                placement_preview: placement_preview.as_ref(),
                box_target: ole_point
                    .filter(|_| ole_target.is_none())
                    .or_else(|| drag.and(*pointer))
                    .and_then(|p| geometry.drop_panel_at(p).map(|panel| panel.id)),
            },
            *live,
            entries
                .iter()
                .map(|entry| (entry.id, artwork.raster(entry.id).unwrap_or(&entry.icon)))
                .chain(self.visiting.iter().map(|g| (g.key,&g.raster))),
        )
    }
    fn source_ids(&self, ids: &[usize]) -> Vec<usize> {
        let mut seen = BTreeSet::new();
        ids.iter()
            .map(|id| {
                self.geometry
                    .references
                    .get(id)
                    .map_or(*id, |reference| reference.source)
            })
            .filter(|id| seen.insert(*id))
            .collect()
    }

    fn paths(&self, ids: &[usize]) -> Result<Vec<PathBuf>> {
        self.source_ids(ids)
            .into_iter()
            .map(|id| {
                self.entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .map(|entry| entry.path.clone())
                    .ok_or_else(|| "选择的夹具项目已不存在".into())
            })
            .collect()
    }
    fn set_drag(&mut self, window: HWND, host: &dyn Host) {
        if self.live {
            return;
        }
        let target = self.input.drag().and_then(|d| d.target);
        let Some((id, point)) = target.zip(self.pointer) else {
            self.drag = None;
            self.effect = DROPEFFECT_NONE;
            return;
        };
        if self.organizer.is_some()
            && self.shell_folder_at(point, self.input.selected()) != Some(id)
        {
            self.drag = None;
            self.effect = DROPEFFECT_NONE;
            return;
        }
        if self.drag.as_ref().is_none_or(|(current, _)| *current != id) {
            self.drag = None;
            let ids: Vec<_> = self.input.selected().iter().copied().collect();
            let prepared = self.paths(&ids).and_then(|paths| {
                let folder = self.paths(&[id])?;
                host.drag(window, &paths, &folder[0])
            });
            match prepared {
                Ok(drag) => self.drag = Some((id, drag)),
                Err(error) => {
                    self.effect = DROPEFFECT_NONE;
                    eprintln!("{error}");
                    return;
                }
            }
        }
        self.effect = match self
            .drag
            .as_mut()
            .unwrap()
            .1
            .update(screen(window, point), self.modifiers)
        {
            Ok(effect) => effect,
            Err(error) => {
                eprintln!("{error}");
                self.drag = None;
                DROPEFFECT_NONE
            }
        };
    }
    fn inspect(&self) -> Value {
        let rect = |r: Rect| [r.left, r.top, r.right, r.bottom];
        let pt = |p: Point| [p.x, p.y];
        let work = self.area.work;
        let color = self.background.color.0;
        let expanded = self.input.raised();
        let hit_layout = self.hit_layout();
        let box_hot = self.hovered_box_decoration();
        let preview = self.organizer_placement_preview();
        let box_insertion = preview.as_ref().and_then(|preview| {
            let slot = preview.box_insertion.as_ref()?;
            Some(
                json!({"id":slot.id,"before":slot.before,"rect":rect(slot.rect),"state":"available"}),
            )
        });
        let desktop_preview = preview
            .as_ref()
            .filter(|preview| !preview.frames.is_empty())
            .map(|preview| {
                json!({
            "state": if preview.stacked { "stacked" } else { "available" },
            "ghost_delta": preview.pointer_drag.map(|drag| pt(drag.delta)),
            "guide": preview.pointer_drag.and_then(|drag| drag.guide).map(rect),
            "rects":preview.frames.iter().copied().map(rect).collect::<Vec<_>>(),
                "displaced":preview.displaced.iter().map(|shift| json!({"item":shift.item,"rect":rect(shift.rect)})).collect::<Vec<_>>()
                })
            });
        json!({
            "version": 1, "dpi": self.profile.dpi,
            "content_visible":self.content_visible(), "visibility_layers":self.visibility_layers(),
            "organizer": self.organizer.as_ref().map(|workspace| workspace.model.snapshot()),
            "organizer_ui": self.organizer.as_ref().map(|_| self.organizer_ui()),
            "open_dispatches": self.open_dispatches,
            "work_area_screen": [work.left, work.top, work.right, work.bottom],
            "grid": { "origin": pt(self.profile.grid.origin), "spacing": pt(self.profile.grid.step),
                "icon_inset": pt(self.profile.inset), "icon_size": self.profile.icon },
            "background": { "wallpaper": self.background.image.is_some(), "color": [color & 255, (color >> 8) & 255, (color >> 16) & 255] },
            "single_click": self.profile.limits.single_click, "checkboxes": self.profile.checkboxes, "active": self.input.active(),
            "captured": !unsafe { keys::GetCapture() }.is_null(),
            "hover": if box_hot.is_some() { None } else { self.hover },
            "box_hover": box_hot.map(|(id, key)| json!({ "id":id, "key":key })),
            "focus": self.input.focus(), "anchor": self.input.anchor(),
            "selected": self.input.selected(), "marquee": self.input.marquee().map(rect),
            "box_preview": self.organizer_aim.map(rect),
            "drag": self.input.drag().map(|drag| json!({
                "delta": pt(drag.delta), "target": drag.target, "effect": effect_name(self.effect),
                "placements": drag.placements.iter().map(|p| json!({"id":p.id, "cell":pt(p.cell)})).collect::<Vec<_>>(),
                "desktop_preview": desktop_preview,
                "box_insertion":box_insertion
            })).or_else(|| {
                if let Some((delta, ids)) = self.native_image.as_ref().and_then(|image| image.visible()) {
                    return Some(json!({"native_image":{"delta":pt(delta), "ids":ids}}));
                }
                (desktop_preview.is_some() || box_insertion.is_some()).then(|| json!({
                    "reference":self.outbound_drag.as_ref().is_none_or(|drag| drag.is_reference()),
                    "desktop_preview":desktop_preview,"box_insertion":box_insertion
                }))
            }),
            "items": self.visuals.iter().filter(|_| self.content_visible()).filter_map(|v| {
                let hit = v.item;
                let entry = self.entries.iter().find(|entry| entry.id == hit.id)?;
                let label_visible = expanded == Some(hit.id) || !hit_layout.suppresses_label(&hit, expanded);
                let label_hit = hit.label_at(expanded);
                Some(json!({
                    "id":hit.id, "organizer_id":entry.identity, "source":entry.path, "name":entry.name, "filename":entry.path.file_name().map(|v| v.to_string_lossy()),
                    "layer": if self.geometry.boxed(hit.id) { "box" } else { "desktop" }, "has_exposed_pixels": hit_layout.exposed(&hit, expanded),
                    "folder":hit.folder, "cell":pt(hit.cell), "icon":rect(v.icon), "label":rect(v.label_bounds(expanded)),
                    "hit_icon":rect(hit.icon), "label_visible":label_visible,
                    "hit_label":rect(if label_visible { label_hit } else { Rect { right:label_hit.left, bottom:label_hit.top, ..label_hit } }),
                    "label_lines":v.lines(expanded), "artwork_rendered":self.artwork.raster(entry.id).is_some(), "icon_alpha_bounds": self.artwork.raster(entry.id).unwrap_or(&entry.icon).alpha_bounds().map(rect),
                }))
            }).collect::<Vec<_>>(), "last_action":self.last,
        })
    }
}

fn write_report(path: &Path, state: &Value) -> Result<()> {
    let path = report_path(path)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    use std::io::Write;
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(serde_json::to_vec_pretty(state)?.as_slice())?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn effect_name(effect: DROPEFFECT) -> &'static str {
    if effect.contains(DROPEFFECT_COPY) {
        "copy"
    } else if effect.contains(DROPEFFECT_MOVE) {
        "move"
    } else if effect.contains(DROPEFFECT_LINK) {
        "link"
    } else {
        "none"
    }
}

impl Window {
    fn box_gesture_tracking(&self) -> bool {
        self.model
            .try_borrow()
            .is_ok_and(|model| model.box_gesture_tracking())
    }

    fn set_client_cursor(&self, window: HWND, client_event: Option<Point>) -> bool {
        if self.busy.get() {
            return false;
        }
        let capture = unsafe { keys::GetCapture() };
        let at = if capture == window.0 {
            client_event.or_else(|| cursor_site().and_then(|(p, _)| point_in_window(window, p)))
        } else if capture.is_null() {
            match cursor_site() {
                Some((point, owner)) if owner == window => point_in_window(window, point),
                Some(_) => None,
                // No device position on an inactive desktop, but a motion
                // or release still carries an exact point we can hit-test.
                None => client_event.filter(|&p| {
                    in_client(window, p) && unsafe { WindowFromPoint(screen(window, p)) == window }
                }),
            }
        } else {
            None
        };
        let Some(id) = at.and_then(|at| {
            self.model
                .try_borrow()
                .ok()
                .map(|model| model.client_cursor(at))
        }) else {
            return false;
        };
        if let Ok(cursor) = unsafe { LoadCursorW(None, id) } {
            unsafe { SetCursor(Some(cursor)) };
            true
        } else {
            false
        }
    }

    fn cancel_client_gestures(&self, window: HWND, force: bool) {
        self.clear_screen_hover(window);
        if let Ok(mut model) = self.model.try_borrow_mut() {
            if force || model.tracking() {
                model.blank.cancel();
                model.drag = None;
                model.effect = DROPEFFECT_NONE;
                model.outbound_press.clear();
                model.pointer = None;
            }
            model.dock_input(Event::Cancel);
            model.organize_input(Event::Cancel);
            model.send(Event::Cancel);
        }
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        self.report();
    }

    fn install_badge_rasters(&self, window: HWND, updates: Vec<(usize, Raster)>) {
        let mut model = self.model.borrow_mut();
        let mut has_custom = false;
        for id in model
            .entries
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
        {
            if model.artwork.raster(id).is_some() {
                model.artwork.invalidate(id);
                has_custom = true;
            }
        }
        if updates.is_empty() && !has_custom {
            return;
        }
        for (index, raster) in updates {
            let id = model.entries[index].id;
            if model.artwork.raster(id).is_none()
                && let Err(error) = model.render.replace_icon(id, &raster)
            {
                // A subsequent paint rebuilds the target from the new CPU
                // rasters. Do not leave an old texture resident on failure.
                eprintln!("刷新角标位图：{error}");
                model.render.reset();
            }
            model.entries[index].icon = raster;
        }
        drop(model);
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }

    fn watch_folders(window: HWND, model: &Model) -> RefCell<Option<folder_icons::FolderIcons>> {
        let mut images = folder_icons::FolderIcons::new(window);
        images.sync(model.folder_paths());
        RefCell::new(Some(images))
    }
    fn refresh_folder_paths(&self, window: HWND, paths: &[PathBuf]) {
        self.refresh_paths(window, paths, true, |path, size| {
            self.host.folder_icon(path, size)
        });
    }
    fn refresh_item_paths(
        &self,
        window: HWND,
        paths: &[PathBuf],
        load: impl FnMut(&Path, i32) -> Result<Raster>,
    ) {
        self.refresh_paths(window, paths, false, load);
    }
    fn refresh_paths(
        &self,
        window: HWND,
        paths: &[PathBuf],
        folders_only: bool,
        mut load: impl FnMut(&Path, i32) -> Result<Raster>,
    ) {
        if paths.is_empty() {
            return;
        }
        let Ok(mut model) = self.model.try_borrow_mut() else {
            return;
        };
        let mut display_changed = false;
        for path in paths {
            display_changed |= model
                .refresh_icon(path, folders_only, &mut load)
                .unwrap_or(false);
        }
        drop(model);
        if display_changed {
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
        }
    }
    fn report(&self) {
        if let Some(path) = &self.inspect {
            let Ok(state) = self.model.try_borrow() else {
                return;
            };
            if let Err(error) = write_report(path, &state.inspect()) {
                eprintln!("检查报告：{error}");
            }
        }
    }
    fn dispatch(&self, window: HWND, event: Event, pointer: Option<Option<Point>>) {
        if matches!(event, Event::LeftDown(..) | Event::RightDown(_) | Event::Key(..) | Event::Focus(false) | Event::Cancel)
            && let Ok(mut model) = self.model.try_borrow_mut()
            && model.pending_label_edit.take().is_some() {
            unsafe { let _ = KillTimer(Some(window), LABEL_EDIT_TIMER); }
        }
        if self.busy.get() && !matches!(event, Event::Focus(_) | Event::Cancel) {
            return;
        }
        if self.cross_screen_input(window,event) { return; }
        if !self.busy.get()
            && matches!(event, Event::LeftDown(..) | Event::LeftUp(..) | Event::Cancel)
        {
            self.target_cache.take();
        }
        let Some((action, intent, native_drag, capture, repaint, toggle)) = (|| {
            let mut state = self.model.try_borrow_mut().ok()?;
            if let Event::LeftDown(p, ..) | Event::RightDown(p) = event {
                state.keyboard_on_container = state.geometry.panel_at(p).is_some() || state.dock_furniture_at(p);
            }
            if matches!(event, Event::LeftDown(..) | Event::RightDown(_) | Event::Focus(false) | Event::Key(..)) {
                state.search.clear();
            }
            let old_hot = state.hover;
            let furniture_hot = state.geometry.furniture_hot(state.pointer);
            if let Some(pointer) = pointer {
                state.pointer = pointer;
            }
            if state.visibility_click(event) {
                return Some((
                    None,
                    None,
                    None,
                    false,
                    false,
                    Some(!state.content_visible()),
                ));
            }
            if !state.content_visible() {
                let action = state.wallpaper_input(event);
                return Some((action, None, None, state.tracking(), false, None));
            }
            let owned = state
                .dock_input(event)
                .map(|intent| intent.map(organization::Intent::Dock));
            let (action, intent) = match owned.or_else(|| state.organize_input(event)) {
                Some(intent) => (None, intent),
                None => (state.send(event), None),
            };
            if matches!(event, Event::LeftDown(..) | Event::RightDown(..)) && self.transfer.borrow().is_some() {
                state.remember_outbound_press();
            } else if matches!(
                event,
                Event::LeftUp(..) | Event::RightUp(..) | Event::Cancel | Event::Focus(false)
            ) {
                state.outbound_press.clear();
            }
            if !matches!(action, Some(Action::Drop { .. })) {
                state.set_drag(window, &*self.host);
            }
            let native_drag = match event {
                Event::Move(point, _) => self.should_transfer(window, &state, point),
                _ => None,
            };
            let tracking = state.tracking();
            let repaint = state.sync_dock(window)
                || !matches!(event, Event::Move(..))
                || tracking
                || old_hot != state.hover
                || furniture_hot != state.geometry.furniture_hot(state.pointer);
            Some((action, intent, native_drag, tracking, repaint, None))
        })() else {
            return;
        };
        unsafe {
            if capture
                && matches!(event, Event::LeftDown(..) | Event::RightDown(..))
                && keys::GetCapture() != window.0
            {
                keys::SetCapture(window.0);
                if keys::GetCapture() != window.0 && self.box_gesture_tracking() {
                    self.cancel_client_gestures(window, true);
                    return;
                }
            } else if !capture && keys::GetCapture() == window.0 {
                keys::ReleaseCapture();
            }
            if repaint {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
        if let Some(visible) = toggle {
            if let Err(error) = self.set_content_visible(visible) {
                self.model.borrow_mut().last = json!({"kind":"error","message":error.to_string()});
                self.report();
            }
            return;
        }
        if let Some((items, path)) = native_drag
            && path.as_ref().is_none_or(|p| self.native_target(window, p).is_some())
        {
            self.start_transfer(window, items, path.is_some());
            return;
        }
        if let Some(action) = action {
            self.act(window, action);
        }
        if let Some(intent) = intent {
            self.organize(window, intent);
        } else {
            self.report();
        }
    }
    fn act(&self, window: HWND, action: Action) {
        struct Busy<'a>(&'a Cell<bool>);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        if self.busy.replace(true) {
            return;
        }
        let _busy = Busy(&self.busy);
        if let Err(error) = self.execute(window, action) {
            self.model.borrow_mut().last = json!({"kind":"error", "message":error.to_string()});
            eprintln!("{error}");
        }
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
    }
    fn execute(&self, window: HWND, action: Action) -> Result<()> {
        self.execute_with_app_menu(window, action, true)
    }

    fn rename_source(&self, window: HWND, instance: usize, id: usize, path: &Path) -> Result<bool> {
        let anchor = {
            let mut m = self.model.borrow_mut();
            let visual = m.visuals.iter().find(|v| v.item.id == instance).or_else(||
                m.geometry.panels.iter().flat_map(|panel| &panel.decorations)
                    .find(|d| d.instance == Some(instance)).and_then(|d| d.visual.as_ref())
            ).ok_or("选定的图标已不在当前页")?;
            let anchor = shell::LabelAnchor::new(visual, &m.profile);
            m.editing_label = Some(instance);
            anchor
        };
        unsafe { let _ = InvalidateRect(Some(window), None, false); }
        let result = self.host.rename_item(window, path, anchor);
        self.model.borrow_mut().editing_label = None;
        let Some(renamed) = result? else { return Ok(false); };
        self.model.borrow_mut().install_rename(&*self.host, id, path, renamed)?;
        Ok(true)
    }

    fn execute_with_app_menu(&self, window: HWND, action: Action, app_menu: bool) -> Result<()> {
        match action {
            Action::RenameAfterClick(instance) => {
                let mut model = self.model.borrow_mut();
                let source = model.source_ids(&[instance])[0];
                if let Some(entry) = model.entries.iter().find(|row| row.id == source) {
                    let pending = (instance, entry.identity.clone(), entry.path.clone());
                    if unsafe { SetTimer(Some(window), LABEL_EDIT_TIMER, model.profile.limits.double_ms, None) } != 0 {
                        model.pending_label_edit = Some(pending);
                    }
                }
            }
            Action::Rename(instance) => {
                let (id, path) = {
                    let model = self.model.borrow();
                    let id = model.source_ids(&[instance])[0];
                    let entry = model.entries.iter().find(|entry| entry.id == id).ok_or("项目已改变")?;
                    (id, entry.path.clone())
                };
                let changed = self.rename_source(window, instance, id, &path)?;
                self.model.borrow_mut().last = json!({"kind":"rename","items":[id],"state":if changed {"renamed"} else {"dismissed"}});
            }
            Action::Open(ids) => {
                let paths = self.model.borrow().paths(&ids)?;
                self.model.borrow_mut().open_dispatches += 1;
                self.host.open(window, &paths)?;
                self.model.borrow_mut().last = json!({"kind":"open", "items":ids, "paths":paths});
            }
            Action::Context { target, point } => {
                let content_visible = self.model.borrow().content_visible();
                if matches!(target, ContextTarget::Background) && content_visible {
                    let intent = {
                        let geometry = &self.model.borrow().geometry;
                        geometry
                            .panel_at(point)
                            .map(|panel| organization::Intent::BoxMenu(panel.id, point))
                            .or_else(|| {
                                geometry
                                    .overflow_control
                                    .filter(|r| r.contains(point))
                                    .map(|_| organization::Intent::Overflow(point))
                            })
                    };
                    if let Some(intent) = intent {
                        return self.execute_organizer(window, intent);
                    }
                }
                let ids = match target {
                    ContextTarget::Items(ids) => Some(ids),
                    ContextTarget::Background => None,
                };
                let (paths, sources, has_references) = {
                    let model = self.model.borrow();
                    let paths = ids.as_deref().map(|ids| model.paths(ids)).transpose()?;
                    let sources = ids.as_deref().map(|ids| model.source_ids(ids));
                    let has_references = ids.as_ref().is_some_and(|ids| {
                        ids.iter()
                            .any(|id| model.geometry.references.contains_key(id))
                    });
                    (paths, sources, has_references)
                };
                let kind = if ids.is_some() {
                    "item-menu"
                } else {
                    "desktop-background-menu"
                };
                let policy = self.host.menu_policy(paths.as_deref());
                if !matches!(policy, shell::MenuPolicy::Restricted(_))
                    && !shell::background::menu_allowed()
                {
                    self.model.borrow_mut().last =
                        json!({"kind":kind,"items":ids,"state":"blocked"});
                    return Ok(());
                }
                let anchor = screen(window, point);
                let menu_token = shell::background::explorer::pending_token();
                let creation = paths.is_none().then(|| self.watch_creation(anchor)).flatten();
                if paths.is_none() && self.host.delegate_background_menu(anchor)? {
                    if let Some(token) = shell::background::explorer::pending_token()
                        && Some(token) != menu_token && let Some(watch) = creation {
                        watch.menu_sent(token);
                    }
                    self.model.borrow_mut().last =
                        json!({"kind":kind,"items":ids,"state":"delegated"});
                    self.report();
                    return Ok(());
                }
                let mut context = self.host.menu(window, paths.as_deref())?;
                if let (shell::MenuContext::AcrossFolders(selection), Some(ids)) =
                    (&mut context, &sources)
                {
                    let model = self.model.borrow();
                    selection.set_delete_sources(ids.iter().map(|id| {
                        let row = model.entries.iter().find(|row| row.id == *id)?;
                        Some((row.path.as_path(), model.ids.displayed_file_key(row)?))
                    }));
                }
                self.model.borrow_mut().last = json!({"kind":kind,"items":ids,"state":"shown"});
                self.report();
                unsafe {
                    let _ = UpdateWindow(window);
                }
                let choice = if let Some(ids) = &ids
                    && app_menu
                    && !has_references
                {
                    let mut app = self.app_actions(ids);
                    if self.model.borrow().organizer.as_ref().is_some_and(|work| {
                        work.model
                            .containers()
                            .any(|value| value.form == organizer::ContainerForm::Dock)
                    }) {
                        app.push(shell::AppMenuItem {
                            id: dock::PIN_ACTION,
                            label: "固定到 Dock…\tCtrl+Shift+D",
                            enabled: true,
                        });
                    }
                    context.show(window, anchor, modifiers().shift, policy, &app)?
                } else {
                    context.show(window, anchor, modifiers().shift, policy, &[])?
                };
                let mut failure = None;
                let mut native_result =
                    |result: Result<(&'static str, Option<String>)>| match result {
                        Ok(state) => state,
                        Err(error) if shell::operation_cancelled(&*error) => ("dismissed", None),
                        Err(error) => {
                            let message: Vec<_> = format!("无法执行此命令：{error}")
                                .encode_utf16()
                                .chain(Some(0))
                                .collect();
                            unsafe {
                                MessageBoxW(
                                    Some(window),
                                    windows::core::PCWSTR(message.as_ptr()),
                                    w!("桌面"),
                                    MB_OK | MB_ICONERROR,
                                );
                            }
                            eprintln!("{error}");
                            failure = Some(error.to_string());
                            ("failed", None)
                        }
                    };
                let (state, verb) = match choice {
                    shell::MenuChoice::Dismissed => ("dismissed", None),
                    shell::MenuChoice::Blocked => ("blocked", None),
                    shell::MenuChoice::App(command) if command == dock::PIN_ACTION => {
                        let items = {
                            let model = self.model.borrow();
                            ids.as_ref()
                                .into_iter()
                                .flatten()
                                .filter_map(|id| {
                                    model
                                        .entries
                                        .iter()
                                        .find(|entry| entry.id == *id)
                                        .map(|entry| entry.identity.clone())
                                })
                                .collect()
                        };
                        self.execute_dock(window, dock::Intent::Pin(items, point))?;
                        ("invoked", Some("pin-dock".into()))
                    }
                    shell::MenuChoice::App(command) => native_result(self.execute_app_action(
                        window,
                        command,
                        ids.as_deref().ok_or("收纳需要选择项目")?,
                    )),
                    shell::MenuChoice::Open => {
                        self.host
                            .open(window, paths.as_deref().ok_or("背景菜单没有项目")?)?;
                        ("invoked", Some("open".into()))
                    }
                    shell::MenuChoice::Properties(command) => {
                        self.host.properties(
                            window,
                            paths.as_deref().ok_or("背景菜单没有项目")?,
                            context.native()?,
                            command,
                            anchor,
                        )?;
                        ("invoked", Some("properties".into()))
                    }
                    shell::MenuChoice::Native(command) => native_result(
                        command
                            .invoke(window, anchor)
                            .map(|verb| ("submitted", verb)),
                    ),
                    shell::MenuChoice::AcrossFolders(shell::SelectionVerb::Delete) => {
                        let outcome = context.across_folders()?.delete(window);
                        // External sources may not emit a desktop watch
                        // event. Re-read after full or partial execution.
                        let _ = self.host.refresh_background();
                        native_result(outcome.map(|outcome| match outcome {
                            shell::DeleteOutcome::Completed => ("completed", Some("delete".into())),
                            shell::DeleteOutcome::Cancelled => ("dismissed", None),
                        }))
                    }
                    shell::MenuChoice::AcrossFolders(shell::SelectionVerb::Properties) => {
                        native_result(
                            context
                                .across_folders()?
                                .properties()
                                .map(|()| ("submitted", Some("properties".into()))),
                        )
                    }
                    shell::MenuChoice::Rename => {
                        let (Some([id]), Some([path])) = (sources.as_deref(), paths.as_deref())
                        else {
                            return Err("重命名需要选择一个项目".into());
                        };
                        native_result(self.rename_source(window, ids.as_ref().unwrap()[0], *id, path).map(|changed| {
                            if changed { ("renamed", Some("rename".into())) } else { ("dismissed", None) }
                        }))
                    }
                    shell::MenuChoice::Refresh => native_result(
                        self.host
                            .refresh_background()
                            .map(|()| ("submitted", Some("refresh".into()))),
                    ),
                };
                let mut action = json!({"kind":kind,"items":ids,"state":state,"verb":verb});
                if let Some(message) = failure {
                    action["message"] = Value::String(message);
                }
                self.model.borrow_mut().last = action;
                if !self.host.is_live() && state == "submitted" {
                    // Owned debug fixture only; the real desktop gets its
                    // roster updates from Explorer Shell notifications.
                    unsafe { SetTimer(Some(window), 1, 150, None) };
                }
            }
            Action::Reorder(placements) => {
                let mut model = self.model.borrow_mut();
                model.reorder(&placements)?;
                model.last = json!({"kind":"reorder","items":placements.iter().map(|p| p.id).collect::<Vec<_>>()});
            }
            Action::Drop { items, target } => {
                if self.host.is_live() {
                    return Ok(());
                }
                let (drag, point, paths, folder, modifiers) = {
                    let mut model = self.model.borrow_mut();
                    model.effect = DROPEFFECT_NONE;
                    let drag = model.drag.take();
                    let point = model.pointer.ok_or("拖放缺少指针位置")?;
                    if model.organizer.is_some()
                        && model.shell_folder_at(point, &items.iter().copied().collect())
                            != Some(target)
                    {
                        drop(model);
                        drop(drag);
                        return Ok(());
                    }
                    (
                        drag,
                        point,
                        model.paths(&items)?,
                        model.paths(&[target])?.remove(0),
                        model.modifiers,
                    )
                };
                // Revalidate fixture paths for the commit, not only for hover.
                // Drop stays off the window's model borrow: the Shell can pump.
                let validated = self.host.drag(window, &paths, &folder)?;
                let commit = drag
                    .filter(|(current, _)| *current == target)
                    .map_or(validated, |(_, prepared)| prepared);
                let mut effect = commit.finish(screen(window, point), modifiers)?;
                if effect == DROPEFFECT_NONE
                    && paths.iter().all(|path| {
                        !path.exists()
                            && path
                                .file_name()
                                .is_some_and(|name| folder.join(name).exists())
                    })
                {
                    effect = DROPEFFECT_MOVE;
                }
                let mut model = self.model.borrow_mut();
                model.last = json!({"kind":"folder-drop","items":items,"target":target,"effect":effect_name(effect)});
                model.reconcile(&*self.host)?;
                if let Some(images) = self.folder_icons.borrow_mut().as_mut() {
                    images.sync(model.folder_paths());
                    images.invalidate(folder);
                }
                // The returned DROPEFFECT is not an existence check; a Shell
                // worker may complete after Drop, including optimized moves.
                unsafe {
                    SetTimer(Some(window), 1, 150, None);
                }
            }
        }
        Ok(())
    }
    fn reconfigure(&self, window: HWND) -> Result<()> {
        self.dispatch(window, Event::Cancel, Some(None));
        let mut model = self.model.borrow_mut();
        let area = Area::current(window)?;
        let dpi = unsafe { GetDpiForWindow(window.0) }.max(96);
        let profile = self.host.profile(area, dpi)?;
        let background = self.host.background(area)?;
        let text = Text::new(&profile)?;
        let old = model.profile.grid;
        for cell in model.positions.values_mut() {
            let col = (cell.x - old.origin.x).div_euclid(old.step.x);
            let row = (cell.y - old.origin.y).div_euclid(old.step.y);
            *cell = Point {
                x: profile.grid.origin.x + col * profile.grid.step.x,
                y: profile.grid.origin.y + row * profile.grid.step.y,
            };
        }
        model.area = area;
        model.profile = profile;
        model.background = background;
        model.text = text;
        model.reload(&*self.host)?;
        if let Some(images) = self.folder_icons.borrow_mut().as_mut() {
            images.sync(model.folder_paths());
        }
        drop(model);
        unsafe {
            SetWindowPos(
                window,
                None,
                area.work.left,
                area.work.top,
                area.work.right - area.work.left,
                area.work.bottom - area.work.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            let _ = InvalidateRect(Some(window), None, false);
        }
        self.report();
        Ok(())
    }
}

fn screen(window: HWND, point: Point) -> POINT {
    let mut p = POINT {
        x: point.x,
        y: point.y,
    };
    unsafe {
        let _ = ClientToScreen(window, &mut p);
    }
    p
}
fn client(long: LPARAM) -> Point {
    Point {
        x: long.0 as i16 as i32,
        y: (long.0 >> 16) as i16 as i32,
    }
}

fn in_client(window: HWND, point: Point) -> bool {
    let mut area = windows::Win32::Foundation::RECT::default();
    unsafe { GetClientRect(window, &mut area) }.is_ok()
        && (area.left..area.right).contains(&point.x)
        && (area.top..area.bottom).contains(&point.y)
}

#[cfg(test)]
thread_local! {
    static CURSOR_SITE_FOR_TEST: Cell<Option<(POINT, HWND)>> = const { Cell::new(None) };
}

#[cfg(test)]
fn with_cursor_site_for_test<T>(point: POINT, owner: HWND, operation: impl FnOnce() -> T) -> T {
    struct Reset(Option<(POINT, HWND)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CURSOR_SITE_FOR_TEST.set(self.0.take());
        }
    }
    let _reset = Reset(CURSOR_SITE_FOR_TEST.replace(Some((point, owner))));
    operation()
}

fn cursor_site() -> Option<(POINT, HWND)> {
    #[cfg(test)]
    if let Some(site) = CURSOR_SITE_FOR_TEST.get() {
        return Some(site);
    }
    unsafe {
        let mut point = POINT::default();
        GetCursorPos(&mut point).ok()?;
        Some((point, WindowFromPoint(point)))
    }
}

fn point_in_window(window: HWND, mut point: POINT) -> Option<Point> {
    unsafe {
        if !ScreenToClient(window, &mut point).as_bool() {
            return None;
        }
    }
    let at = Point {
        x: point.x,
        y: point.y,
    };
    in_client(window, at).then_some(at)
}
fn modifiers() -> Modifiers {
    let down = |v: u16| unsafe { keys::GetKeyState(v as i32) < 0 };
    Modifiers {
        ctrl: down(keys::VK_CONTROL),
        shift: down(keys::VK_SHIFT),
        alt: down(keys::VK_MENU),
    }
}

fn mouse_modifiers(word: WPARAM) -> Modifiers {
    use windows::Win32::System::SystemServices::{MK_CONTROL, MK_SHIFT};
    Modifiers {
        ctrl: word.0 & MK_CONTROL.0 as usize != 0,
        shift: word.0 & MK_SHIFT.0 as usize != 0,
        alt: modifiers().alt,
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Window;
        let Some(state) = state.as_ref() else {
            return DefWindowProcW(window, message, w, l);
        };
        match message {
            WM_COPYDATA => state.organizer_request(window, w, l),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(window, &mut ps);
                let _ = EndPaint(window, &ps);
                if let Ok(mut model) = state.model.try_borrow_mut()
                    && let Err(error) = model.paint(window, &*state.host)
                {
                    eprintln!("绘制：{error}");
                    if model.live {
                        PostQuitMessage(1);
                    }
                }
                LRESULT(0)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                state.dispatch(window, Event::Focus(message == WM_SETFOCUS), None);
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => {
                let _ = keys::SetFocus(window.0);
                let p = client(l);
                let event = if message == WM_RBUTTONDOWN {
                    Event::RightDown(p)
                } else {
                    Event::LeftDown(p, mouse_modifiers(w), GetMessageTime() as u32)
                };
                state.dispatch(window, event, Some(Some(p)));
                LRESULT(0)
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                let p = client(l);
                let inside = in_client(window, p);
                let finishing_box = message == WM_LBUTTONUP && state.box_gesture_tracking();
                let event = if finishing_box && !inside {
                    Event::Cancel
                } else if message == WM_RBUTTONUP {
                    Event::RightUp(p)
                } else {
                    Event::LeftUp(p, mouse_modifiers(w), GetMessageTime() as u32)
                };
                state.dispatch(window, event, Some(inside.then_some(p)));
                if finishing_box && inside {
                    state.set_client_cursor(window, Some(p));
                }
                LRESULT(0)
            }
            WM_SETCURSOR if l.0 & 0xffff == HTCLIENT as isize && w.0 == window.0 as usize => {
                // This can precede WM_MOUSEMOVE, and the live class has no
                // default cursor. Own the client arrow as well as the grips.
                if state.set_client_cursor(window, None) {
                    LRESULT(1)
                } else {
                    DefWindowProcW(window, message, w, l)
                }
            }
            WM_MOUSEMOVE => {
                use windows::Win32::System::SystemServices::MK_LBUTTON;
                let p = client(l);
                let inside = in_client(window, p);
                let captured = keys::GetCapture() == window.0;
                let mut track = keys::TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<keys::TRACKMOUSEEVENT>() as u32,
                    dwFlags: keys::TME_LEAVE,
                    hwndTrack: window.0,
                    dwHoverTime: 0,
                };
                keys::TrackMouseEvent(&mut track);
                let held = w.0 & MK_LBUTTON.0 as usize != 0;
                if state.box_gesture_tracking() && (!held || !captured) {
                    state.dispatch(window, Event::Cancel, Some(inside.then_some(p)));
                    if inside {
                        state.set_client_cursor(window, Some(p));
                    }
                } else {
                    // During a capture Windows doesn't send WM_SETCURSOR.
                    // Use the coordinates of this motion before OLE can take over.
                    if captured || inside {
                        state.set_client_cursor(window, Some(p));
                    }
                    state.dispatch(
                        window,
                        Event::Move(p, mouse_modifiers(w)),
                        Some(inside.then_some(p)),
                    );
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                let mut point = POINT::default();
                if GetCursorPos(&mut point).is_ok() && ScreenToClient(window, &mut point).as_bool()
                {
                    let event = if state.box_gesture_tracking()
                        && (keys::GetCapture() != window.0
                            || keys::GetKeyState(keys::VK_LBUTTON as i32) >= 0)
                    {
                        Event::Cancel
                    } else {
                        Event::Move(
                            Point {
                                x: point.x,
                                y: point.y,
                            },
                            modifiers(),
                        )
                    };
                    state.dispatch(window, event, Some(None));
                }
                LRESULT(0)
            }
            WM_CHAR if state.name_key(window, w.0 as u16, modifiers()) => LRESULT(0),
            WM_MOUSEWHEEL => {
                use windows::Win32::System::SystemServices::MK_LBUTTON;
                if !state.model.borrow().content_visible() {
                    return DefWindowProcW(window, message, w, l);
                }
                let mut point = client(l);
                let mut native = POINT {
                    x: point.x,
                    y: point.y,
                };
                if ScreenToClient(window, &mut native).as_bool() {
                    point = Point {
                        x: native.x,
                        y: native.y,
                    };
                    if w.0 & windows::Win32::System::SystemServices::MK_CONTROL.0 as usize != 0
                        && state.loose_zoom(window, point, w, l) { return LRESULT(0); }
                    let forward = ((w.0 >> 16) as i16) < 0;
                    let changed = {
                        let model = state.model.borrow();
                        model
                            .dock_destination(point)
                            .map(|(id, _)| dock::Intent::DockPage(id, forward))
                            .or_else(|| {
                                model
                                    .geometry
                                    .panel_at(point)
                                    .filter(|panel| panel.pages.is_some())
                                    .map(|panel| dock::Intent::BoxPage {
                                        id: panel.id,
                                        forward,
                                        drag_at: (w.0 & MK_LBUTTON.0 as usize != 0)
                                            .then_some(point),
                                    })
                            })
                    };
                    if let Some(intent) = changed {
                        state.organize(window, organization::Intent::Dock(intent));
                        return LRESULT(0);
                    }
                }
                DefWindowProcW(window, message, w, l)
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                state.cancel_client_gestures(window, message == WM_CANCELMODE);
                if message == WM_CANCELMODE && keys::GetCapture() == window.0 {
                    keys::ReleaseCapture();
                }
                state.set_client_cursor(window, None);
                LRESULT(0)
            }
            WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => {
                // A native WM_SYSCOMMAND move/size loop owns its own capture.
                // Clear only the canvas gesture; don't release native capture.
                state.cancel_client_gestures(window, true);
                if message == WM_EXITSIZEMOVE {
                    state.set_client_cursor(window, None);
                }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                let current_mods = modifiers();
                let content_visible = state.model.borrow().content_visible();
                if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) && content_visible
                    && state.loose_key(window, w.0 as u16, current_mods, l.0 & (1 << 30) != 0) {
                    return LRESULT(0);
                }
                if message == WM_KEYDOWN
                    && l.0 & (1 << 30) == 0
                    && content_visible
                    && state.organizer_key(window, w.0 as u16, current_mods)
                {
                    return LRESULT(0);
                }
                if message == WM_KEYDOWN && w.0 as u16 == keys::VK_ESCAPE && {
                    let model = state.model.borrow();
                    model.organizer_press.is_some() || model.dock.tracking()
                } {
                    state.dispatch(window, Event::Cancel, None);
                    return LRESULT(0);
                }
                let key = match w.0 as u16 {
                    keys::VK_LEFT => Some(Key::Left),
                    keys::VK_RIGHT => Some(Key::Right),
                    keys::VK_UP => Some(Key::Up),
                    keys::VK_DOWN => Some(Key::Down),
                    keys::VK_RETURN => Some(Key::Enter),
                    keys::VK_ESCAPE => Some(Key::Escape),
                    keys::VK_APPS => Some(Key::Menu),
                    keys::VK_F2 => Some(Key::F2),
                    keys::VK_F10 => Some(Key::F10),
                    0x41 => Some(Key::A),
                    _ => None,
                };
                if matches!(
                    w.0 as u16,
                    keys::VK_SHIFT | keys::VK_CONTROL | keys::VK_MENU
                ) {
                    state.dispatch(window, Event::Modifiers(modifiers()), None);
                    LRESULT(0)
                } else if let Some(key) = key.filter(|key| {
                    message == WM_KEYDOWN
                        || message == WM_SYSKEYDOWN
                            && (matches!(key, Key::F10 | Key::Escape) || !modifiers().alt)
                }) {
                    let repeating = l.0 & (1 << 30) != 0;
                    if !repeating || matches!(key, Key::Left | Key::Right | Key::Up | Key::Down) {
                        state.dispatch(window, Event::Key(key, modifiers()), None);
                    }
                    LRESULT(0)
                } else {
                    DefWindowProcW(window, message, w, l)
                }
            }
            WM_DPICHANGED | WM_DISPLAYCHANGE => {
                if state.host.is_live() {
                    PostQuitMessage(0);
                } else if let Err(error) = state.reconfigure(window) {
                    eprintln!("工作区变更：{error}");
                }
                LRESULT(0)
            }
            folder_icons::CHANGED => {
                if let Some(images) = state.folder_icons.borrow_mut().as_mut() {
                    images.changed();
                }
                LRESULT(0)
            }
            WM_TIMER if w.0 == LABEL_EDIT_TIMER => {
                let _ = KillTimer(Some(window), LABEL_EDIT_TIMER);
                let instance = {
                    let mut model = state.model.borrow_mut();
                    model.pending_label_edit.take().and_then(|(id, identity, path)| {
                        let source = model.source_ids(&[id])[0];
                        (model.content_visible() && !model.tracking() && model.input.selected().len() == 1
                            && model.input.raised() == Some(id) && model.entries.iter().any(|row|
                                row.id == source && row.path == path && row.identity == identity)).then_some(id)
                    })
                };
                if let Some(id) = instance { state.act(window, Action::Rename(id)); }
                LRESULT(0)
            }
            WM_TIMER if w.0 == folder_icons::TIMER => {
                let paths = state
                    .folder_icons
                    .borrow_mut()
                    .as_mut()
                    .map_or_else(Vec::new, |images| images.due());
                state.refresh_folder_paths(window, &paths);
                LRESULT(0)
            }
            WM_TIMER if w.0 == dock::TIMER => {
                state.tick_dock(window);
                LRESULT(0)
            }
            WM_TIMER if (1..=8).contains(&w.0) => {
                KillTimer(Some(window), w.0).ok();
                let deferred = state
                    .model
                    .try_borrow()
                    .map_or(true, |model| model.tracking());
                if !deferred && let Ok(mut model) = state.model.try_borrow_mut() {
                    match model.reconcile(&*state.host) {
                        Ok(true) => {
                            if let Some(images) = state.folder_icons.borrow_mut().as_mut() {
                                images.sync(model.folder_paths());
                            }
                            let _ = InvalidateRect(Some(window), None, false);
                        }
                        Ok(false) => {}
                        Err(error) => eprintln!("夹具刷新：{error}"),
                    }
                }
                if deferred || w.0 < 8 {
                    SetTimer(
                        Some(window),
                        if deferred { w.0 } else { w.0 + 1 },
                        150,
                        None,
                    );
                }
                state.report();
                LRESULT(0)
            }
            WM_CLOSE => {
                state.folder_icons.borrow_mut().take();
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                shell::drag_drop::window_destroying(window);
                PostQuitMessage(0);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                DefWindowProcW(window, message, w, l)
            }
            _ => DefWindowProcW(window, message, w, l),
        }
    }
}

pub(crate) fn run(host: impl Host + 'static, inspect: Option<PathBuf>) -> Result<()> {
    run_preview(host, inspect, false, None)
}

pub(crate) fn run_preview(
    host: impl Host + 'static,
    inspect: Option<PathBuf>,
    product: bool,
    layout_state: Option<PathBuf>,
) -> Result<()> {
    let icon = product.then(tray::AppIcons::new).transpose()?;
    let class = if product {
        organizer_ipc::PREVIEW_CLASS
    } else {
        w!("DesktopOrganizer.SelfDrawDesktopPreview.v1")
    };
    let area = Area::current(HWND::default())?;
    unsafe {
        let instance = HINSTANCE(windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(
            std::ptr::null(),
        ));
        let config = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon.as_ref().map(tray::AppIcons::large).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassW(&config) == 0 {
            return Err(windows::core::Error::from_thread().into());
        }
        let window = match CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            if product {
                w!("桌面绘制 · 预览")
            } else {
                w!("自绘桌面预览")
            },
            WS_POPUP | WS_SYSMENU,
            area.work.left,
            area.work.top,
            area.work.right - area.work.left,
            area.work.bottom - area.work.top,
            None,
            None,
            Some(instance),
            None,
        ) {
            Ok(window) => window,
            Err(error) => {
                let _ = UnregisterClassW(class, Some(instance));
                return Err(error.into());
            }
        };
        let result = (|| -> Result<()> {
            if let Some(icon) = &icon {
                application::set_window_icon(window, icon);
            }
            let dpi = GetDpiForWindow(window.0).max(96);
            let model = Model::with_organizer(&host, area, dpi, product.then_some(layout_state))?;
            let state = Rc::new(Window {
                folder_icons: Window::watch_folders(window, &model),
                model: RefCell::new(model),
                host: Rc::new(host),
                busy: Cell::new(false),
                inspect,
                transfer: RefCell::new(None),
                target_cache: Default::default(),
            });
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::as_ptr(&state) as isize);
            if product {
                state.enable_visibility(window, Rc::new(visibility::Session::default()));
            }
            let result = (|| -> Result<()> {
                let _ = ShowWindow(window, if product { SW_SHOWDEFAULT } else { SW_SHOW });
                if !product && !IsWindowVisible(window).as_bool() {
                    SetWindowPos(
                        window,
                        None,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_SHOWWINDOW,
                    )?;
                }
                if !product {
                    let _ = SetForegroundWindow(window);
                    let _ = keys::SetFocus(window.0);
                }
                let _ = UpdateWindow(window);
                state.report();
                let mut message = MSG::default();
                loop {
                    match GetMessageW(&mut message, None, 0, 0).0 {
                        -1 => return Err(windows::core::Error::from_thread().into()),
                        0 => return Ok(()),
                        _ => {
                            let _ = TranslateMessage(&message);
                            DispatchMessageW(&message);
                        }
                    }
                }
            })();
            state.folder_icons.borrow_mut().take();
            // A failing loop still detaches the HWND before its Rust state.
            if IsWindow(Some(window)).as_bool() {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                let _ = DestroyWindow(window);
            }
            result
        })();
        if IsWindow(Some(window)).as_bool() {
            let _ = DestroyWindow(window);
        }
        let _ = UnregisterClassW(class, Some(instance));
        result
    }
}

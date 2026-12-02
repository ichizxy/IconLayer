//! The only bridge between the organized window and native OLE transfers.
use super::*;
use organizer::{BoxId, Command, ContainerForm, ExternalSource, ItemId, TileKey};
use shell::drag_drop::{self, Destination, EntryWitness, PressWitness, Registration, ShellItem};

pub(super) fn restore(
    host: &dyn Host,
    references: &BTreeMap<ItemId, ExternalSource>,
    size: i32,
    ids: &mut Ids,
) -> BTreeMap<ItemId, Entry> {
    let mut resolved = BTreeMap::new();
    for (id, source) in references {
        let attempt = || -> Result<_> {
            let item = drag_drop::resolve(&source.source)?;
            Ok(ShellItem {
                item,
                path: source.source.clone(),
                filesystem: source.filesystem,
            })
        };
        if let Ok(shell) = attempt()
            && let Ok(entry) = host.read_external(shell, size, ids)
            && &entry.identity == id
        {
            resolved.insert(id.clone(), entry);
        }
    }
    resolved
}

pub(super) fn combined(
    mut native: Vec<Entry>,
    cached: &BTreeMap<ItemId, Entry>,
    references: &BTreeMap<ItemId, ExternalSource>,
) -> Vec<Entry> {
    let mut seen: BTreeSet<_> = native.iter().map(|row| row.path.clone()).collect();
    for (id, record) in references {
        if let Some(row) = cached.get(id)
            && row.path == record.source
            && row.external.as_ref().is_some_and(|binding| {
                !binding.filesystem
                    || crate::host::observe_file(&row.path).map(|file| file.key) == binding.file_key
            })
            && seen.insert(row.path.clone())
        {
            native.push(row.clone());
        }
    }
    native
}

fn to_client(window: HWND, position: POINT) -> Option<Point> {
    let mut position = position;
    unsafe { ScreenToClient(window, &mut position) }
        .as_bool()
        .then_some(Point {
            x: position.x,
            y: position.y,
        })
}

enum ReferenceDestination {
    Home(Home),
    Dock(BoxId, Option<TileKey>),
}

#[derive(Clone)]
pub(super) struct ReferenceSource {
    container: BoxId,
    item: ItemId,
    render: usize,
}

pub(super) enum Outbound {
    Reference(ReferenceSource),
    Selection(Vec<usize>),
}

impl Outbound {
    fn ids(&self) -> &[usize] {
        match self {
            Self::Reference(source) => std::slice::from_ref(&source.render),
            Self::Selection(items) => items,
        }
    }
}

impl Model {
    pub(super) fn remember_outbound_press(&mut self) {
        let capture = |entry: &Entry| {
            if let Some(key) = self.ids.displayed_file_key(entry) {
                Some((entry.id, PressWitness::Catalogue(key.clone())))
            } else if entry.path.is_absolute() {
                EntryWitness::read(&entry.path)
                    .ok()
                    .map(|witness| (entry.id, PressWitness::Entry(witness)))
            } else {
                // Namespace-only objects are still eligible for Shell LINK.
                None
            }
        };
        self.outbound_press = if let Some((_, entry)) = self.dock_pressed_source() {
            capture(entry).into_iter().collect()
        } else if let Some(selected) = self.input.pressed_drag_items() {
            self.entries
                .iter()
                .filter(|entry| selected.contains(&entry.id))
                .filter_map(capture)
                .collect()
        } else {
            BTreeMap::new()
        };
    }

    fn managed_location(&self, point: Point) -> Option<Home> {
        self.organizer.as_ref()?;
        if !self.content_visible() {
            return None;
        }
        if !self.profile.grid.bounds.contains(point)
            || self
                .geometry
                .layers
                .chrome
                .iter()
                .any(|r| r.contains(point))
        {
            return None;
        }
        Some(
            self.geometry
                .drop_panel_at(point)
                .map_or(Home::Desktop, |panel| Home::Box(panel.id)),
        )
    }

    pub(super) fn physical_folder_hit(&self, point: Point) -> Option<&Entry> {
        if self.dock_furniture_at(point) {
            return None;
        }
        let id = self.input.hit(&self.hit_layout(), point)?;
        if self.geometry.panel_at(point).is_some() && !self.geometry.boxed(id) {
            // Transparent body may expose the lower file to clicking, but
            // the upper box owns its drop surface. Do not write through it.
            return None;
        }
        self.entries
            .iter()
            .find(|entry| entry.id == id && entry.folder && entry.path.is_absolute())
    }
}

impl Window {
    pub(super) fn bind_transfer(self: &Rc<Self>, window: HWND) -> Result<()> {
        let locate = Rc::downgrade(self);
        let reference = locate.clone();
        let feedback = locate.clone();
        let registered = Registration::new(
            window,
            move |screen, local| {
                locate
                    .upgrade()?
                    .transfer_destination(window, screen, local)
            },
            move |screen, local, items| {
                let Some(state) = reference.upgrade() else {
                    return Ok(false);
                };
                state.reference_drop(window, screen, local, items)
            },
            move |screen| {
                if let Some(state) = feedback.upgrade() {
                    state.ole_motion(window, screen);
                }
            },
        )?;
        *self.transfer.borrow_mut() = Some(registered);
        Ok(())
    }

    pub(super) fn unbind_transfer(&self) {
        // Never run COM DragLeave with the storage or model borrowed.
        let registration = self.transfer.borrow_mut().take();
        if let Some(registration) = registration {
            registration.revoke();
        }
    }

    fn transfer_destination(&self, window: HWND, at: POINT, local: bool) -> Option<Destination> {
        if self.busy.get() && !local {
            return None;
        }
        let point = to_client(window, at)?;
        let model = self.model.try_borrow().ok()?;
        if !model.content_visible() {
            return None;
        }
        let returning_reference = local && model.outbound_reference.is_some();
        if model.dock_destination(point).is_some() {
            return Some(Destination::Reference);
        }
        model.managed_location(point)?;
        let folder = model.physical_folder_hit(point).map(|row| row.path.clone());
        drop(model);
        if let Some(folder) = folder
            && folder.is_dir()
        {
            return self
                .host
                .transfer_item(&folder)
                .ok()
                .map(Destination::Folder);
        }
        (!returning_reference).then_some(Destination::Reference)
    }

    fn reference_drop(
        &self,
        window: HWND,
        at: POINT,
        local: bool,
        items: Vec<ShellItem>,
    ) -> Result<bool> {
        if self.busy.get() && !local {
            return Ok(false);
        }
        let Some(point) = to_client(window, at) else {
            return Ok(false);
        };
        if !matches!(
            self.transfer_destination(window, at, local),
            Some(Destination::Reference)
        ) {
            return Ok(false);
        }
        struct DropGuard<'a>(&'a Cell<bool>, bool);
        impl Drop for DropGuard<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _guard = DropGuard(&self.busy, self.busy.replace(true));
        let returning = if local {
            self.model.borrow().outbound_reference.clone()
        } else {
            None
        };
        let commit = if let Some(source) = returning {
            let mut model = self.model.try_borrow_mut().map_err(|_| "桌面正忙")?;
            // This is our own outgoing IDataObject, not an import. Use the
            // original stable pin to reorder or add another pin, never Place.
            if !matches!(items.as_slice(), [item] if model.entries.iter().any(|entry|
                entry.id == source.render && entry.identity == source.item && entry.path == item.path))
            {
                return Ok(false);
            }
            let Some(command) =
                model.place_reference(source.container, TileKey::Item { item: source.item }, point)
            else {
                return Ok(false);
            };
            model.commit_organizer(command)?
        } else {
            self.commit_references(items, |model| {
                if let Some((id, before)) = model.dock_destination(point) {
                    return Ok(ReferenceDestination::Dock(id, before));
                }
                model
                    .managed_location(point)
                    .map(ReferenceDestination::Home)
                    .ok_or_else(|| "投放位置已改变".into())
            })?
        };
        let published = commit.change.is_some();
        if published {
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
        }
        Ok(published)
    }

    pub(super) fn link_paths(
        &self,
        window: HWND,
        sources: Vec<PathBuf>,
        home: Home,
        base: Option<u64>,
    ) -> Result<organizer::Commit> {
        self.link_paths_to(window, sources, ReferenceDestination::Home(home), base)
    }

    pub(super) fn pin_paths(
        &self,
        window: HWND,
        sources: Vec<PathBuf>,
        id: BoxId,
        before: Option<TileKey>,
        base: Option<u64>,
    ) -> Result<organizer::Commit> {
        self.link_paths_to(
            window,
            sources,
            ReferenceDestination::Dock(id, before),
            base,
        )
    }

    fn link_paths_to(
        &self,
        window: HWND,
        sources: Vec<PathBuf>,
        destination: ReferenceDestination,
        base: Option<u64>,
    ) -> Result<organizer::Commit> {
        use std::os::windows::ffi::OsStringExt;
        use windows::Win32::{
            System::{Com::CoTaskMemFree, SystemServices::SFGAO_FILESYSTEM},
            UI::Shell::{SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH},
        };
        if self.transfer.borrow().is_none() || self.busy.get() || self.model.borrow().tracking() {
            return Err("只有空闲的正式桌面可引入外部引用；普通预览不接受外部来源".into());
        }
        if sources.is_empty() || sources.len() > 128 {
            return Err("一次可添加 1 至 128 个 Shell 项目".into());
        }
        struct Busy<'a>(&'a Cell<bool>);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        self.busy.set(true);
        let _busy = Busy(&self.busy);
        let selected = sources
            .into_iter()
            .map(|source| -> Result<_> {
                if !source.is_absolute() && !source.to_string_lossy().starts_with("::{") {
                    return Err("外部引用需要绝对文件路径或 Shell 解析名称".into());
                }
                let item = drag_drop::resolve(&source)?;
                let filesystem =
                    unsafe { item.GetAttributes(SFGAO_FILESYSTEM)? }.contains(SFGAO_FILESYSTEM);
                let path = unsafe {
                    let value = item.GetDisplayName(if filesystem {
                        SIGDN_FILESYSPATH
                    } else {
                        SIGDN_DESKTOPABSOLUTEPARSING
                    })?;
                    let path = PathBuf::from(std::ffi::OsString::from_wide(value.as_wide()));
                    CoTaskMemFree(Some(value.0.cast()));
                    path
                };
                Ok(ShellItem {
                    item,
                    path,
                    filesystem,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let commit = self.commit_references(selected, |model| {
            let ws = model.organizer.as_ref().ok_or("当前没有收纳图层")?;
            if base.is_some_and(|rev| rev != ws.model.revision()) {
                return Err("布局版本已变；请重新读取快照".into());
            }
            match &destination {
                ReferenceDestination::Home(Home::Box(id))
                    if !model.geometry.panels.iter().any(|panel| panel.id == *id) =>
                {
                    Err("目标盒当前未在画布上放置".into())
                }
                ReferenceDestination::Dock(id, _)
                    if !ws
                        .model
                        .container_view(*id)
                        .is_some_and(|row| row.form == ContainerForm::Dock) =>
                {
                    Err("目标不是 Dock；请重新读取快照".into())
                }
                _ => Ok(destination),
            }
        })?;
        if commit.change.is_some() {
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
        }
        Ok(commit)
    }

    fn commit_references(
        &self,
        items: Vec<ShellItem>,
        locate: impl FnOnce(&Model) -> Result<ReferenceDestination>,
    ) -> Result<organizer::Commit> {
        // Read Shell objects outside window state. A provider can pump messages.
        let (mut ids, size) = {
            let model = self.model.try_borrow().map_err(|_| "桌面正忙")?;
            (model.ids.clone(), model.profile.icon)
        };
        let read = items
            .into_iter()
            .map(|item| self.host.read_external(item, size, &mut ids))
            .collect::<Result<Vec<_>>>()?;
        let mut model = self.model.try_borrow_mut().map_err(|_| "桌面正忙")?;
        let destination = locate(&model)?;
        let mut ordered = Vec::new();
        let mut sources = Vec::new();
        let mut staged = BTreeMap::new();
        for row in read {
            let id = row.identity.clone();
            if ordered.contains(&id) {
                continue;
            }
            if let Some(previous) = model.entries.iter().find(|e| e.path == row.path) {
                if previous.identity != id {
                    return Err("目标路径的项目已变化，请刷新后重试".into());
                }
            } else {
                let binding = row.external.as_ref().ok_or("没有可用的外部 Shell 项目")?;
                sources.push(ExternalSource {
                    id: id.clone(),
                    source: row.path.clone(),
                    filesystem: binding.filesystem,
                });
                staged.insert(id.clone(), row);
            }
            ordered.push(id);
        }
        if ordered.is_empty() {
            return Err("没有可添加的项目".into());
        }
        let command = match destination {
            ReferenceDestination::Home(home) => Command::AttachExternal {
                sources,
                items: ordered,
                home,
            },
            ReferenceDestination::Dock(id, mut before) => {
                if matches!(&before, Some(TileKey::Item {item}) if ordered.contains(item)) {
                    before = None;
                }
                Command::PinItems {
                    id,
                    before,
                    sources,
                    items: ordered,
                }
            }
        };
        let commit = model.commit_layout(command, Some((ids, staged)))?;
        self.host.install_external(&model.entries);
        Ok(commit)
    }

    fn ole_motion(&self, window: HWND, feedback: Option<(POINT, DROPEFFECT)>) {
        let new = feedback
            .and_then(|(screen, effect)| to_client(window, screen).map(|point| (point, effect)));
        if let Ok(mut model) = self.model.try_borrow_mut()
            && model.ole_feedback != new
        {
            model.ole_feedback = new;
            model.sync_dock(window);
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
        }
    }

    pub(super) fn should_transfer(
        &self,
        window: HWND,
        model: &Model,
        point: Point,
        mods: Modifiers,
    ) -> Option<Outbound> {
        if self.transfer.borrow().is_none()
            || self.busy.get()
            || unsafe { keys::GetKeyState(keys::VK_LBUTTON as i32) } >= 0
        {
            return None;
        }
        let reference = model.dock_transfer_source();
        if reference.is_none() {
            model.input.organized_drag(point, model.profile.limits)?;
        }
        let at = screen(window, point);
        let receiver = unsafe { WindowFromPoint(at) };
        let on_other_window = !receiver.is_invalid()
            && receiver != window
            && !unsafe { IsChild(window, receiver) }.as_bool()
            // Our other monitor's desktop layer is not an Explorer target.
            && allow_outbound_release(window, receiver);
        let explicit_folder = (mods.ctrl || mods.shift)
            && model
                .physical_folder_hit(point)
                .is_some_and(|entry| entry.path.is_dir());
        (on_other_window || explicit_folder).then(|| {
            if let Some((container, entry)) = reference {
                return Outbound::Reference(ReferenceSource {
                    container,
                    item: entry.identity.clone(),
                    render: entry.id,
                });
            }
            Outbound::Selection(
                model
                    .visuals
                    .iter()
                    .filter(|row| model.input.selected().contains(&row.item.id))
                    .map(|row| row.item.id)
                    .collect(),
            )
        })
    }

    pub(super) fn start_transfer(&self, window: HWND, source: Outbound) {
        if source.ids().is_empty() || self.busy.replace(true) {
            return;
        }
        let displayed = {
            let mut model = self.model.borrow_mut();
            let mut press = std::mem::take(&mut model.outbound_press);
            model.outbound_reference = match &source {
                Outbound::Reference(item) => Some(item.clone()),
                Outbound::Selection(_) => None,
            };
            let displayed = source
                .ids()
                .iter()
                .map(|id| {
                    let entry = model
                        .entries
                        .iter()
                        .find(|entry| entry.id == *id)
                        .ok_or("拖放源已不在当前桌面")?;
                    Ok((entry.path.clone(), press.remove(id)))
                })
                .collect::<Result<Vec<_>>>();
            model.dock_input(Event::Cancel);
            model.send(Event::Cancel);
            displayed
        };
        unsafe {
            if keys::GetCapture() == window.0 {
                keys::ReleaseCapture();
            }
            let _ = InvalidateRect(Some(window), None, false);
        }
        let result = (|| -> Result<DROPEFFECT> {
            let lease = self
                .transfer
                .borrow()
                .as_ref()
                .ok_or("桌面拖放已关闭")?
                .lease();
            let items = displayed?
                .into_iter()
                .map(|(path, witness)| {
                    drag_drop::DisplayedSource::new(self.host.transfer_item(&path)?, path, witness)
                })
                .collect::<Result<Vec<_>>>()?;
            drag_drop::start_drag(&lease, &items, move || {
                let mut pointer = POINT::default();
                unsafe {
                    GetCursorPos(&mut pointer).is_err()
                        || allow_outbound_release(window, WindowFromPoint(pointer))
                }
            })
        })();
        self.busy.set(false);
        let incomplete = result
            .as_ref()
            .err()
            .and_then(|error| error.downcast_ref::<drag_drop::MoveIncomplete>());
        if let Ok(mut model) = self.model.try_borrow_mut() {
            model.ole_feedback = None;
            model.outbound_reference = None;
            model.last = match &result {
                Ok(effect) => json!({"kind":"external-drag","effect":effect_name(*effect)}),
                Err(error) => {
                    if let Some(issue) = incomplete {
                        json!({"kind":"external-drag", "effect":"unconfirmed", "all_originals_present":issue.all_originals_present,"error":error.to_string()})
                    } else {
                        json!({"kind":"external-drag","effect":"none","error":error.to_string()})
                    }
                }
            };
        }
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        self.report();
        let still_owned = self
            .transfer
            .borrow()
            .as_ref()
            .is_some_and(|registration| registration.lease().valid());
        if let Some(issue) = incomplete
            && still_owned
        {
            let message: Vec<_> = issue.to_string().encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    Some(window),
                    windows::core::PCWSTR(message.as_ptr()),
                    w!("未确认移动"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
    }
}

pub(super) fn allow_outbound_release(source: HWND, receiver: HWND) -> bool {
    receiver == source || !attached::is_own_layer(receiver)
}

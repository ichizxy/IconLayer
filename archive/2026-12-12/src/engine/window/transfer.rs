//! The only bridge between the desktop window and native OLE transfers.
use super::cross_screen::{ScreenGrip, Screens};
use super::desktop_layout::{DragGrip, DropPlan};
use super::*;
use organizer::ItemId;
use shell::drag_drop::{
    self, Destination, DisplayedSource, DragEnd, DropFeedback, DropLocation, EntryWitness,
    NativeKind, NativeTarget, PressWitness, Registration, ShellItem,
};

fn to_client(window: HWND, position: POINT) -> Option<Point> {
    let mut position = position;
    unsafe { ScreenToClient(window, &mut position) }
        .as_bool()
        .then_some(Point {
            x: position.x,
            y: position.y,
        })
}

pub(super) struct Outbound(OutboundKind, Option<ScreenGrip>);

enum OutboundKind {
    Selection(DragGrip),
    // A right drag uses Shell even before leaving the desktop window.
    // Secondary screens also have loose files, but no persistent placement model.
    ShellSelection { ids: Vec<usize>, right: bool },
}

impl OutboundKind {
    fn ids(&self) -> Vec<usize> {
        match self {
            Self::Selection(grip) => grip.rendered_ids().collect(),
            Self::ShellSelection { ids, .. } => ids.clone(),
        }
    }
}

struct LocalItem {
    render: usize,
    stable: ItemId,
    path: PathBuf,
}

pub(super) struct LocalDrag {
    source: OutboundKind,
    screen_grip: Option<ScreenGrip>,
    rows: Vec<LocalItem>,
    displayed: Vec<DisplayedSource>,
}

impl LocalDrag {
    fn sources_current(&self, model: &Model) -> bool {
        self.rows.iter().all(|row| {
            model.entries.iter().any(|entry| {
                entry.id == row.render && entry.identity == row.stable && entry.path == row.path
            })
        })
    }

    fn layout_witnesses(&self) -> BTreeMap<usize, ItemId> {
        self.rows
            .iter()
            .zip(&self.displayed)
            .filter_map(|(row, displayed)| Some((row.render, displayed.layout_witness()?.clone())))
            .collect()
    }

    fn can_recycle(&self, model: &Model, dropping: bool) -> bool {
        let eligible = match &self.source {
            OutboundKind::Selection(grip) => grip.still_owned(&model.geometry),
            OutboundKind::ShellSelection { right: false, .. } => model.workspace.is_none(),
            _ => false,
        };
        eligible
            && self.rows.iter().all(|row| {
                model.entries.iter().any(|entry| {
                    entry.id == row.render
                        && entry.identity == row.stable
                        && entry.path == row.path
                        && entry.path.is_absolute()
                })
            })
            && (!dropping
                || self
                    .displayed
                    .iter()
                    .all(DisplayedSource::file_still_present))
    }

    fn matches_payload(&self, items: &[ShellItem]) -> bool {
        let by_path: BTreeMap<_, _> = items.iter().map(|item| (&item.path, item)).collect();
        items.len() == self.rows.len()
            && by_path.len() == items.len()
            && self.rows.iter().zip(&self.displayed).all(|(row, source)| {
                by_path
                    .get(&row.path)
                    .is_some_and(|returned| source.matches_return(returned))
            })
    }

    fn plan(&self, model: &Model, point: Point) -> DropPlan {
        if !self.sources_current(model) {
            return DropPlan::default();
        }
        match &self.source {
            OutboundKind::Selection(grip) => model.plan_primary_drop(grip, point),
            OutboundKind::ShellSelection { .. } => DropPlan::default(),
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
        self.outbound_press = if let Some(selected) = self.input.pressed_drag_items() {
            self.entries
                .iter()
                .filter(|entry| selected.contains(&entry.id))
                .filter_map(capture)
                .collect()
        } else {
            BTreeMap::new()
        };
    }

    /// Drop only on the painted item, not its empty padding.
    pub(super) fn shell_item_hit(&self, point: Point) -> Option<&Entry> {
        let id = self.input.painted_hit(&self.hit_layout(), point)?;
        self.entries.iter().find(|entry| entry.id == id)
    }
}

pub(super) struct CachedTarget {
    item: windows::Win32::UI::Shell::IShellItem,
    target: Option<NativeTarget>,
}

impl Window {
    // Probe only the hovered item, including negative results, not the
    // whole catalogue or every mouse move. Never call Shell holding the model.
    pub(super) fn native_target(&self, window: HWND, path: &Path) -> Option<NativeTarget> {
        use windows::core::Interface;
        let item = self.host.transfer_item(path).ok()?;
        if let Some(cached) = self.target_cache.borrow().as_ref()
            && cached.item.as_raw() == item.as_raw()
        {
            return cached.target.clone();
        }
        let target = NativeTarget::bind(window, &item).ok();
        self.target_cache.replace(Some(CachedTarget {
            item,
            target: target.clone(),
        }));
        target
    }

    pub(super) fn bind_transfer_at(
        self: &Rc<Self>,
        window: HWND,
        directory: Option<PathBuf>,
    ) -> Result<()> {
        let locate = Rc::downgrade(self);
        let placement = locate.clone();
        let feedback = locate.clone();
        let observer = locate.clone();
        let wallpaper = directory
            .map(|dir| -> Result<_> {
                let mut target = NativeTarget::directory_background(window, &dir)
                    .map_err(|err| format!("无法绑定桌面目录的原生投放接口：{err}"))?;
                let destination = dir.clone();
                target.observe = Some(Rc::new(move |point, items| {
                    let site = observer.upgrade()?.arrival_site(point)?;
                    site.drop_files(&destination, items)
                }));
                Ok((dir, target))
            })
            .transpose()?;
        let mut registered = Registration::new(
            window,
            move |location| locate.upgrade()?.transfer_destination(window, location),
            move |location, items| {
                let Some(state) = placement.upgrade() else {
                    return Ok(false);
                };
                state.placement_drop(window, location, items)
            },
            move |screen| {
                if let Some(state) = feedback.upgrade() {
                    state.ole_motion(window, screen);
                }
            },
        )?;
        registered.wallpaper = wallpaper;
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

    // Peer authorization starts with the OLE layer matching the exact active
    // source object and registration. The current window/model binding must
    // still be the same gesture; a matching path or process alone is not enough.
    fn active_peer(&self, from: HWND, receiver: HWND) -> Option<(Rc<Screens>, Rc<LocalDrag>)> {
        let screens = self.model.try_borrow().ok()?.screens.clone()?;
        let source = screens.outbound_source(from, receiver)?;
        let m = source.model.try_borrow().ok()?;
        let drag = m.outbound_drag.as_ref()?;
        if drag.screen_grip.is_none()
            || !drag.sources_current(&m)
            || !source.transfer.try_borrow().ok()?.as_ref()?.lease().valid()
        {
            return None;
        }
        Some((screens, drag.clone()))
    }

    fn transfer_destination(&self, window: HWND, location: DropLocation) -> Option<Destination> {
        if let Some(from) = location.origin.filter(|&origin| origin != window) {
            let (screens, drag) = self.active_peer(from, window)?;
            let grip = drag.screen_grip.as_ref()?;
            return screens
                .can_offer_outbound(from, window, location.point, grip)
                .then_some(Destination::PeerPlacement);
        }
        if self.busy.get() && !location.local {
            return None;
        }
        let point = to_client(window, location.point)?;
        let model = self.model.try_borrow().ok()?;
        if !model.content_visible()
            || !model.profile.grid.bounds.contains(point)
            || model.over_overflow(point)
        {
            return None;
        }
        let local = model.outbound_drag.clone().filter(|_| location.local);
        let path = model
            .shell_item_hit(point)
            .filter(|row| {
                !local
                    .as_ref()
                    .is_some_and(|drag| drag.rows.iter().any(|src| src.render == row.id))
            })
            .map(|row| row.path.clone());
        let blank = model.shell_item_hit(point).is_none();
        drop(model);
        if let Some(target) = path.and_then(|p| self.native_target(window, &p)) {
            if location.local && target.kind == NativeKind::RecycleBin {
                if !local
                    .as_ref()?
                    .can_recycle(&*self.model.try_borrow().ok()?, location.dropping)
                {
                    return None;
                }
            } else if location.dropping
                && local
                    .as_ref()
                    .is_some_and(|drag| !drag.displayed.iter().all(DisplayedSource::still_present))
            {
                return None;
            }
            return Some(Destination::Native(target));
        }
        let shell_source = local
            .as_ref()
            .is_some_and(|d| matches!(d.source, OutboundKind::ShellSelection { .. }));
        if blank
            && (!location.local || shell_source)
            && let Some((_, target)) = self.transfer.borrow().as_ref()?.wallpaper.clone()
        {
            if location.dropping
                && local
                    .as_ref()
                    .is_some_and(|d| !d.displayed.iter().all(DisplayedSource::still_present))
            {
                return None;
            }
            return Some(Destination::Native(target));
        }
        // Only a drag that originated on this same desktop layer can
        // return to it as a visual move. External data always stays with Shell.
        let model = self.model.try_borrow().ok()?;
        let placing = local.is_some_and(|drag| {
            let plan = drag.plan(&model, point);
            plan.command.is_some() || !plan.preview.frames.is_empty()
        });
        placing.then_some(Destination::Placement)
    }

    fn placement_drop(
        &self,
        window: HWND,
        location: DropLocation,
        items: Vec<ShellItem>,
    ) -> Result<bool> {
        if !location.local {
            return Ok(false);
        }
        let Some(point) = to_client(window, location.point) else {
            return Ok(false);
        };
        if !matches!(
            self.transfer_destination(window, location),
            Some(Destination::Placement)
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
        let commit = {
            let Some(source) = self.model.borrow().outbound_drag.clone() else {
                return Ok(false);
            };
            // An exact-registration token is not enough: revalidate each
            // bound Shell source without holding a model borrow across COM.
            if !source.matches_payload(&items) {
                return Ok(false);
            }
            if self
                .transfer
                .borrow()
                .as_ref()
                .is_none_or(|registration| !registration.lease().valid())
            {
                return Ok(false);
            }
            let mut model = self.model.try_borrow_mut().map_err(|_| "桌面正忙")?;
            if model
                .outbound_drag
                .as_ref()
                .is_none_or(|active| !Rc::ptr_eq(active, &source))
            {
                return Ok(false);
            }
            let Some(command) = source.plan(&model, point).command else {
                return Ok(false);
            };
            model.commit_layout(command)?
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

    fn ole_motion(&self, window: HWND, feedback: Option<DropFeedback>) {
        if feedback.is_none() {
            self.target_cache.take();
        }
        let motion = feedback.and_then(|feedback| {
            to_client(window, feedback.location.point).map(|point| (point, feedback))
        });
        let peer = motion.as_ref().and_then(|(_, feedback)| {
            (!feedback.physical && feedback.effect != DROPEFFECT_NONE)
                .then(|| feedback.location.origin.filter(|&from| from != window))
                .flatten()
        });
        let previous = self
            .model
            .try_borrow()
            .ok()
            .and_then(|m| Some((m.screens.clone()?, m.ole_feedback?.peer?)));
        if let Some((screens, from)) = previous
            && Some(from) != peer
        {
            screens.leave_outbound_peer(from, window);
        }
        if let Some(from) = peer
            && let Some((screens, drag)) = self.active_peer(from, window)
            && let Some((_, feedback)) = &motion
            && let Some(grip) = &drag.screen_grip
            && let Err(error) =
                screens.show_outbound_hover(from, window, feedback.location.point, grip)
        {
            eprintln!("跨屏拖动预览：{error}");
        }
        let Some(mut model) = self.model.try_borrow_mut().ok() else {
            return;
        };
        let new = motion.as_ref().map(|(point, feedback)| OleHover {
            point: *point,
            effect: feedback.effect,
            physical: feedback.physical,
            peer,
        });
        let image_at = motion.as_ref().and_then(|(point, feedback)| {
            (feedback.location.local && feedback.physical).then_some(*point)
        });
        let image_changed = model
            .native_image
            .as_mut()
            .is_some_and(|image| std::mem::replace(&mut image.at, image_at) != image_at);
        let placement = motion.and_then(|(point, feedback)| {
            if !feedback.location.local || feedback.physical {
                return None;
            }
            let plan = model.outbound_drag.as_ref()?.plan(&model, point);
            let preview = plan.preview;
            if feedback.effect == DROPEFFECT_NONE {
                return None;
            }
            (!preview.frames.is_empty()).then_some(preview)
        });
        if image_changed || model.ole_feedback != new || model.ole_placement != placement {
            model.ole_feedback = new;
            model.ole_placement = placement;
            drop(model);
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
        }
    }

    pub(super) fn should_transfer(
        &self,
        window: HWND,
        model: &Model,
        point: Point,
    ) -> Option<(Outbound, Option<PathBuf>)> {
        if self.transfer.borrow().is_none() || self.busy.get() {
            return None;
        }
        if let Some((id, _)) = model.input.right_drag() {
            if unsafe { keys::GetKeyState(keys::VK_RBUTTON as i32) } >= 0
                || !model.input.selected().contains(&id)
            {
                return None;
            }
            return Some((
                Outbound(
                    OutboundKind::ShellSelection {
                        ids: model.input.selected().iter().copied().collect(),
                        right: true,
                    },
                    None,
                ),
                None,
            ));
        }
        if unsafe { keys::GetKeyState(keys::VK_LBUTTON as i32) } >= 0 {
            return None;
        }
        let delta = model.input.organized_drag(point, model.profile.limits)?;
        let at = screen(window, point);
        let receiver = unsafe { WindowFromPoint(at) };
        let on_other_window = !receiver.is_invalid()
            && receiver != window
            && !unsafe { IsChild(window, receiver) }.as_bool()
            // Our other monitor's desktop layer is not an Explorer target.
            && allow_outbound_release(window, receiver);
        let target = if on_other_window {
            None
        } else {
            let row = model.shell_item_hit(point)?;
            if model.input.selected().contains(&row.id) {
                return None;
            }
            Some(row.path.clone())
        };
        let screen_grip = model
            .screens
            .as_ref()
            .and_then(|_| ScreenGrip::capture(model, point, delta));
        let kind = if model.workspace.is_none() {
            OutboundKind::ShellSelection {
                ids: model.input.selected().iter().copied().collect(),
                right: false,
            }
        } else {
            OutboundKind::Selection(model.drag_grip(point, delta)?)
        };
        Some((Outbound(kind, screen_grip), target))
    }

    pub(super) fn start_transfer(&self, window: HWND, outbound: Outbound, on_target: bool) {
        let Outbound(source, screen_grip) = outbound;
        if self.busy.replace(true) {
            return;
        }
        let displayed = {
            let mut model = self.model.borrow_mut();
            let mut press = std::mem::take(&mut model.outbound_press);
            let displayed = source
                .ids()
                .into_iter()
                .map(|id| {
                    let entry = model
                        .entries
                        .iter()
                        .find(|entry| entry.id == id)
                        .ok_or("拖放源已不在当前桌面")?;
                    Ok((
                        LocalItem {
                            render: id,
                            stable: entry.identity.clone(),
                            path: entry.path.clone(),
                        },
                        press.remove(&id),
                    ))
                })
                .collect::<Result<Vec<_>>>();
            // Seed the first native frame before capture is released: Shell may
            // pump WM_PAINT while preparing the data object, before DragEnter.
            model.native_image = match &source {
                OutboundKind::Selection(grip) => {
                    Some(grip.native_image(model.pointer.filter(|_| on_target)))
                }
                OutboundKind::ShellSelection { .. } => None,
            };
            model.send(Event::Cancel);
            displayed
        };
        unsafe {
            if keys::GetCapture() == window.0 {
                keys::ReleaseCapture();
            }
            let _ = InvalidateRect(Some(window), None, false);
        }
        enum Finished {
            Native(DROPEFFECT),
            Desktop,
        }
        let result = (|| -> Result<Finished> {
            let lease = self
                .transfer
                .borrow()
                .as_ref()
                .ok_or("桌面拖放已关闭")?
                .lease();
            let mut rows = Vec::new();
            let mut items = Vec::new();
            for (row, witness) in displayed? {
                items.push(DisplayedSource::new(
                    self.host.transfer_item(&row.path)?,
                    row.path.clone(),
                    witness,
                )?);
                rows.push(row);
            }
            let right = matches!(source, OutboundKind::ShellSelection { right: true, .. });
            let local = Rc::new(LocalDrag {
                source,
                screen_grip,
                rows,
                displayed: items,
            });
            let screens = self.model.borrow().screens.clone();
            self.model.borrow_mut().outbound_drag = Some(local.clone());

            // On a peer release deliberately cancel the OLE transaction. Its
            // last DragOver may belong to a different HWND, and it must never
            // send a MOVE/copy to that stale target. Save the actual release
            // point and use the normal desktop engine only after OLE unwinds.
            let peer_release = Rc::new(Cell::new(None));
            let pending = peer_release.clone();
            let can_cross = local.screen_grip.is_some();
            let feedback_screens = screens.clone();
            let outcome = drag_drop::start_drag_button(
                &lease,
                &local.displayed,
                right,
                move || {
                    let Some((pointer, receiver)) = release_site() else {
                        return true;
                    };
                    if allow_outbound_release(window, receiver) {
                        return true;
                    }
                    if can_cross {
                        pending.set(Some((receiver, pointer)));
                    }
                    false
                },
                move |effect| {
                    if effect != DROPEFFECT_LINK
                        || !feedback_screens
                            .as_ref()
                            .is_some_and(|s| s.dragging_from(window))
                    {
                        return false;
                    }
                    if let Ok(cursor) = unsafe { LoadCursorW(None, IDC_ARROW) } {
                        unsafe {
                            SetCursor(Some(cursor));
                        }
                        true
                    } else {
                        false
                    }
                },
            );
            let finishing = (|| -> Result<Finished> {
                match outcome? {
                    DragEnd::Native(effect) => return Ok(Finished::Native(effect)),
                    DragEnd::Cancelled => {}
                }
                let (Some((receiver, pointer)), Some(screens), Some(grip)) =
                    (peer_release.get(), &screens, local.screen_grip.as_ref())
                else {
                    return Ok(Finished::Native(DROPEFFECT_NONE));
                };
                if !lease.valid() || !local.displayed.iter().all(DisplayedSource::still_present) {
                    return Ok(Finished::Native(DROPEFFECT_NONE));
                }
                let current = self.model.try_borrow().ok().is_some_and(|m| {
                    m.outbound_drag
                        .as_ref()
                        .is_some_and(|active| Rc::ptr_eq(active, &local))
                        && local.sources_current(&m)
                });
                if current
                    && screens.commit_outbound(
                        window,
                        receiver,
                        pointer,
                        grip,
                        &local.layout_witnesses(),
                        || {
                            lease.valid()
                                && local.displayed.iter().all(DisplayedSource::still_present)
                        },
                    )?
                {
                    Ok(Finished::Desktop)
                } else {
                    Ok(Finished::Native(DROPEFFECT_NONE))
                }
            })();
            if let Some(screens) = screens {
                screens.clear_outbound(window);
            }
            finishing
        })();
        self.target_cache.take();
        self.busy.set(false);
        let incomplete = result
            .as_ref()
            .err()
            .and_then(|error| error.downcast_ref::<drag_drop::MoveIncomplete>());
        if let Ok(mut model) = self.model.try_borrow_mut() {
            model.ole_feedback = None;
            model.ole_placement = None;
            model.outbound_drag = None;
            model.native_image = None;
            model.last = match &result {
                Ok(Finished::Desktop) => json!({"kind":"cross-screen-drop"}),
                Ok(Finished::Native(effect)) => {
                    json!({"kind":"external-drag","effect":effect_name(*effect)})
                }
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

#[cfg(test)]
thread_local! {
    pub(super) static RELEASE_POINT: Cell<Option<POINT>> = const { Cell::new(None) };
}

fn release_site() -> Option<(POINT, HWND)> {
    #[cfg(test)]
    if let Some(point) = RELEASE_POINT.get() {
        return Some((point, unsafe { WindowFromPoint(point) }));
    }
    let mut point = POINT::default();
    unsafe {
        GetCursorPos(&mut point).ok()?;
        Some((point, WindowFromPoint(point)))
    }
}

pub(super) fn allow_outbound_release(source: HWND, receiver: HWND) -> bool {
    receiver == source || !attached::is_own_layer(receiver)
}

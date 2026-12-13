//! Desktop placement, hit layers and layout persistence.
use super::*;
use organizer::{
    CatalogItem, Command, DesktopPixels, DesktopPlacement, DesktopPlacementMode, ItemId,
    LayoutState, Position, Snapshot,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Write},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "desktop_layout/desktop_arrangement.rs"]
mod desktop_arrangement;
pub(super) use desktop_arrangement::grid_slots;

pub(super) const LAYOUT_FILE: &str = "desktop-layout.json";
pub(super) const LEGACY_FILE: &str = "organizer-layout.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedLayout {
    version: u32,
    layout: LayoutState,
}

pub(super) struct Workspace {
    pub(super) model: Organizer,
    store: Option<PathBuf>,
    _lock: Option<File>,
    migrated: bool,
    pub(super) art: super::appearance::Store,
}

impl Workspace {
    pub(super) fn load(
        entries: &[Entry],
        store: Option<PathBuf>,
        native_placement: crate::desktop::NativePlacement,
        legacy_store: Option<&Path>,
    ) -> Result<Self> {
        let lock = store
            .as_ref()
            .map(|file| -> Result<File> {
                use windows::Win32::Storage::FileSystem::{
                    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                };
                let parent = file.parent().ok_or("桌面布局缺少保存目录")?;
                fs::create_dir_all(parent)?;
                // An exclusive writer survives the atomic replacement of the JSON.
                // The empty lock file is not removed, avoiding two concurrent owners.
                let lockfile = file.with_extension("lock");
                Ok(OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .share_mode(FILE_SHARE_READ.0)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                    .open(lockfile)
                    .map_err(|e| format!("布局可能在另一预览中使用：{e}"))?)
            })
            .transpose()?;
        let mut migrated = false;
        let layout = match store.as_ref().map(fs::read).transpose() {
            Ok(Some(bytes)) => {
                let file: SavedLayout =
                    serde_json::from_slice(&bytes).map_err(|e| format!("读取桌面布局：{e}"))?;
                if file.version != 1 {
                    return Err("不支持此桌面布局版本".into());
                }
                file.layout
            }
            Ok(None) => LayoutState::default(),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                match legacy_store.map(load_legacy).transpose()?.flatten() {
                    Some(layout) => {
                        migrated = true;
                        layout
                    }
                    None => native_placement.initial_layout(),
                }
            }
            Err(error) => return Err(format!("读取桌面布局：{error}").into()),
        };
        let art = super::appearance::Store::new(store.as_deref());
        let model = Organizer::from_layout(catalogue(entries), layout)?;
        if let Some(legacy) = legacy_store.filter(|_| migrated) {
            art.import_legacy(legacy, model.layout().icon_paths())?;
        }
        art.sweep_on_open(|path| model.layout().references_icon(path));
        Ok(Self {
            model,
            store,
            _lock: lock,
            migrated,
            art,
        })
    }

    pub(super) fn save(&self, candidate: &Organizer) -> Result<()> {
        if let Some(write) = self.pending_save(candidate)? {
            write.write()?;
        }
        Ok(())
    }

    pub(super) fn pending_save(&self, candidate: &Organizer) -> Result<Option<StateWrite>> {
        let Some(target) = &self.store else {
            return Ok(None);
        };
        let bytes = serde_json::to_vec_pretty(&SavedLayout {
            version: 1,
            layout: candidate.layout().clone(),
        })?;
        Ok(Some(StateWrite::new(target, bytes)))
    }

    pub(super) fn write_atomic(target: &Path, bytes: &[u8]) -> Result<()> {
        StagedWrite::new(target, bytes)?.replace()
    }

    pub(super) fn finish_migration(&self) -> Result<()> {
        if self.migrated {
            self.save_mode_if_new(&self.model)?;
        }
        Ok(())
    }

    pub(super) fn save_mode_if_new(&self, candidate: &Organizer) -> Result<()> {
        if let Some(target) = &self.store
            && !target.try_exists()?
        {
            self.save(candidate)?;
        }
        Ok(())
    }
}

pub(super) struct StateWrite {
    target: PathBuf,
    bytes: Vec<u8>,
}

impl StateWrite {
    pub(super) fn new(target: &Path, bytes: Vec<u8>) -> Self {
        Self {
            target: target.to_owned(),
            bytes,
        }
    }

    pub(super) fn write(self) -> Result<()> {
        Workspace::write_atomic(&self.target, &self.bytes)
    }

    /// An ordinary write failure must not leave one half of a crossing on
    /// disk. Prepare data and rollback copies before replacing any state.
    pub(super) fn write_crossing(writes: Vec<Self>) -> Result<()> {
        let mut files = writes
            .into_iter()
            .map(|write| {
                let previous = match fs::symlink_metadata(&write.target) {
                    Ok(meta) if meta.is_file() => {
                        let bytes = fs::read(&write.target)?;
                        Some(StagedWrite::new(&write.target, &bytes)?)
                    }
                    Ok(_) => {
                        return Err(
                            format!("桌面布局路径不是文件：{}", write.target.display()).into()
                        );
                    }
                    Err(error) if error.kind() == ErrorKind::NotFound => None,
                    Err(error) => return Err(error.into()),
                };
                let next = StagedWrite::new(&write.target, &write.bytes)?;
                Ok((next, previous))
            })
            .collect::<Result<Vec<_>>>()?;
        for i in 0..files.len() {
            if let Err(error) = files[i].0.replace() {
                let mut problems = Vec::new();
                for (published, previous) in files[..i].iter_mut().rev() {
                    let restored = match previous {
                        Some(restore) => restore.replace(),
                        None => fs::remove_file(&published.target).map_err(Into::into),
                    };
                    if let Err(failure) = restored {
                        let retained = previous
                            .as_mut()
                            .and_then(|restore| restore.temporary.take());
                        problems.push(format!(
                            "{}：{failure}{}",
                            published.target.display(),
                            retained.map_or_else(String::new, |file| format!(
                                "（恢复副本：{}）",
                                file.display()
                            ))
                        ));
                    }
                }
                return if problems.is_empty() {
                    Err(error)
                } else {
                    Err(format!("{error}；回滚失败：{}", problems.join("；")).into())
                };
            }
        }
        Ok(())
    }
}

struct StagedWrite {
    target: PathBuf,
    temporary: Option<PathBuf>,
}

impl StagedWrite {
    fn new(target: &Path, bytes: &[u8]) -> Result<Self> {
        let parent = target.parent().ok_or("布局没有保存目录")?;
        fs::create_dir_all(parent)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (temporary, mut file) = loop {
            let count = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("layout-{}-{count}.tmp", std::process::id()));
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(file) => break (path, file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("保存桌面布局：{error}").into()),
            }
        };
        let staged = Self {
            target: target.to_owned(),
            temporary: Some(temporary),
        };
        let flushed = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        flushed.map_err(|error| format!("保存桌面布局：{error}"))?;
        Ok(staged)
    }

    fn replace(&mut self) -> Result<()> {
        if let Some(from) = &self.temporary {
            fs::rename(from, &self.target)
                .map_err(|error| format!("保存桌面布局 {}：{error}", self.target.display()))?;
            self.temporary = None;
        }
        Ok(())
    }
}

impl Drop for StagedWrite {
    fn drop(&mut self) {
        if let Some(temporary) = &self.temporary {
            let _ = fs::remove_file(temporary);
        }
    }
}

fn load_legacy(path: &Path) -> Result<Option<LayoutState>> {
    #[derive(Deserialize)]
    struct Legacy {
        version: u32,
        layout: Value,
    }
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读取旧桌面布局：{error}").into()),
    };
    let state: Legacy = serde_json::from_slice(&bytes)?;
    if state.version != 1 {
        return Err("无法导入此旧桌面布局版本".into());
    }
    Ok(Some(LayoutState::from_legacy_json(state.layout)?))
}

pub(super) fn catalogue<'a>(
    entries: impl IntoIterator<Item = &'a Entry> + 'a,
) -> impl Iterator<Item = CatalogItem> + 'a {
    entries.into_iter().map(|entry| CatalogItem {
        id: entry.identity.clone(),
        label: entry.name.clone(),
        source: entry.path.clone(),
    })
}

#[derive(Default)]
pub(crate) struct Geometry {
    pub(crate) overflow_control: Option<Rect>,
    pub(crate) overflow_label: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout>,
    pub(crate) layers: crate::input::LayerMask,
    displaced_native: BTreeMap<usize, Position>,
    native_anchors: BTreeMap<usize, Point>,
    native_order: BTreeMap<usize, usize>,
    pub(super) desktop_mode: DesktopPlacementMode,
    pub(crate) overflow: Vec<usize>,
    grid_stack_hidden: Vec<usize>,
    pub(super) identities: BTreeMap<usize, ItemId>,
}

pub(super) struct BaseGrid<'a> {
    pub(super) positions: &'a BTreeMap<usize, Point>,
    pub(super) native_anchors: BTreeMap<usize, Point>,
    pub(super) slots: &'a [Point],
}

#[derive(Default)]
pub(super) struct DropPlan {
    pub(super) command: Option<Command>,
    pub(super) preview: PlacementPreview,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct PlacementPreview {
    pub(crate) pointer_drag: Option<DesktopDrag>,
    pub(crate) frames: Vec<Rect>,
    pub(crate) dragged_ids: Vec<usize>,
    pub(crate) displaced: Vec<DesktopShift>,
    pub(crate) stacked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct DesktopDrag {
    pub(crate) delta: Point,
    pub(crate) guide: Option<Rect>,
}

#[derive(Clone, Copy)]
enum DesktopAim {
    Pointer { hit: Option<usize> },
    Position,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DesktopShift {
    pub(crate) render: usize,
    pub(crate) item: ItemId,
    pub(crate) rect: Rect,
}

#[derive(Clone)]
pub(super) struct DragGrip {
    origin: Point,
    items: Vec<GrabbedItem>,
    anchor: usize,
}

/// Source pixels follow the press even when Shell owns the destination.
pub(super) struct NativeDragImage {
    origin: Point,
    ids: Vec<usize>,
    pub(super) at: Option<Point>,
}

impl NativeDragImage {
    pub(super) fn visible(&self) -> Option<(Point, &[usize])> {
        let at = self.at?;
        Some((
            Point {
                x: at.x - self.origin.x,
                y: at.y - self.origin.y,
            },
            &self.ids,
        ))
    }
}

#[derive(Clone)]
struct GrabbedItem {
    render: usize,
    identity: ItemId,
    cell: Point,
    desktop_rank: usize,
}

impl DragGrip {
    fn anchor(&self) -> &GrabbedItem {
        &self.items[self.anchor]
    }

    pub(super) fn rendered_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.items.iter().map(|item| item.render)
    }

    pub(super) fn still_owned(&self, geometry: &Geometry) -> bool {
        self.items
            .iter()
            .all(|item| geometry.identities.get(&item.render) == Some(&item.identity))
    }

    pub(super) fn native_image(&self, at: Option<Point>) -> NativeDragImage {
        NativeDragImage {
            origin: self.origin,
            ids: self
                .desktop_order()
                .into_iter()
                .map(|i| self.items[i].render)
                .collect(),
            at,
        }
    }

    // The grab anchor changes the translation, not the order of overlapping items.
    fn desktop_order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.items.len()).collect();
        order.sort_by_key(|&i| self.items[i].desktop_rank);
        order
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PlacementError {
    Unavailable,
    Occupied,
}

impl std::fmt::Display for PlacementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => "目标位置被占用或超出桌面工作区",
            Self::Occupied => "目标位置已被其他桌面项目占用",
        })
    }
}

impl std::error::Error for PlacementError {}

fn rect(left: i32, top: i32, width: i32, height: i32) -> Rect {
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}
const SNAP: i32 = 8;

fn dip(v: i32, dpi: u32) -> i32 {
    ((i64::from(v).max(0) * 96 + i64::from(dpi) / 2) / i64::from(dpi)) as i32
}

fn physical(p: &Profile, value: Position) -> Point {
    measured(
        p,
        DesktopPixels {
            x: value.x,
            y: value.y,
            dpi: 96,
        },
    )
}

fn measured(p: &Profile, value: DesktopPixels) -> Point {
    let scale = |v: i32| {
        let n = i64::from(v) * i64::from(p.dpi);
        let den = i64::from(value.dpi);
        let rounded = n.signum() * ((n.abs() + den / 2) / den);
        rounded.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    Point {
        x: scale(value.x),
        y: scale(value.y),
    }
}

fn logical(p: &Profile, value: Point) -> Position {
    Position {
        x: dip(value.x, p.dpi),
        y: dip(value.y, p.dpi),
    }
}

fn loose_footprint(p: &Profile, cell: Point) -> Rect {
    rect(cell.x, cell.y, p.grid.step.x, p.grid.step.y)
}

impl Geometry {
    pub(super) fn arrange(
        profile: &Profile,
        text: &Text,
        entries: &[Entry],
        snapshot: &Snapshot,
        base: BaseGrid<'_>,
        current: &[Visual],
    ) -> Result<(Self, BTreeMap<usize, Point>)> {
        let p = profile;
        let usable = p.grid.bounds;
        let geometry_ids: BTreeMap<_, _> = entries
            .iter()
            .map(|row| (row.id, row.identity.clone()))
            .collect();
        let mut geometry = Self {
            native_anchors: base.native_anchors,
            native_order: entries
                .iter()
                .filter_map(|entry| Some((entry.id, entry.native_order?)))
                .collect(),
            desktop_mode: snapshot.desktop_placement_mode,
            identities: geometry_ids,
            ..Self::default()
        };
        let mut positions = BTreeMap::new();
        let by_item: BTreeMap<_, _> = entries
            .iter()
            .map(|entry| (&entry.identity, entry))
            .collect();
        let mut occupied = Vec::new();
        let mut explicit = Vec::new();
        let mut deferred = Vec::new();
        let mut loose: Vec<_> = snapshot.items.iter().collect();
        let visible: BTreeSet<_> = current.iter().map(|visual| visual.item.id).collect();
        loose.sort_by_key(|item| {
            (
                item.position.is_none(),
                !visible.contains(&by_item[&item.item.id].id),
            )
        });
        for item in loose {
            let id = by_item[&item.item.id].id;
            let old = base.positions.get(&id).copied();
            let precise = item.desktop_pixels.is_some();
            let preferred = item
                .desktop_pixels
                .map(|value| measured(p, value))
                .or_else(|| item.position.map(|xy| physical(p, xy)))
                .or(old)
                .unwrap_or(p.grid.origin);
            let tile = loose_footprint(p, preferred);
            let fits = precise
                || !explicit
                    .iter()
                    .any(|existing: &Rect| existing.intersection(tile).is_some());
            let wholly_visible = tile.intersection(usable) == Some(tile);
            let drawable = precise
                && Visual::icon_rect(preferred, p)
                    .intersection(usable)
                    .is_some();
            if fits
                && (old.is_some() || item.position.is_some())
                && (item.position.is_none() || wholly_visible || drawable)
            {
                positions.insert(id, preferred);
                occupied.push(tile);
                if item.position.is_some() && !precise {
                    explicit.push(tile);
                }
            } else {
                // Only remember a native anchor that actually lost to an
                // explicit desktop placement; overflow and clipped saved
                // positions do not become permanent preferences.
                let displaced = !fits && old.is_some() && item.position.is_none();
                deferred.push((id, preferred, displaced));
            }
        }
        for (id, preferred, displaced) in deferred {
            let representable = |cell| {
                // First show the same pixel that can be durably represented
                // as a 96-DPI anchor, not a neighboring pixel after restart.
                if displaced {
                    physical(p, logical(p, cell))
                } else {
                    cell
                }
            };
            let available = |cell| {
                let tile = loose_footprint(p, cell);
                tile.intersection(usable) == Some(tile)
                    && !occupied
                        .iter()
                        .any(|existing| existing.intersection(tile).is_some())
            };
            let best = base
                .slots
                .iter()
                .copied()
                .map(representable)
                .filter(|&cell| available(cell))
                .min_by_key(|cell| {
                    let x = i64::from(cell.x - preferred.x);
                    let y = i64::from(cell.y - preferred.y);
                    (x * x + y * y, cell.y, cell.x)
                })
                .or_else(|| {
                    let step = p.px(SNAP) as usize;
                    (usable.top..usable.bottom - p.grid.step.y + 1)
                        .step_by(step)
                        .flat_map(|y| {
                            (usable.left..usable.right - p.grid.step.x + 1)
                                .step_by(step)
                                .map(move |x| Point { x, y })
                        })
                        .map(representable)
                        .find(|&cell| available(cell))
                });
            let Some(best) = best else {
                geometry.overflow.push(id);
                continue;
            };
            positions.insert(id, best);
            if displaced {
                geometry.displaced_native.insert(id, logical(p, best));
            }
            occupied.push(loose_footprint(p, best));
        }
        geometry.layers.desktop_stack = snapshot
            .desktop_stack
            .iter()
            .enumerate()
            .filter_map(|(rank, item)| {
                let entry = by_item.get(item)?;
                Some((entry.id, rank + 1))
            })
            .collect();
        if !snapshot.desktop_grid_stack.is_empty() {
            let mut marked = BTreeMap::new();
            for item in &snapshot.desktop_grid_stack {
                if let Some(entry) = by_item.get(item)
                    && let Some(cell) = positions.get(&entry.id)
                {
                    marked
                        .entry((cell.x, cell.y))
                        .or_insert_with(Vec::new)
                        .push(entry.id);
                }
            }
            for (cell, members) in marked {
                if members.len() < 2 {
                    continue;
                }
                let front = positions
                    .iter()
                    .filter(|(_, point)| (point.x, point.y) == cell)
                    .max_by_key(|&(&id, _)| {
                        geometry.layers.desktop_stack.get(&id).copied().unwrap_or(0)
                    })
                    .map(|(&id, _)| id);
                geometry
                    .grid_stack_hidden
                    .extend(members.into_iter().filter(|id| Some(*id) != front));
            }
        }
        if geometry.has_overflow() {
            let n = geometry.overflow.len() + geometry.grid_stack_hidden.len();
            let pad = p.px(8);
            let edge = p.px(36);
            let count = if n > 99 {
                "99+".to_owned()
            } else {
                n.to_string()
            };
            geometry.overflow_label = Some(text.control_label(&count, p.px(28), p)?);
            geometry.overflow_control = Some(rect(
                usable.left + pad,
                usable.bottom - pad - edge,
                edge,
                edge,
            ));
            geometry.layers.chrome.extend(geometry.overflow_control);
        }
        Ok((geometry, positions))
    }

    fn capture_grip(
        &self,
        visuals: &[Visual],
        selected: &BTreeSet<usize>,
        anchor_render: usize,
        origin: Point,
    ) -> Option<DragGrip> {
        let mut items: Vec<_> = visuals
            .iter()
            .filter_map(|visual| {
                let render = visual.item.id;
                let identity = self.identities.get(&render)?;
                selected.contains(&render).then(|| GrabbedItem {
                    render,
                    identity: identity.clone(),
                    cell: visual.item.cell,
                    desktop_rank: self.layers.desktop_stack.get(&render).copied().unwrap_or(0),
                })
            })
            .collect();
        items.sort_by_key(|item| (item.cell.y, item.cell.x));
        let anchor = items.iter().position(|item| item.render == anchor_render)?;
        (items.len() == selected.len()).then_some(DragGrip {
            origin,
            items,
            anchor,
        })
    }

    fn unchanged_grip(profile: &Profile, grip: &DragGrip) -> DropPlan {
        let order = grip.desktop_order();
        DropPlan {
            preview: PlacementPreview {
                frames: order
                    .iter()
                    .map(|&i| loose_footprint(profile, grip.items[i].cell))
                    .collect(),
                dragged_ids: order.into_iter().map(|i| grip.items[i].render).collect(),
                ..PlacementPreview::default()
            },
            ..DropPlan::default()
        }
    }

    fn native_return(
        &self,
        grip: &DragGrip,
        delta: Point,
        profile: &Profile,
    ) -> Option<Vec<Point>> {
        let anchor = grip.anchor();
        let native = self.native_anchors.get(&anchor.render)?;
        let shift = Point {
            x: native.x - anchor.cell.x,
            y: native.y - anchor.cell.y,
        };
        let reach = profile.px(SNAP) / 2;
        if (shift.x - delta.x).abs() > reach || (shift.y - delta.y).abs() > reach {
            return None;
        }
        // Any difference between members must be explainable by integer-DIP
        // projection, not a nearby unrelated arrangement of the group.
        let rounding = profile.px(1);
        grip.items
            .iter()
            .map(|item| {
                let native = *self.native_anchors.get(&item.render)?;
                ((native.x - item.cell.x - shift.x).abs() <= rounding
                    && (native.y - item.cell.y - shift.y).abs() <= rounding)
                    .then_some(native)
            })
            .collect()
    }

    pub(super) fn has_overflow(&self) -> bool {
        !self.overflow.is_empty() || !self.grid_stack_hidden.is_empty()
    }

    pub(super) fn inspect(&self) -> Value {
        let items = |ids: &[usize]| {
            ids.iter()
                .filter_map(|id| self.identities.get(id))
                .collect::<Vec<_>>()
        };
        json!({"offscreen": items(&self.overflow), "stacked": items(&self.grid_stack_hidden),
            "button": self.overflow_control.map(|r| [r.left,r.top,r.right,r.bottom])})
    }
}
impl Model {
    pub(super) fn commit_layout(&mut self, command: Command) -> Result<organizer::Commit> {
        let workspace = self
            .workspace
            .as_ref()
            .ok_or("摆放设置只在主显示器或预览中可用")?;
        let command = match command {
            Command::MoveDesktopItems { items, position } => {
                if items.is_empty()
                    || !(0..32768).contains(&position.x)
                    || !(0..32768).contains(&position.y)
                {
                    return Err(organizer::ModelError::InvalidPlacement.into());
                }
                let selected: BTreeSet<_> = items
                    .iter()
                    .filter_map(|id| {
                        self.entries
                            .iter()
                            .find(|row| &row.identity == id)
                            .map(|row| row.id)
                    })
                    .collect();
                if selected.len() != items.len() {
                    return Err(organizer::ModelError::InvalidPlacement.into());
                }
                let anchor = self
                    .entries
                    .iter()
                    .find(|entry| entry.identity == items[0])
                    .ok_or(organizer::ModelError::InvalidPlacement)?;
                let grip = self
                    .geometry
                    .capture_grip(&self.visuals, &selected, anchor.id, Point::default())
                    .ok_or(PlacementError::Unavailable)?;
                let from = grip.anchor().cell;
                let at = physical(&self.profile, position);
                let delta = Point {
                    x: at.x - from.x,
                    y: at.y - from.y,
                };
                let Some(command) = self
                    .geometry
                    .plan_desktop(
                        &self.profile,
                        &self.visuals,
                        &grip,
                        delta,
                        DesktopAim::Position,
                    )
                    .command
                else {
                    return Ok(organizer::Commit {
                        revision: workspace.model.revision(),
                        change: None,
                    });
                };
                command
            }
            command => command,
        };
        let legacy_exact = matches!(&command, Command::SetDesktopPositions { .. });
        let mut moving = BTreeSet::new();
        let mut exact_positions = Vec::new();
        match &command {
            Command::SetDesktopPositions { items } => {
                moving.extend(items.iter().map(|row| row.item.clone()));
                exact_positions.extend(items.iter().filter_map(|row| {
                    row.position
                        .map(|at| (row.item.clone(), physical(&self.profile, at)))
                }));
            }
            Command::PlaceDesktopItems { items, .. } => {
                for row in items {
                    moving.insert(row.item.clone());
                    exact_positions.push((row.item.clone(), measured(&self.profile, row.pixels)));
                }
            }
            _ => {}
        }
        let preserve_desktop = !exact_positions.is_empty();
        let selects_desktop_mode = matches!(&command, Command::SetDesktopPlacementMode { .. });
        let mut candidate = workspace.model.clone();
        let commit = candidate.apply(command)?;
        if commit.change.is_some() {
            if legacy_exact
                && exact_positions.iter().any(|(_, point)| {
                    self.visuals.iter().any(|visual| {
                        self.geometry
                            .identities
                            .get(&visual.item.id)
                            .is_some_and(|item| {
                                !moving.contains(item)
                                    && loose_footprint(&self.profile, *point)
                                        .intersection(loose_footprint(
                                            &self.profile,
                                            visual.item.cell,
                                        ))
                                        .is_some()
                            })
                    })
                })
            {
                return Err(PlacementError::Occupied.into());
            }
            let mut projection = self.project(&self.entries, Some(&candidate))?;
            let moved_by_projection = |projection: &Projection| {
                let after: BTreeMap<_, _> = projection
                    .visuals
                    .iter()
                    .map(|v| (v.item.id, v.item.cell))
                    .collect();
                self.visuals
                    .iter()
                    .filter_map(|before| {
                        let id = before.item.id;
                        let item = self.geometry.identities.get(&id)?;
                        (!moving.contains(item) && after.get(&id) != Some(&before.item.cell))
                            .then_some((id, item))
                    })
                    .collect::<Vec<_>>()
            };
            if preserve_desktop {
                let anchors: Vec<_> = moved_by_projection(&projection)
                    .into_iter()
                    .filter_map(|(id, item)| {
                        self.geometry
                            .displaced_native
                            .get(&id)
                            .map(|&cell| (item.clone(), cell))
                    })
                    .collect();
                if !anchors.is_empty() {
                    candidate.retain_placement_anchors(&anchors)?;
                    projection = self.project(&self.entries, Some(&candidate))?;
                }
            }
            if exact_positions.iter().any(|(item, wanted)| {
                !projection.visuals.iter().any(|v| {
                    v.item.cell == *wanted
                        && projection.geometry.identities.get(&v.item.id) == Some(item)
                })
            }) {
                return Err(PlacementError::Unavailable.into());
            }
            if preserve_desktop && !moved_by_projection(&projection).is_empty() {
                return Err(PlacementError::Occupied.into());
            }

            // Publish only after both the model and its projected coordinates validate.
            candidate.remember_origins(self.ids.origins(&self.entries));
            workspace.save(&candidate)?;
            self.workspace.as_mut().unwrap().model = candidate;
            self.install(projection);
        } else if selects_desktop_mode {
            workspace.save_mode_if_new(&candidate)?;
        }
        self.last = json!({"kind":"layout","commit":commit});
        Ok(commit)
    }

    pub(super) fn drag_grip(&self, point: Point, delta: Point) -> Option<DragGrip> {
        self.geometry.capture_grip(
            &self.visuals,
            self.input.selected(),
            self.input.pressed_drag_item()?,
            Point {
                x: point.x - delta.x,
                y: point.y - delta.y,
            },
        )
    }

    pub(super) fn plan_primary_drop(&self, grip: &DragGrip, point: Point) -> DropPlan {
        if !grip.still_owned(&self.geometry) {
            return DropPlan::default();
        }
        if point != grip.origin
            && (!self.profile.grid.bounds.contains(point) || self.over_overflow(point))
        {
            return DropPlan::default();
        }
        let pointed_icon = self.input.painted_hit(&self.hit_layout(), point);
        let mut plan = self.geometry.plan_desktop(
            &self.profile,
            &self.visuals,
            grip,
            Point {
                x: point.x - grip.origin.x,
                y: point.y - grip.origin.y,
            },
            DesktopAim::Pointer { hit: pointed_icon },
        );
        let preview = &mut plan.preview;
        if let Some(index) = preview
            .dragged_ids
            .iter()
            .position(|&id| id == grip.anchor().render)
        {
            preview.pointer_drag = Some(DesktopDrag {
                delta: Point {
                    x: point.x - grip.origin.x,
                    y: point.y - grip.origin.y,
                },
                guide: (self.geometry.desktop_mode == DesktopPlacementMode::Grid)
                    .then(|| preview.frames[index]),
            });
        }
        plan
    }

    pub(super) fn placement_preview(&self) -> Option<PlacementPreview> {
        self.workspace.as_ref()?;
        if let Some(preview) = &self.ole_placement {
            return Some(preview.clone());
        }
        let at = self.pointer?;
        let drag = self.input.drag()?;
        if self.use_shell_folder(at) {
            return None;
        }
        let grip = self.drag_grip(at, drag.delta)?;
        Some(self.plan_primary_drop(&grip, at).preview)
    }

    pub(super) fn use_shell_folder(&self, at: Point) -> bool {
        self.shell_folder_at(at, self.input.selected()).is_some()
    }

    // The preview passes drops on fixture folders to Shell.
    pub(super) fn shell_folder_at(&self, at: Point, sources: &BTreeSet<usize>) -> Option<usize> {
        if self.live || sources.is_empty() || self.over_overflow(at) {
            return None;
        }
        let layout = self.hit_layout();
        self.input.hit(&layout, at).filter(|id| {
            !sources.contains(id) && self.hits.iter().any(|item| item.id == *id && item.folder)
        })
    }

    pub(super) fn over_overflow(&self, point: Point) -> bool {
        self.geometry
            .overflow_control
            .is_some_and(|r| r.contains(point))
    }

    /// Captures only desktop-specific controls and icon placement. The canvas
    /// remains responsible for selection, marquee and Shell context menus.
    pub(super) fn placement_input(&mut self, event: Event) -> Option<Option<Intent>> {
        self.workspace.as_ref()?;
        match event {
            Event::Cancel | Event::Focus(false) => {
                self.overflow_press = None;
                None
            }
            Event::LeftDown(at, ..) | Event::RightDown(at)
                if !self.input.tracking() && self.over_overflow(at) =>
            {
                self.overflow_press = Some(matches!(event, Event::RightDown(_)));
                self.input.reset_click_pair();
                Some(None)
            }
            Event::Move(..) if self.overflow_press.is_some() => Some(None),
            Event::LeftUp(at, ..) | Event::RightUp(at)
                if self.overflow_press == Some(matches!(event, Event::RightUp(_))) =>
            {
                self.overflow_press = None;
                Some(self.over_overflow(at).then_some(Intent::Overflow(at)))
            }
            Event::LeftUp(at, ..) => {
                let delta = self.input.organized_drag(at, self.profile.limits)?;
                if self.use_shell_folder(at) {
                    return None;
                }
                let intent = self
                    .drag_grip(at, delta)
                    .and_then(|grip| self.plan_primary_drop(&grip, at).command)
                    .map(Intent::Commit);
                self.send(Event::Cancel);
                self.drag = None;
                self.effect = DROPEFFECT_NONE;
                Some(intent)
            }
            _ => None,
        }
    }
}

pub(super) enum Intent {
    Commit(Command),
    Overflow(Point),
}

impl Window {
    pub(super) fn organize(&self, window: HWND, intent: Intent) {
        if self.busy.replace(true) {
            return;
        }
        let result = self.execute_placement(window, intent);
        self.busy.set(false);
        if let Err(error) = result {
            let rejected = error.is::<PlacementError>();
            let message = error.to_string();
            self.model.borrow_mut().last =
                json!({"kind":if rejected { "drop-blocked" } else { "error" },"message":message});
            if !rejected {
                let message: Vec<_> = message.encode_utf16().chain([0]).collect();
                unsafe {
                    MessageBoxW(
                        Some(window),
                        PCWSTR(message.as_ptr()),
                        w!("桌面"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        self.report();
    }

    fn execute_placement(&self, window: HWND, intent: Intent) -> Result<()> {
        match intent {
            Intent::Commit(command) => {
                self.model.borrow_mut().commit_layout(command)?;
            }
            Intent::Overflow(at) => {
                let rows = {
                    let model = self.model.borrow();
                    model
                        .geometry
                        .overflow
                        .iter()
                        .chain(&model.geometry.grid_stack_hidden)
                        .filter_map(|&id| model.entries.iter().find(|row| row.id == id))
                        .map(|row| (row.id, row.name.clone()))
                        .collect::<Vec<_>>()
                };
                if rows.is_empty() {
                    return Ok(());
                }
                let menu = Menu::new()?;
                for (i, (_, name)) in rows.iter().enumerate() {
                    menu.add(i + 1, &name.replace('&', "&&"), true)?;
                }
                let picked = menu.open(window, at)? as usize;
                if let Some((id, _)) = picked.checked_sub(1).and_then(|i| rows.get(i)) {
                    self.execute(window, Action::Open(vec![*id]))?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn placement_key(&self, window: HWND, key: u16, mods: Modifiers) -> bool {
        if !mods.ctrl || mods.alt || self.busy.get() || self.model.borrow().workspace.is_none() {
            return false;
        }
        let intent = match (key, mods.shift) {
            (0x4d, true) => {
                let Some(button) = self.model.borrow().geometry.overflow_control else {
                    return false;
                };
                Intent::Overflow(Point {
                    x: button.left,
                    y: button.bottom,
                })
            }
            (0x5a, false) => Intent::Commit(Command::Undo),
            _ => return false,
        };
        self.organize(window, intent);
        true
    }
}

pub(super) struct Menu(HMENU);

impl Menu {
    pub(super) fn new() -> Result<Self> {
        Ok(Self(unsafe { CreatePopupMenu()? }))
    }

    pub(super) fn add(&self, id: usize, title: &str, enabled: bool) -> Result<()> {
        let units: Vec<_> = title.encode_utf16().chain([0]).collect();
        unsafe {
            AppendMenuW(
                self.0,
                MF_STRING | if enabled { MF_ENABLED } else { MF_GRAYED },
                id,
                windows::core::PCWSTR(units.as_ptr()),
            )?;
        }
        Ok(())
    }

    pub(super) fn open(&self, window: HWND, at: Point) -> Result<u32> {
        let anchor = screen(window, at);
        Ok(unsafe {
            TrackPopupMenu(
                self.0,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                anchor.x,
                anchor.y,
                None,
                window,
                None,
            )
        }
        .0 as u32)
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

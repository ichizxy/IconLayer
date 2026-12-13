use super::*;
use organizer::{
    Bounds, BoxBackground, BoxId, BoxSelectionItem, CatalogItem, Command, ContainerForm,
    DesktopPixels, DesktopPlacement, DesktopPlacementMode, Home, ItemId, ItemPlacement,
    LayoutState, Organizer, Position, Snapshot, TileKey,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::{ErrorKind, Write},
    os::windows::fs::OpenOptionsExt,
    sync::atomic::{AtomicU64, Ordering},
};

#[path = "organization/desktop_arrangement.rs"]
mod desktop_arrangement;
pub(super) use desktop_arrangement::grid_slots;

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
    pub(super) art: super::appearance::Store,
}

impl Workspace {
    pub(super) fn load(
        entries: &[Entry],
        store: Option<PathBuf>,
        native_placement: crate::desktop::NativePlacement,
    ) -> Result<Self> {
        let lock = store
            .as_ref()
            .map(|file| -> Result<File> {
                use windows::Win32::Storage::FileSystem::{
                    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                };
                let parent = file.parent().ok_or("收纳布局缺少保存目录")?;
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
        let layout = match store.as_ref().map(fs::read).transpose() {
            Ok(Some(bytes)) => {
                let file: SavedLayout =
                    serde_json::from_slice(&bytes).map_err(|e| format!("读取收纳布局：{e}"))?;
                if file.version != 1 {
                    return Err("不支持此收纳布局版本".into());
                }
                file.layout
            }
            Ok(None) => LayoutState::default(),
            Err(error) if error.kind() == ErrorKind::NotFound => native_placement.initial_layout(),
            Err(error) => return Err(format!("读取收纳布局：{error}").into()),
        };
        let art = super::appearance::Store::new(store.as_deref());
        let model = Organizer::from_layout(catalogue(entries), layout)?;
        art.sweep_on_open(|path| model.layout().references_icon(path));
        Ok(Self {
            model,
            store,
            _lock: lock,
            art,
        })
    }

    pub(super) fn save(&self, candidate: &Organizer) -> Result<()> {
        let Some(target) = &self.store else {
            return Ok(());
        };
        let parent = target.parent().ok_or("收纳布局缺少保存目录")?;
        fs::create_dir_all(parent)?;
        let bytes = serde_json::to_vec_pretty(&SavedLayout {
            version: 1,
            layout: candidate.layout().clone(),
        })?;
        Self::write_atomic(target, &bytes)
    }
    pub(super) fn write_atomic(target:&Path, bytes:&[u8]) -> Result<()> {
        let parent=target.parent().ok_or("布局没有保存目录")?;
        fs::create_dir_all(parent)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (temporary, mut file) = loop {
            let count = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("layout-{}-{count}.tmp", std::process::id()));
            match OpenOptions::new().create_new(true).write(true).open(&path) {
                Ok(file) => break (path, file),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(format!("保存收纳布局：{error}").into()),
            }
        };
        let flushed = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        if let Err(error) = flushed.and_then(|()| fs::rename(&temporary, target)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("保存收纳布局：{error}").into());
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
    pub(crate) layers: crate::input::LayerMask,
    pub(crate) panels: Vec<Panel>,
    pub(crate) docks: dock::Layout,
    reserved_boxes: Vec<Rect>,
    displaced_native: BTreeMap<usize, Position>,
    native_anchors: BTreeMap<usize, Point>,
    native_order: BTreeMap<usize, usize>,
    pub(super) desktop_mode: DesktopPlacementMode,
    pub(crate) overflow: Vec<usize>,
    grid_stack_hidden: Vec<usize>,
    pending_boxes: Vec<BoxId>,
    pub(crate) overflow_label: Option<windows::Win32::Graphics::DirectWrite::IDWriteTextLayout>,
    pub(super) homes: BTreeMap<usize, (ItemId, Home)>,
    pub(super) references: BTreeMap<usize, BoxReference>,
    reference_homes: BTreeSet<(BoxId, ItemId)>,
}

pub(super) struct BoxReference {
    pub(super) source: usize,
    pub(super) item: ItemId,
    box_id: BoxId,
    pub(super) hit: crate::input::Item,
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
    pub(crate) box_insertion: Option<BoxInsertion>,
    pub(crate) over_box: bool,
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

impl PlacementPreview {
    #[cfg(test)]
    pub(crate) fn changed_cells(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        self.displaced
            .iter()
            .map(|shift| (shift.render, shift.rect))
            .chain(
                self.dragged_ids
                    .iter()
                    .copied()
                    .zip(self.frames.iter().copied()),
            )
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct BoxInsertion {
    pub(crate) id: BoxId,
    pub(crate) before: Option<TileKey>,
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
        Some((Point { x: at.x - self.origin.x, y: at.y - self.origin.y }, &self.ids))
    }
}

#[derive(Clone)]
struct GrabbedItem {
    render: usize,
    identity: ItemId,
    home: Home,
    cell: Point,
    desktop_rank: usize,
    reference_from: Option<BoxId>,
}

impl DragGrip {
    fn box_command(id: BoxId, rows: Vec<&GrabbedItem>, before: Option<TileKey>) -> Option<Command> {
        if rows.is_empty()
            || rows
                .iter()
                .map(|row| &row.identity)
                .collect::<BTreeSet<_>>()
                .len()
                != rows.len()
        {
            return None;
        }
        if rows.iter().any(|row| row.reference_from.is_some()) {
            Some(Command::PlaceBoxSelection {
                id,
                items: rows
                    .into_iter()
                    .map(|row| BoxSelectionItem {
                        item: row.identity.clone(),
                        reference_from: row.reference_from,
                    })
                    .collect(),
                before,
            })
        } else {
            Some(Command::PlaceBoxItems {
                id,
                items: rows.into_iter().map(|row| row.identity.clone()).collect(),
                before,
            })
        }
    }

    fn anchor(&self) -> &GrabbedItem {
        &self.items[self.anchor]
    }

    pub(super) fn rendered_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.items.iter().map(|item| item.render)
    }

    pub(super) fn still_owned(&self, geometry: &Geometry) -> bool {
        self.items.iter().all(|item| {
            if let Some(from) = item.reference_from {
                geometry.reference_homes.contains(&(from, item.identity.clone()))
            } else {
                matches!(geometry.homes.get(&item.render), Some((identity, home)) if *identity == item.identity && *home == item.home)
            }
        })
    }

    pub(super) fn has_references(&self) -> bool {
        self.items.iter().any(|row| row.reference_from.is_some())
    }

    pub(super) fn native_image(&self, at: Option<Point>) -> NativeDragImage {
        NativeDragImage {
            origin: self.origin,
            ids: self.desktop_order().into_iter().map(|i| self.items[i].render).collect(),
            at,
        }
    }

    // The grab anchor determines the translation, not the relative paint or
    // hit order of the rows carried together. Box insertion keeps its own order.
    fn desktop_order(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.items.len()).collect();
        order.sort_by_key(|&i| {
            let item = &self.items[i];
            (matches!(item.home, Home::Box(_)), item.desktop_rank)
        });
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

pub(crate) struct Panel {
    pub(crate) id: BoxId,
    pub(crate) rect: Rect,
    pub(crate) header: Rect,
    pub(crate) body: Rect,
    pub(crate) background: BoxBackground,
    pub(crate) menu: Rect,
    pub(crate) resize: Rect,
    pub(crate) title: windows::Win32::Graphics::DirectWrite::IDWriteTextLayout,
    pub(crate) pages: Option<(Rect, Rect)>,
    pub(crate) page: usize,
    pub(crate) last_page: usize,
    pub(crate) item_count: usize,
    pub(crate) page_capacity: usize,
    pub(crate) decorations: Vec<Decoration>,
    pub(super) logical: Bounds,
    slots: BoxSlots,
}

struct BoxSlots {
    origin: Point,
    columns: usize,
    rows: usize,
    order: Vec<TileKey>,
    on_page: Vec<(usize, Rect)>,
    page_end: usize,
}

struct InsertionAt {
    boundary: usize,
    hovered: Option<usize>,
    rect: Rect,
}

impl Panel {
    fn marquee_bounds(&self, p: &Profile) -> Rect {
        let edge = p.px(2).max(1);
        Rect {
            left: self.body.left + edge,
            right: self.body.right - edge,
            bottom: self.body.bottom - edge,
            ..self.body
        }
    }

    fn insertion_at(&self, p: &Profile, point: Point) -> InsertionAt {
        let slots = &self.slots;
        let step = p.grid.step;
        let line = p.px(3).max(2);
        let length = p.px(28).max(4);
        if let Some(separator) = self
            .decorations
            .iter()
            .find(|d| d.visual.is_none() && d.cell.contains(point))
            && let Some(index) = slots.order.iter().position(|key| *key == separator.key)
        {
            let cell = separator.cell;
            let (after, rect) = if width(cell) >= height(cell) {
                let after = point.y >= (cell.top + cell.bottom) / 2;
                (
                    after,
                    rect(
                        point.x - length / 2,
                        if after { cell.bottom } else { cell.top - line },
                        length,
                        line,
                    ),
                )
            } else {
                let after = point.x >= (cell.left + cell.right) / 2;
                (
                    after,
                    rect(
                        if after { cell.right } else { cell.left - line },
                        point.y - length / 2,
                        line,
                        length,
                    ),
                )
            };
            if let Some(rect) = rect.intersection(self.body) {
                return InsertionAt {
                    boundary: index + usize::from(after),
                    hovered: Some(index),
                    rect,
                };
            }
        }
        let column = ((point.x - slots.origin.x).div_euclid(step.x))
            .clamp(0, slots.columns as i32 - 1) as usize;
        let row = ((point.y - slots.origin.y).div_euclid(step.y)).max(0) as usize;
        let line_at = |cell: Rect, after| {
            rect(
                if after {
                    cell.right - line - 1
                } else {
                    cell.left + 1
                },
                cell.top + p.inset.y + (p.icon - length) / 2,
                line,
                length,
            )
        };
        if row < slots.rows
            && let Some(&(index, cell)) = slots.on_page.get(row * slots.columns + column)
        {
            let after = point.x >= (cell.left + cell.right) / 2;
            return InsertionAt {
                boundary: index + usize::from(after),
                hovered: cell.contains(point).then_some(index),
                rect: line_at(cell, after),
            };
        }
        let tail = slots.on_page.len();
        let rect = if tail == self.page_capacity {
            line_at(slots.on_page[tail - 1].1, true)
        } else {
            line_at(
                loose_footprint(
                    p,
                    Point {
                        x: slots.origin.x + (tail % slots.columns) as i32 * step.x,
                        y: slots.origin.y + (tail / slots.columns) as i32 * step.y,
                    },
                ),
                false,
            )
        };
        InsertionAt {
            boundary: slots.page_end,
            hovered: None,
            rect,
        }
    }

    fn insertion_before(&self, boundary: usize, moving: &BTreeSet<&ItemId>) -> Option<TileKey> {
        self.slots.order[boundary..]
            .iter()
            .find(|key| !matches!(key, TileKey::Item { item } if moving.contains(item)))
            .cloned()
    }
}

pub(crate) struct Decoration {
    pub(crate) key: TileKey,
    pub(crate) cell: Rect,
    pub(crate) visual: Option<Visual>,
    pub(crate) instance: Option<usize>,
}

pub(super) struct BaseGrid<'a> {
    pub(super) positions: &'a BTreeMap<usize, Point>,
    pub(super) native_anchors: BTreeMap<usize, Point>,
    pub(super) slots: &'a [Point],
}

impl Decoration {
    pub(super) fn padded_at(&self, point: Point) -> bool {
        self.visual.as_ref().map_or_else(
            || self.cell.contains(point),
            |visual| visual.item.icon.contains(point) || visual.item.label.contains(point),
        )
    }

    pub(super) fn painted_at(&self, point: Point, profile: &Profile) -> bool {
        self.painted_regions(profile)
            .any(|rect| rect.contains(point))
    }

    fn painted_regions(&self, profile: &Profile) -> impl Iterator<Item = Rect> {
        self.visual
            .as_ref()
            .map_or_else(
                || [Some(self.separator_line(profile)), None],
                |visual| visual.item.painted_regions(None).map(Some),
            )
            .into_iter()
            .flatten()
    }

    pub(crate) fn separator_line(&self, profile: &Profile) -> Rect {
        let q = self.cell;
        let stroke = profile.px(1).max(1);
        if q.right - q.left >= q.bottom - q.top {
            let y = (q.top + q.bottom - stroke) / 2;
            Rect {
                top: y,
                bottom: y + stroke,
                ..q
            }
        } else {
            let x = (q.left + q.right - stroke) / 2;
            Rect {
                left: x,
                right: x + stroke,
                ..q
            }
        }
    }
}

fn rect(left: i32, top: i32, width: i32, height: i32) -> Rect {
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}
fn width(r: Rect) -> i32 {
    r.right - r.left
}
fn height(r: Rect) -> i32 {
    r.bottom - r.top
}

const SNAP: i32 = 8;

fn snap(v: i32, step: i32) -> i32 {
    ((v + step / 2).div_euclid(step)) * step
}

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

fn panel_rect(p: &Profile, bounds: Bounds) -> Result<Rect> {
    if !bounds.is_valid() {
        return Err(organizer::ModelError::InvalidBounds.into());
    }
    let usable = p.grid.bounds;
    let pad = p.px(8);
    let head = p.px(36);
    let minimum_width = (p.grid.step.x + 2 * pad).max(p.px(152));
    let minimum_height = p.grid.step.y + head + 2 * pad;
    if width(usable) < minimum_width || height(usable) < minimum_height {
        return Err("当前工作区没有可显示盒子的空间".into());
    }
    let origin = physical(
        p,
        Position {
            x: bounds.x,
            y: bounds.y,
        },
    );
    let w = p.px(bounds.width).clamp(minimum_width, width(usable));
    let h = p.px(bounds.height).clamp(minimum_height, height(usable));
    Ok(rect(
        origin.x.clamp(usable.left, usable.right - w),
        origin.y.clamp(usable.top, usable.bottom - h),
        w,
        h,
    ))
}

fn applied_bounds(p: &Profile, rect: Rect) -> Bounds {
    Bounds {
        x: dip(rect.left, p.dpi),
        y: dip(rect.top, p.dpi),
        width: dip(width(rect), p.dpi),
        height: dip(height(rect), p.dpi),
    }
}
/// Each separator is a narrow boundary hit target, never a tile slot.
/// A run of separators uses segments of the same boundary.
fn separator_band(p: &Profile, body: Rect, origin: Point, columns: usize, boundary: usize) -> Rect {
    let row = (boundary / columns) as i32;
    let column = (boundary % columns) as i32;
    let thickness = p.px(6).max(2);
    if column == 0 {
        let y = origin.y + row * p.grid.step.y;
        rect(
            origin.x,
            y - thickness / 2,
            columns as i32 * p.grid.step.x,
            thickness,
        )
        .intersection(body)
        .unwrap_or(body)
    } else {
        let x = origin.x + column * p.grid.step.x;
        let center = origin.y + row * p.grid.step.y + p.inset.y + p.icon / 2;
        let span = p.px(28).max(4);
        rect(x - thickness / 2, center - span / 2, thickness, span)
            .intersection(body)
            .unwrap_or(body)
    }
}

fn separator_segments(band: Rect, count: usize) -> impl Iterator<Item = Rect> {
    let horizontal = width(band) >= height(band);
    let len = if horizontal {
        width(band)
    } else {
        height(band)
    };
    (0..count).map(move |i| {
        let start = (len as usize * i / count) as i32;
        let end = (len as usize * (i + 1) / count) as i32;
        let gap = i32::from(count > 1 && end - start > 4);
        let n = (end - start - gap).max(1);
        if horizontal {
            rect(band.left + start, band.top, n, height(band))
        } else {
            rect(band.left, band.top + start, width(band), n)
        }
    })
}
impl Geometry {
    pub(super) fn arrange(
        profile: &Profile,
        text: &Text,
        entries: &[Entry],
        snapshot: &Snapshot,
        base: BaseGrid<'_>,
        current: &[Visual],
        pages: &BTreeMap<BoxId, usize>,
    ) -> Result<(Self, BTreeMap<usize, Point>)> {
        let p = profile;
        let usable = p.grid.bounds;
        let pad = p.px(8);
        let head = p.px(36);
        let mut reserved = Vec::new();
        let mut geometry = Self {
            docks: dock::Layout::arrange(profile, snapshot, entries),
            native_anchors: base.native_anchors,
            native_order: entries
                .iter()
                .filter_map(|entry| Some((entry.id, entry.native_order?)))
                .collect(),
            desktop_mode: snapshot.desktop_placement_mode,
            ..Self::default()
        };
        let mut positions = BTreeMap::new();
        let by_item: BTreeMap<_, _> = entries
            .iter()
            .map(|entry| (&entry.identity, entry))
            .collect();
        for view in &snapshot.items {
            geometry
                .homes
                .insert(by_item[&view.item.id].id, (view.item.id.clone(), view.home));
        }
        geometry.reserved_boxes.extend(
            snapshot
                .boxes
                .iter()
                .filter(|view| view.form == ContainerForm::Dock && view.has_box_home)
                .filter_map(|view| panel_rect(p, view.bounds).ok()),
        );
        for view in snapshot
            .boxes
            .iter()
            .filter(|view| view.form == ContainerForm::Box)
        {
            let active: Vec<_> = view
                .members
                .iter()
                .filter_map(|id| by_item.get(id).map(|entry| entry.id))
                .collect();
            let frame = panel_rect(p, view.bounds).ok().filter(|frame| {
                reserved
                    .iter()
                    .chain(&geometry.reserved_boxes)
                    .all(|other| frame.intersection(*other).is_none())
            });
            let Some(frame) = frame else {
                // A narrower work area can invalidate yesterday's geometry.
                // Keep the saved box and its members reachable from overflow.
                geometry.pending_boxes.push(view.id);
                geometry.overflow.extend(active);
                continue;
            };
            reserved.push(frame);
            let body = Rect {
                top: frame.top + head,
                ..frame
            };
            let header = Rect {
                bottom: body.top,
                ..frame
            };
            let menu = rect(frame.right - head, frame.top, head, head);
            let grip = p.px(16);
            let resize = rect(frame.right - grip, frame.bottom - grip, grip, grip);
            let columns = ((width(frame) - 2 * pad) / p.grid.step.x) as usize;
            let rows = ((height(body) - 2 * pad) / p.grid.step.y) as usize;
            let page_capacity = columns * rows;
            let visible: Vec<_> = view
                .visible_tiles()
                .filter(|tile| tile.item().is_none_or(|id| by_item.contains_key(id)))
                .collect();
            let order: Vec<_> = visible.iter().map(|tile| tile.key()).collect();
            let item_count = visible.iter().filter(|tile| tile.item().is_some()).count();
            let last_page = item_count.saturating_sub(1) / page_capacity;
            let page = pages.get(&view.id).copied().unwrap_or(0).min(last_page);
            let arrow = p.px(22);
            let page_controls = (last_page > 0).then(|| {
                (
                    rect(menu.left - 2 * arrow, frame.top, arrow, head),
                    rect(menu.left - arrow, frame.top, arrow, head),
                )
            });
            let origin = Point {
                x: frame.left + pad,
                y: body.top + pad,
            };
            let start = page * page_capacity;
            let end = start + page_capacity;
            let mut decorations = Vec::new();
            let mut on_page = Vec::new();
            let mut separators: BTreeMap<usize, Vec<(usize, TileKey)>> = BTreeMap::new();
            let mut next_item = 0;
            for (order, tile) in visible.into_iter().enumerate() {
                let Some(item) = tile.item() else {
                    // A page boundary belongs to the page containing the
                    // following item; a trailing separator stays on the last.
                    if next_item >= start
                        && (next_item < end || (page == last_page && next_item == end))
                    {
                        separators
                            .entry(next_item - start)
                            .or_default()
                            .push((order, tile.key()));
                    }
                    continue;
                };
                let index = next_item;
                next_item += 1;
                if !(start..end).contains(&index) {
                    continue;
                }
                let i = index - start;
                let cell = Point {
                    x: origin.x + (i % columns) as i32 * p.grid.step.x,
                    y: origin.y + (i / columns) as i32 * p.grid.step.y,
                };
                on_page.push((order, loose_footprint(p, cell)));
                let entry = by_item[item];
                if view.members.contains(item) {
                    positions.insert(entry.id, cell);
                } else {
                    let visual =
                        Visual::new(entry.id, &entry.name, entry.folder, cell, p, text)?;
                    decorations.push((
                        order,
                        Decoration {
                            key: tile.key(),
                            cell: loose_footprint(p, cell),
                            visual: Some(visual),
                            instance: None,
                        },
                    ));
                }
            }
            for (boundary, keys) in separators {
                let band = separator_band(p, body, origin, columns, boundary);
                let segments = separator_segments(band, keys.len());
                decorations.extend(keys.into_iter().zip(segments).map(|((order, key), cell)| {
                    (
                        order,
                        Decoration {
                            key,
                            cell,
                            visual: None,
                            instance: None,
                        },
                    )
                }));
            }
            // Boundary placement groups adjacent separators for geometry only.
            // Keep their order relative to independent pins for UI readback.
            decorations.sort_unstable_by_key(|(order, _)| *order);
            let normalized = logical(
                p,
                Point {
                    x: frame.left,
                    y: frame.top,
                },
            );
            geometry.panels.push(Panel {
                id: view.id,
                rect: frame,
                header,
                body,
                background: view.background,
                menu,
                resize,
                title: text.panel_title(
                    &view.title,
                    (page_controls.map_or(menu.left, |(back, _)| back.left) - frame.left - pad)
                        .max(1),
                    p,
                )?,
                pages: page_controls,
                page,
                last_page,
                item_count,
                page_capacity,
                decorations: decorations.into_iter().map(|(_, tile)| tile).collect(),
                logical: Bounds {
                    x: normalized.x,
                    y: normalized.y,
                    width: dip(width(frame), p.dpi),
                    height: dip(height(frame), p.dpi),
                },
                slots: BoxSlots {
                    origin,
                    columns,
                    rows,
                    page_end: if page < last_page {
                        on_page.last().unwrap().0 + 1
                    } else {
                        order.len()
                    },
                    order,
                    on_page,
                },
            });
        }
        let mut occupied = Vec::new();
        let mut explicit = Vec::new();
        let mut deferred = Vec::new();
        let mut loose: Vec<_> = snapshot
            .items
            .iter()
            .filter(|i| {
                i.home == Home::Desktop
                    && (!i.reference_only || by_item[&i.item.id].external.is_none())
            })
            .collect();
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
        geometry.layers = geometry.layer_mask(p);
        geometry.reference_homes = snapshot
            .boxes
            .iter()
            .filter(|view| view.form == ContainerForm::Box)
            .flat_map(|view| {
                view.visible_tiles().filter_map(|tile| {
                    let item = tile.item()?;
                    (by_item.contains_key(item) && !view.members.contains(item))
                        .then(|| (view.id, item.clone()))
                })
            })
            .collect();
        geometry.layers.desktop_stack = snapshot
            .desktop_stack
            .iter()
            .enumerate()
            .filter_map(|(rank, item)| {
                let entry = by_item.get(item)?;
                (!geometry.boxed(entry.id)).then_some((entry.id, rank + 1))
            })
            .collect();
        if !snapshot.desktop_grid_stack.is_empty() {
            let mut marked = BTreeMap::new();
            for item in &snapshot.desktop_grid_stack {
                if let Some(entry) = by_item.get(item)
                    && !geometry.boxed(entry.id)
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
                    .filter(|&(&id, point)| !geometry.boxed(id) && (point.x, point.y) == cell)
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
            let n = geometry.overflow.len()
                + geometry.grid_stack_hidden.len()
                + geometry.pending_boxes.len();
            let count = if n > 99 {
                "99+".to_owned()
            } else {
                n.to_string()
            };
            geometry.overflow_label = Some(text.panel_title(&count, p.px(28), p)?);
            geometry.overflow_control = Some(rect(
                usable.left + pad,
                usable.bottom - pad - head,
                head,
                head,
            ));
            geometry.layers.chrome.extend(geometry.overflow_control);
        }
        Ok((geometry, positions))
    }

    pub(super) fn bind_references(&mut self, ids: &mut BTreeMap<(BoxId, ItemId), usize>) {
        for panel in &mut self.panels {
            for decoration in &mut panel.decorations {
                let (TileKey::Item { item }, Some(visual)) = (&decoration.key, &decoration.visual)
                else {
                    continue;
                };
                // Entry IDs ascend from zero. Keep references in a distinct,
                // JSON-safe range so the owner can never be selected by alias.
                let next = (1 << 30) + ids.len();
                let id = *ids.entry((panel.id, item.clone())).or_insert(next);
                decoration.instance = Some(id);
                let hit = crate::input::Item { id, ..visual.item };
                self.layers.upper.insert(id);
                self.layers.references.insert(id);
                self.references.insert(
                    id,
                    BoxReference {
                        source: visual.item.id,
                        item: item.clone(),
                        box_id: panel.id,
                        hit,
                    },
                );
            }
        }
    }

    pub(crate) fn boxed(&self, id: usize) -> bool {
        self.layers.upper.contains(&id)
    }

    fn layer_mask(&self, profile: &Profile) -> crate::input::LayerMask {
        let mut mask = crate::input::LayerMask::default();
        mask.upper.extend(
            self.homes
                .iter()
                .filter_map(|(&id, (_, home))| matches!(home, Home::Box(_)).then_some(id)),
        );
        let edge = profile.px(2).max(1);
        for panel in &self.panels {
            let r = panel.rect;
            mask.chrome.extend([
                panel.header,
                panel.resize,
                Rect {
                    right: r.left + edge,
                    ..r
                },
                Rect {
                    left: r.right - edge,
                    ..r
                },
                Rect {
                    top: r.bottom - edge,
                    ..r
                },
            ]);
            if panel.background != BoxBackground::Transparent {
                mask.lower_covers.push(panel.body);
            }
            mask.lower_covers.extend(
                panel
                    .decorations
                    .iter()
                    .flat_map(|decoration| decoration.painted_regions(profile)),
            );
            mask.decoration_labels.extend(
                panel
                    .decorations
                    .iter()
                    .filter_map(|decoration| decoration.visual.as_ref().map(|v| v.item.label_ink)),
            );
        }
        mask
    }

    pub(super) fn drop_panel_at(&self, at: Point) -> Option<&Panel> {
        self.panel_at(at)
            .filter(|panel| panel.body.contains(at))
            .filter(|_| !self.layers.chrome.iter().any(|r| r.contains(at)))
    }

    pub(super) fn furniture_hot(&self, at: Option<Point>) -> Option<(Option<BoxId>, bool)> {
        let at = at?;
        if self.overflow_control.is_some_and(|r| r.contains(at)) {
            return Some((None, false));
        }
        let panel = self.panel_at(at)?;
        if panel.resize.contains(at) {
            Some((Some(panel.id), true))
        } else {
            panel.menu.contains(at).then_some((Some(panel.id), false))
        }
    }

    pub(super) fn panel_at(&self, p: Point) -> Option<&Panel> {
        self.panels.iter().find(|panel| panel.rect.contains(p))
    }

    fn page_revealing(&self, id: BoxId, moved: &[ItemId]) -> Option<usize> {
        let panel = self.panels.iter().find(|panel| panel.id == id)?;
        let pages = panel
            .slots
            .order
            .iter()
            .filter_map(|key| match key {
                TileKey::Item { item } => Some(item),
                TileKey::Separator { .. } => None,
            })
            .enumerate()
            .filter(|(_, item)| moved.contains(item))
            .map(|(index, _)| index / panel.page_capacity);
        let mut first = None;
        for page in pages {
            if page == panel.page {
                return None;
            }
            first.get_or_insert(page);
        }
        first
    }

    pub(super) fn default_box(&self, profile: &Profile, name: String) -> Result<Command> {
        Ok(Command::AddBox {
            title: name,
            bounds: self.available_box_bounds(profile, 0)?,
        })
    }

    pub(super) fn available_box_bounds(&self, profile: &Profile, members: usize) -> Result<Bounds> {
        let usable = profile.grid.bounds;
        let max_columns = ((width(usable) - profile.px(16)) / profile.grid.step.x).max(1) as usize;
        let measures = |slots: usize, step: i32, chrome: i32| {
            dip(slots as i32 * step + profile.px(chrome), profile.dpi) + 1
        };
        let search_order = (2..=max_columns).chain(1..=1);
        for columns in search_order {
            let rows = members.div_ceil(columns).max(2);
            let w = Bounds::default()
                .width
                .max(measures(columns, profile.grid.step.x, 16));
            let h = Bounds::default()
                .height
                .max(measures(rows, profile.grid.step.y, 52));
            for y in (16..dip(usable.bottom, profile.dpi)).step_by(24) {
                for x in (16..dip(usable.right, profile.dpi)).rev().step_by(24) {
                    let candidate = Bounds {
                        x,
                        y,
                        width: w,
                        height: h,
                    };
                    let Ok(frame) = panel_rect(profile, candidate) else {
                        break;
                    };
                    if self
                        .panels
                        .iter()
                        .all(|other| other.rect.intersection(frame).is_none())
                        && self
                            .reserved_boxes
                            .iter()
                            .all(|other| other.intersection(frame).is_none())
                    {
                        return Ok(applied_bounds(profile, frame));
                    }
                }
            }
        }
        Err("没有可放置盒子的空位；可先移动其他盒子或解散此盒".into())
    }

    fn has_overflow(&self) -> bool {
        !self.overflow.is_empty()
            || !self.grid_stack_hidden.is_empty()
            || !self.pending_boxes.is_empty()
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
                let (identity, home) = self.homes.get(&render)?;
                selected.contains(&render).then(|| GrabbedItem {
                    render,
                    identity: identity.clone(),
                    home: *home,
                    cell: visual.item.cell,
                    desktop_rank: self.layers.desktop_stack.get(&render).copied().unwrap_or(0),
                    reference_from: None,
                })
            })
            .collect();
        items.extend(
            self.references
                .iter()
                .filter(|&(&id, _)| selected.contains(&id))
                .map(|(&render, reference)| GrabbedItem {
                    render,
                    identity: reference.item.clone(),
                    home: Home::Box(reference.box_id),
                    cell: reference.hit.cell,
                    desktop_rank: 0,
                    reference_from: Some(reference.box_id),
                }),
        );
        items.sort_by_key(|item| (item.cell.y, item.cell.x));
        let anchor = items.iter().position(|item| item.render == anchor_render)?;
        (items.len() == selected.len()).then_some(DragGrip {
            origin,
            items,
            anchor,
        })
    }

    #[cfg(test)]
    pub(super) fn plan_drop(
        &self,
        profile: &Profile,
        visuals: &[Visual],
        selected: &BTreeSet<usize>,
        point: Point,
        delta: Point,
    ) -> DropPlan {
        let grip = visuals
            .iter()
            .find(|visual| selected.contains(&visual.item.id))
            .and_then(|anchor| {
                self.capture_grip(
                    visuals,
                    selected,
                    anchor.item.id,
                    Point {
                        x: point.x - delta.x,
                        y: point.y - delta.y,
                    },
                )
            });
        grip.map_or_else(DropPlan::default, |grip| {
            self.plan_grip(profile, visuals, &grip, point, None)
        })
    }

    fn plan_grip(
        &self,
        profile: &Profile,
        visuals: &[Visual],
        grip: &DragGrip,
        point: Point,
        pointed_icon: Option<usize>,
    ) -> DropPlan {
        let all_loose = grip.items.iter().all(|item| item.home == Home::Desktop);
        let delta = Point {
            x: point.x - grip.origin.x,
            y: point.y - grip.origin.y,
        };
        if all_loose && point == grip.origin {
            // No placement is performed at the exact pressed location. In
            // particular, don't resnap a native cell or import it into a
            // transparent box that happened to cover the grab point.
            return Self::unchanged_grip(profile, grip);
        }
        if !profile.grid.bounds.contains(point)
            || self.layers.chrome.iter().any(|r| r.contains(point))
        {
            return DropPlan::default();
        }
        // The rendered order is the order of a group added to a box.
        if let Some(panel) = self.drop_panel_at(point) {
            let home = Home::Box(panel.id);
            let slot = panel.insertion_at(profile, point);
            let resident_under_pointer = slot.hovered.is_some_and(|index| {
                matches!(&panel.slots.order[index], TileKey::Item { item }
                    if grip.items.iter().any(|grabbed| grabbed.identity == *item && grabbed.home == home))
            });
            // Do not disturb the resident part of a selection pointed at its
            // own slot. Arrivals can still join it on the chosen side.
            let ordered: Vec<_> = grip
                .items
                .iter()
                .filter(|item| !resident_under_pointer || item.home != home)
                .collect();
            if ordered.is_empty() {
                return DropPlan {
                    preview: PlacementPreview {
                        over_box: true,
                        ..PlacementPreview::default()
                    },
                    ..DropPlan::default()
                };
            }
            let moving: BTreeSet<_> = ordered.iter().map(|item| &item.identity).collect();
            if moving.len() != ordered.len() {
                return DropPlan {
                    preview: PlacementPreview {
                        over_box: true,
                        ..Default::default()
                    },
                    ..Default::default()
                };
            }
            let before = panel.insertion_before(slot.boundary, &moving);
            let command = DragGrip::box_command(panel.id, ordered, before.clone());
            return DropPlan {
                command,
                preview: PlacementPreview {
                    over_box: true,
                    box_insertion: Some(BoxInsertion {
                        id: panel.id,
                        before,
                        rect: slot.rect,
                    }),
                    ..PlacementPreview::default()
                },
            };
        }
        if grip.has_references() {
            return DropPlan::default();
        }
        self.plan_desktop(
            profile,
            visuals,
            grip,
            delta,
            DesktopAim::Pointer { hit: pointed_icon },
        )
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

    pub(super) fn plan_box_reference(
        &self,
        profile: &Profile,
        from: BoxId,
        item: &ItemId,
        point: Point,
    ) -> Option<DropPlan> {
        let panel = self.drop_panel_at(point)?;
        let slot = panel.insertion_at(profile, point);
        if from == panel.id && slot.hovered.is_some_and(|index| {
            matches!(&panel.slots.order[index], TileKey::Item { item: hovered } if hovered == item)
        }) {
            return Some(DropPlan::default());
        }
        let before = panel.insertion_before(slot.boundary, &BTreeSet::from([item]));
        Some(DropPlan {
            command: Some(Command::MoveBoxReference {
                from,
                to: panel.id,
                item: item.clone(),
                before: before.clone(),
            }),
            preview: PlacementPreview {
                box_insertion: Some(BoxInsertion {
                    id: panel.id,
                    before,
                    rect: slot.rect,
                }),
                ..PlacementPreview::default()
            },
        })
    }

    pub(super) fn selected_moving_home(
        &self,
        visuals: &[Visual],
        selected: &BTreeSet<usize>,
        destination: Home,
    ) -> Vec<ItemPlacement> {
        let changing = visuals
            .iter()
            .filter(|v| selected.contains(&v.item.id))
            .filter_map(|v| self.homes.get(&v.item.id))
            .filter(|(_, home)| *home != destination);
        changing
            .map(|(item, _)| ItemPlacement {
                item: item.clone(),
                position: None,
            })
            .collect()
    }
    pub(super) fn selected(
        &self,
        visuals: &[Visual],
        selected: &BTreeSet<usize>,
    ) -> Vec<ItemPlacement> {
        visuals
            .iter()
            .filter(|v| selected.contains(&v.item.id))
            .filter_map(|v| self.homes.get(&v.item.id))
            .map(|(item, _)| ItemPlacement {
                item: item.clone(),
                position: None,
            })
            .collect()
    }

    pub(super) fn inspect(&self) -> Value {
        let r = |r: Rect| [r.left, r.top, r.right, r.bottom];
        json!({"desktop_placement_mode": self.desktop_mode, "snap_dip": SNAP, "create": null, "overflow_control": self.overflow_control.map(r), "pending_boxes": self.pending_boxes, "overflow": self.overflow.iter().filter_map(|id| self.homes.get(id).map(|(key, _)| key)).collect::<Vec<_>>(), "grid_stack_hidden": self.grid_stack_hidden.iter().filter_map(|id| self.homes.get(id).map(|(key, _)| key)).collect::<Vec<_>>(), "boxes": self.panels.iter().map(|panel| json!({
            "id": panel.id,"rect":r(panel.rect), "header":r(panel.header),"body":r(panel.body),
            "background":panel.background,
            "menu":r(panel.menu),"resize":r(panel.resize), "page":panel.page,
            "last_page":panel.last_page, "item_count":panel.item_count, "page_capacity":panel.page_capacity, "pages":panel.pages.map(|(back, next)| json!({"back":r(back),"next":r(next)})),
            "decorations": panel.decorations.iter().map(|tile| json!({"key":tile.key,"render_id":tile.instance,"cell":r(tile.cell),"icon":tile.visual.as_ref().map(|v|r(v.icon)),"hit_icon":tile.visual.as_ref().map(|v|r(v.item.icon)),"hit_label":tile.visual.as_ref().map(|v|r(v.item.label))})).collect::<Vec<_>>()
        })).collect::<Vec<_>>()})
    }
}

pub(super) fn gesture_bounds(
    profile: &Profile,
    original: Bounds,
    delta: Point,
    resize: bool,
) -> Bounds {
    let unit = |v| ((i64::from(v) * 96) / i64::from(profile.dpi)) as i32;
    let range = profile.grid.bounds;
    let w = dip(width(range), profile.dpi);
    let h = dip(height(range), profile.dpi);
    let dx = snap(unit(delta.x), SNAP);
    let dy = snap(unit(delta.y), SNAP);
    if resize {
        Bounds {
            width: (original.width + dx).clamp(
                original.width.clamp(1, 152),
                (w - original.x).max(original.width),
            ),
            height: (original.height + dy).clamp(
                original.height.clamp(1, 100),
                (h - original.y).max(original.height),
            ),
            ..original
        }
    } else {
        Bounds {
            x: (original.x + dx).clamp(0, (w - original.width).max(0)),
            y: (original.y + dy).clamp(0, (h - original.height).max(0)),
            ..original
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Press {
    Overflow,
    Shape {
        id: BoxId,
        origin: Point,
        bounds: Bounds,
        resize: bool,
    },
    Menu {
        id: BoxId,
        origin: Point,
        right: bool,
    },
}

pub(super) enum Intent {
    Commit(Command),
    Create,
    BoxMenu(BoxId, Point),
    MoveMenu,
    Overflow(Point),
    Dock(dock::Intent),
}

impl Model {
    pub(super) fn commit_organizer(&mut self, command: Command) -> Result<organizer::Commit> {
        self.commit_layout(command, None)
    }

    pub(super) fn commit_layout(
        &mut self,
        command: Command,
        staged: Option<(Ids, BTreeMap<organizer::ItemId, Entry>)>,
    ) -> Result<organizer::Commit> {
        let workspace = self
            .organizer
            .as_ref()
            .ok_or("收纳只在正式桌面的主显示器或正式预览中可用")?;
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
            Command::AddBox { title, bounds } => Command::AddBox {
                title,
                bounds: applied_bounds(&self.profile, panel_rect(&self.profile, bounds)?),
            },
            Command::SetBoxBounds { id, bounds } => Command::SetBoxBounds {
                id,
                bounds: applied_bounds(&self.profile, panel_rect(&self.profile, bounds)?),
            },
            Command::SetContainerForm {
                id,
                form: ContainerForm::Box,
                first_box_bounds,
            } => {
                let view = workspace
                    .model
                    .container_view(id)
                    .ok_or(organizer::ModelError::MissingBox(id))?;
                let first_box_bounds = if view.has_box_home {
                    first_box_bounds
                } else if let Some(bounds) = first_box_bounds {
                    Some(applied_bounds(
                        &self.profile,
                        panel_rect(&self.profile, bounds)?,
                    ))
                } else {
                    Some(
                        self.geometry
                            .available_box_bounds(&self.profile, view.members.len())?,
                    )
                };
                Command::SetContainerForm {
                    id,
                    form: ContainerForm::Box,
                    first_box_bounds,
                }
            }
            command => command,
        };
        let mut moving = BTreeSet::new();
        let mut exact_positions = Vec::new();
        let legacy_exact = matches!(
            &command,
            Command::PlaceItems {
                home: Home::Desktop,
                ..
            }
        );
        let into_box = match &command {
            Command::PlaceItems { items, home, .. } => {
                moving.extend(items.iter().map(|row| row.item.clone()));
                if *home == Home::Desktop {
                    exact_positions.extend(items.iter().filter_map(|row| {
                        row.position
                            .map(|position| (row.item.clone(), physical(&self.profile, position)))
                    }));
                }
                matches!(home, Home::Box(_))
            }
            Command::PlaceDesktopItems { items, .. } => {
                for row in items {
                    moving.insert(row.item.clone());
                    exact_positions.push((row.item.clone(), measured(&self.profile, row.pixels)));
                }
                false
            }
            Command::PlaceBoxItems { items, .. }
            | Command::AttachExternal {
                items,
                home: Home::Box(_),
                ..
            } => {
                moving.extend(items.iter().cloned());
                true
            }
            Command::PlaceBoxSelection { items, .. } => {
                moving.extend(
                    items
                        .iter()
                        .filter(|row| row.reference_from.is_none())
                        .map(|row| row.item.clone()),
                );
                true
            }
            Command::Place {
                item,
                home: Home::Box(_),
            } => {
                moving.insert(item.clone());
                true
            }
            _ => false,
        };
        let preserve_desktop = !exact_positions.is_empty()
            || (into_box
                && self
                    .geometry
                    .homes
                    .values()
                    .any(|(item, home)| *home == Home::Desktop && moving.contains(item)));
        let mut candidate = workspace.model.clone();
        let reveal_items = match &command {
            Command::PlaceBoxItems { id, items, .. } => Some((*id, items.clone())),
            Command::PlaceBoxSelection { id, items, .. } => {
                Some((*id, items.iter().map(|row| row.item.clone()).collect()))
            }
            Command::MoveBoxReference { to, item, .. } => Some((*to, vec![item.clone()])),
            _ => None,
        };
        let moved_references = match &command {
            Command::PlaceBoxSelection { id, items, .. } => Some((
                *id,
                items
                    .iter()
                    .filter_map(|row| row.reference_from.map(|from| (from, row.item.clone())))
                    .collect::<BTreeSet<_>>(),
            )),
            _ => None,
        };
        if let Some((_, staged)) = &staged {
            let mut rows: Vec<_> = organization::catalogue(&self.entries).collect();
            rows.extend(organization::catalogue(staged.values()).filter(|row| {
                !self
                    .entries
                    .iter()
                    .any(|existing| existing.identity == row.id)
            }));
            candidate.update_catalog(rows)?;
        }
        let selects_desktop_mode = matches!(&command, Command::SetDesktopPlacementMode { .. });
        let commit = candidate.apply(command)?;
        if commit.change.is_some() {
            if legacy_exact
                && exact_positions.iter().any(|(_, point)| {
                    self.visuals.iter().any(|visual| {
                        self.geometry
                            .homes
                            .get(&visual.item.id)
                            .is_some_and(|(item, home)| {
                                *home == Home::Desktop
                                    && !moving.contains(item)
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
            let new_entries =
                if candidate.layout().external() != workspace.model.layout().external() {
                    let mut merge = self.external_cache.clone();
                    if let Some((_, staged)) = &staged {
                        merge.extend(staged.clone());
                    }
                    let selected = super::transfer::combined(
                        self.entries
                            .iter()
                            .filter(|entry| entry.external.is_none())
                            .cloned()
                            .collect(),
                        &merge,
                        candidate.layout().external(),
                    );
                    if let Some((_, incoming)) = &staged
                        && incoming
                            .keys()
                            .any(|id| !selected.iter().any(|row| &row.identity == id))
                    {
                        return Err("外部来源已改变；未添加任何引用".into());
                    }
                    candidate.update_catalog(organization::catalogue(&selected))?;
                    Some(selected)
                } else {
                    None
                };
            let entries = new_entries.as_deref().unwrap_or(&self.entries);
            let mut projection = self.project(entries, Some(&candidate))?;
            let moving = &moving;
            let geometry = &self.geometry;
            let visible = &self.visuals;
            let displaced_by_change = |projection: &Projection| {
                let after: BTreeMap<_, _> = projection
                    .visuals
                    .iter()
                    .map(|v| (v.item.id, v.item.cell))
                    .collect();
                visible.iter().filter_map(move |before| {
                    let id = before.item.id;
                    let (item, home) = geometry.homes.get(&id)?;
                    (*home == Home::Desktop
                        && !moving.contains(item)
                        && after.get(&id) != Some(&before.item.cell))
                    .then_some((id, item))
                })
            };
            if preserve_desktop {
                let anchors: Vec<_> = displaced_by_change(&projection)
                    .filter_map(|(id, item)| {
                        self.geometry
                            .displaced_native
                            .get(&id)
                            .map(|&cell| (item.clone(), cell))
                    })
                    .collect();
                if !anchors.is_empty() {
                    candidate.retain_placement_anchors(&anchors)?;
                    projection = self.project(entries, Some(&candidate))?;
                }
            }
            if projection
                .geometry
                .pending_boxes
                .iter()
                .any(|id| !self.geometry.pending_boxes.contains(id))
            {
                return Err("盒子空间不足，或覆盖其他盒子".into());
            }
            if exact_positions.iter().any(|(item, wanted)| {
                !projection.visuals.iter().any(|v| {
                    v.item.cell == *wanted
                        && projection
                            .geometry
                            .homes
                            .get(&v.item.id)
                            .is_some_and(|(id, _)| id == item)
                })
            }) {
                return Err(PlacementError::Unavailable.into());
            }
            // A box compacts after a member leaves. Only untouched loose
            // items claim cells in the desktop layer.
            if preserve_desktop && displaced_by_change(&projection).next().is_some() {
                return Err(PlacementError::Occupied.into());
            }
            let revealed = reveal_items.and_then(|(id, items)| {
                projection
                    .geometry
                    .page_revealing(id, &items)
                    .map(|page| (id, page))
            });
            if let Some((id, page)) = revealed {
                let mut pages = self.dock.box_pages.clone();
                pages.insert(id, page);
                projection = self.project_on_pages(entries, Some(&candidate), &pages)?;
            }
            // A single commit order for every caller: validate both model and
            // visible addresses, atomically save, then publish both consumers.
            let bindings = staged.as_ref().map(|(ids, _)| ids).unwrap_or(&self.ids);
            candidate.remember_origins(bindings.origins(entries));
            workspace.save(&candidate)?;
            if let Some((ids, staged)) = staged {
                self.ids = ids;
                self.external_cache.extend(staged);
            }
            if let Some(entries) = new_entries {
                self.entries = entries;
                self.render.reset();
            }
            if let Some((id, page)) = revealed {
                self.dock.box_pages.insert(id, page);
            }
            self.organizer.as_mut().unwrap().model = candidate;
            if let Some((destination, moved)) = moved_references {
                let remapped = self
                    .geometry
                    .references
                    .iter()
                    .filter_map(|(&old, row)| {
                        if !moved.contains(&(row.box_id, row.item.clone())) {
                            return None;
                        }
                        projection
                            .geometry
                            .references
                            .iter()
                            .find(|(_, new)| new.box_id == destination && new.item == row.item)
                            .map(|(&new, _)| (old, new))
                    })
                    .collect();
                self.input.rebind_selection(&remapped);
            }
            self.install(projection);
        } else if selects_desktop_mode {
            // Choosing the inherited mode explicitly should survive a later
            // change to Explorer, without adding a layout revision.
            workspace.save_mode_if_new(&candidate)?;
        }
        self.last = json!({"kind":"organizer","commit":commit});
        Ok(commit)
    }

    pub(super) fn drag_grip(&self, point: Point, delta: Point) -> Option<DragGrip> {
        if let Some(grip) = &self.page_drag {
            return grip.still_owned(&self.geometry).then(|| grip.clone());
        }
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
        if let Some((id, mut before)) = self.dock_destination(point) {
            let items: Vec<_> = grip.items.iter().map(|row| row.identity.clone()).collect();
            if matches!(&before, Some(TileKey::Item {item}) if items.contains(item)) {
                before = None;
            }
            return DropPlan {
                command: Some(Command::PinItems {
                    id,
                    items,
                    sources: Vec::new(),
                    before,
                }),
                ..DropPlan::default()
            };
        }
        let pointed_icon = self.input.painted_hit(&self.hit_layout(), point);
        let mut plan =
            self.geometry
                .plan_grip(&self.profile, &self.visuals, grip, point, pointed_icon);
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

    pub(super) fn organizer_placement_preview(&self) -> Option<PlacementPreview> {
        self.organizer.as_ref()?;
        if let Some(preview) = &self.ole_placement {
            return Some(preview.clone());
        }
        let at = self.pointer?;
        if let Some((from, item)) = self.box_reference_drag() {
            // References have no valid loose desktop destination. They can
            // still follow the existing Dock/OLE routes outside box bodies.
            if self.dock_destination(at).is_some() {
                return None;
            }
            return self
                .geometry
                .plan_box_reference(&self.profile, from, item, at)
                .map(|plan| plan.preview);
        }
        let drag = self.input.drag()?;
        if self.dock_destination(at).is_some() {
            return Some(PlacementPreview::default());
        }
        if self.use_shell_folder(at) {
            return None;
        }
        let grip = self.drag_grip(at, drag.delta)?;
        Some(self.plan_primary_drop(&grip, at).preview)
    }

    pub(super) fn use_shell_folder(&self, at: Point) -> bool {
        self.shell_folder_at(at, self.input.selected()).is_some()
    }

    // The preview may give a loose fixture source to Shell. A contained
    // owner or a displayed reference makes the *whole* group logical.
    // Check this before translating instance IDs to their source paths.
    pub(super) fn shell_folder_at(&self, at: Point, sources: &BTreeSet<usize>) -> Option<usize> {
        if self.live
            || sources.is_empty()
            || self.dock_destination(at).is_some()
            || self.geometry.panel_at(at).is_some()
            || sources.iter().any(|id| {
                self.geometry.references.contains_key(id)
                    || matches!(self.geometry.homes.get(id), Some((_, Home::Box(_))))
            })
        {
            return None;
        }
        let layout = self.hit_layout();
        self.input.hit(&layout, at).filter(|id| {
            !sources.contains(id) && self.hits.iter().any(|item| item.id == *id && item.folder)
        })
    }

    pub(super) fn selection_into_box(&self, id: BoxId) -> Option<Command> {
        let selected = self.input.selected();
        let grip = self.geometry.capture_grip(
            &self.visuals,
            selected,
            *selected.first()?,
            Point::default(),
        )?;
        DragGrip::box_command(
            id,
            grip.items
                .iter()
                .filter(|row| row.home != Home::Box(id))
                .collect(),
            None,
        )
    }

    /// Some means the furniture owns this input; an empty intent still
    /// suppresses item/Explorer handling where a panel is painted.
    pub(super) fn organize_input(&mut self, event: Event) -> Option<Option<Intent>> {
        self.organizer.as_ref()?;
        match event {
            Event::Cancel | Event::Focus(false) => {
                self.organizer_press = None;
                self.organizer_aim = None;
                None
            }
            Event::LeftDown(point, mods, _) if !self.input.tracking() => {
                self.organizer_aim = None;
                let hit = self.input.hit(&self.hit_layout(), point);
                self.organizer_press = if self
                    .geometry
                    .overflow_control
                    .is_some_and(|r| r.contains(point))
                {
                    Some(Press::Overflow)
                } else if let Some(panel) = self.geometry.panel_at(point) {
                    if panel.menu.contains(point) {
                        Some(Press::Menu {
                            id: panel.id,
                            origin: point,
                            right: false,
                        })
                    } else if panel.header.contains(point) || panel.resize.contains(point) {
                        Some(Press::Shape {
                            id: panel.id,
                            origin: point,
                            bounds: panel.logical,
                            resize: panel.resize.contains(point),
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                if self.organizer_press.is_some() {
                    self.input.reset_click_pair();
                    return Some(None);
                }
                if hit.is_none()
                    && let Some(panel) = self.geometry.panel_at(point)
                {
                    let bounds = panel.marquee_bounds(&self.profile);
                    if bounds.contains(point) && !self.dock_furniture_at(point) {
                        let members =
                            self.geometry
                                .homes
                                .iter()
                                .filter_map(|(&id, (_, home))| {
                                    (*home == Home::Box(panel.id)).then_some(id)
                                })
                                .chain(self.geometry.references.iter().filter_map(|(&id, row)| {
                                    (row.box_id == panel.id).then_some(id)
                                }))
                                .collect();
                        self.input.begin_box_marquee(point, mods, bounds, members);
                        self.modifiers = mods;
                        self.hover = None;
                    } else {
                        self.input.reset_click_pair();
                    }
                    return Some(None);
                }
                None
            }
            Event::RightDown(point) if !self.input.tracking() => {
                if self
                    .geometry
                    .overflow_control
                    .is_some_and(|r| r.contains(point))
                {
                    self.organizer_press = Some(Press::Overflow);
                    return Some(None);
                }
                if let Some(panel) = self.geometry.panel_at(point)
                    && (panel.header.contains(point)
                        || panel.resize.contains(point)
                        || self.input.hit(&self.hit_layout(), point).is_none())
                {
                    self.input.reset_click_pair();
                    self.organizer_press = Some(Press::Menu {
                        id: panel.id,
                        origin: point,
                        right: true,
                    });
                    return Some(None);
                }
                None
            }
            Event::Move(point, _) if self.organizer_press.is_some() => {
                if let Some(Press::Shape {
                    id,
                    origin,
                    bounds,
                    resize,
                }) = self.organizer_press
                {
                    let size = gesture_bounds(
                        &self.profile,
                        bounds,
                        Point {
                            x: point.x - origin.x,
                            y: point.y - origin.y,
                        },
                        resize,
                    );
                    self.organizer_aim =
                        panel_rect(&self.profile, size).ok().filter(|frame| {
                            self.geometry.panels.iter().all(|other| {
                                other.id == id || frame.intersection(other.rect).is_none()
                            }) && self
                                .geometry
                                .reserved_boxes
                                .iter()
                                .all(|other| frame.intersection(*other).is_none())
                        });
                }
                Some(None)
            }
            Event::LeftUp(point, _, _) => {
                self.organizer_aim = None;
                if let Some(press) = self.organizer_press.take() {
                    return Some(match press {
                        Press::Overflow
                            if self
                                .geometry
                                .overflow_control
                                .is_some_and(|r| r.contains(point)) =>
                        {
                            Some(Intent::Overflow(point))
                        }
                        Press::Shape {
                            id,
                            origin,
                            bounds,
                            resize,
                        } if self.profile.limits.dragged(origin, point) => {
                            let next = gesture_bounds(
                                &self.profile,
                                bounds,
                                Point {
                                    x: point.x - origin.x,
                                    y: point.y - origin.y,
                                },
                                resize,
                            );
                            (next != bounds).then_some(Intent::Commit(Command::SetBoxBounds {
                                id,
                                bounds: next,
                            }))
                        }
                        Press::Menu {
                            id,
                            origin,
                            right: false,
                        } if !self.profile.limits.dragged(origin, point) => {
                            Some(Intent::BoxMenu(id, point))
                        }
                        _ => None,
                    });
                }
                let delta = self.input.organized_drag(point, self.profile.limits)?;
                if self.use_shell_folder(point) {
                    return None;
                }
                let plan = self
                    .drag_grip(point, delta)
                    .map_or_else(DropPlan::default, |grip| {
                        self.plan_primary_drop(&grip, point)
                    });
                let intent = plan.command.map(Intent::Commit);
                self.send(Event::Cancel);
                self.drag = None;
                self.effect = DROPEFFECT_NONE;
                Some(intent)
            }
            Event::RightUp(point) if self.organizer_press.is_some() => {
                Some(match self.organizer_press.take() {
                    Some(Press::Overflow)
                        if self
                            .geometry
                            .overflow_control
                            .is_some_and(|r| r.contains(point)) =>
                    {
                        Some(Intent::Overflow(point))
                    }
                    Some(Press::Menu {
                        id,
                        origin,
                        right: true,
                    }) if !self.profile.limits.dragged(origin, point) => {
                        Some(Intent::BoxMenu(id, point))
                    }
                    _ => None,
                })
            }
            _ => None,
        }
    }
}

impl Window {
    pub(super) fn organize(&self, window: HWND, intent: Intent) {
        if self.busy.replace(true) {
            return;
        }
        let result = self.execute_organizer(window, intent);
        self.host.install_external(&self.model.borrow().entries);
        self.busy.set(false);
        if let Err(error) = result {
            let placement_rejected = error.is::<PlacementError>();
            let message = error.to_string();
            self.model.borrow_mut().last = json!({"kind":if placement_rejected { "drop-blocked" } else { "error" },"message":message});
            if !placement_rejected {
                let message: Vec<_> = message.encode_utf16().chain([0]).collect();
                unsafe {
                    MessageBoxW(
                        Some(window),
                        windows::core::PCWSTR(message.as_ptr()),
                        w!("收纳"),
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

    pub(super) fn execute_organizer(&self, window: HWND, intent: Intent) -> Result<()> {
        match intent {
            Intent::Dock(intent) => self.execute_dock(window, intent)?,
            Intent::Commit(command) => {
                self.model.borrow_mut().commit_organizer(command)?;
            }
            Intent::Create => {
                let mut model = self.model.borrow_mut();
                let state = model
                    .organizer
                    .as_ref()
                    .ok_or("收纳不可用")?
                    .model
                    .snapshot();
                let name = (1..)
                    .map(|i| format!("盒子 {i}"))
                    .find(|name| state.boxes.iter().all(|view| view.title != *name))
                    .unwrap();
                let command = model.geometry.default_box(&model.profile, name)?;
                model.commit_organizer(command)?;
            }
            Intent::BoxMenu(id, point) => {
                let (title, background, move_in, from_here) = {
                    let model = self.model.borrow();
                    let snapshot = model
                        .organizer
                        .as_ref()
                        .ok_or("收纳不可用")?
                        .model
                        .snapshot();
                    let view = snapshot
                        .boxes
                        .into_iter()
                        .find(|view| view.id == id)
                        .ok_or("盒子已不存在")?;
                    let items = model.selection_into_box(id);
                    let from_here = model
                        .geometry
                        .selected(&model.visuals, model.input.selected())
                        .into_iter()
                        .filter(|row| {
                            model.geometry.homes.values().any(|(selected, home)| {
                                *home == Home::Box(id) && *selected == row.item
                            })
                        })
                        .collect::<Vec<_>>();
                    (view.title, view.background, items, from_here)
                };
                let menu = Menu::new()?;
                menu.add(1, "重命名…", true)?;
                let backgrounds = Menu::new()?;
                for (index, label, value) in [
                    (7, "透明", BoxBackground::Transparent),
                    (8, "半透明", BoxBackground::Translucent),
                    (9, "不透明", BoxBackground::Opaque),
                ] {
                    backgrounds.add(index, label, true)?;
                    backgrounds.check(index, background == value);
                }
                menu.add_submenu("背景…", backgrounds)?;
                menu.add(2, "将选中项目移入此盒\tCtrl+M", move_in.is_some())?;
                menu.add(3, "从盒子移出所选项目", !from_here.is_empty())?;
                menu.add(4, "解散盒子（保留文件）", true)?;
                menu.add(5, "转为 Dock", true)?;
                menu.add(6, "添加分隔线", true)?;
                let command = match menu.open(window, point)? {
                    1 => shell::prompt_box_title(window, &title)?
                        .map(|title| Command::RenameBox { id, title }),
                    2 => move_in,
                    3 => Some(Command::PlaceItems {
                        items: from_here,
                        home: Home::Desktop,
                        before: None,
                    }),
                    4 => Some(Command::DissolveBox { id }),
                    5 => Some(Command::SetContainerForm {
                        id,
                        form: ContainerForm::Dock,
                        first_box_bounds: None,
                    }),
                    6 => Some(Command::AddSeparator { id, before: None }),
                    7 => Some(Command::SetBoxBackground {
                        id,
                        background: BoxBackground::Transparent,
                    }),
                    8 => Some(Command::SetBoxBackground {
                        id,
                        background: BoxBackground::Translucent,
                    }),
                    9 => Some(Command::SetBoxBackground {
                        id,
                        background: BoxBackground::Opaque,
                    }),
                    _ => None,
                };
                if let Some(command) = command {
                    self.model.borrow_mut().commit_organizer(command)?;
                }
            }
            Intent::Overflow(point) => {
                let (rows, boxes, hidden) = {
                    let model = self.model.borrow();
                    let rows: Vec<_> = model
                        .entries
                        .iter()
                        .filter(|row| {
                            model.geometry.overflow.contains(&row.id)
                                || model.geometry.grid_stack_hidden.contains(&row.id)
                        })
                        .map(|row| (row.id, row.name.replace('&', "&&"), row.identity.clone()))
                        .collect();
                    let boxes = model
                        .organizer
                        .as_ref()
                        .ok_or("收纳不可用")?
                        .model
                        .snapshot()
                        .boxes
                        .into_iter()
                        .filter(|view| view.form == ContainerForm::Box)
                        .collect::<Vec<_>>();
                    let hidden = model.geometry.pending_boxes.clone();
                    (rows, boxes, hidden)
                };
                let menu = Menu::new()?;
                for (index, (_, name, _)) in rows.iter().enumerate() {
                    menu.add(index + 1, name, true)?;
                }
                for (index, id) in hidden.iter().enumerate() {
                    let view = boxes
                        .iter()
                        .find(|view| view.id == *id)
                        .ok_or("盒子已不存在")?;
                    menu.add(
                        rows.len() + index + 1,
                        &format!("{}（待放置）", view.title.replace('&', "&&")),
                        true,
                    )?;
                }
                menu.add(rows.len() + hidden.len() + 1, "新建盒子", true)?;
                let picked = menu.open(window, point)? as usize;
                if picked == 0 {
                    return Ok(());
                }
                if picked == rows.len() + hidden.len() + 1 {
                    return self.execute_organizer(window, Intent::Create);
                }
                if picked > rows.len() {
                    let id = *hidden.get(picked - rows.len() - 1).ok_or("盒子已不存在")?;
                    let view = boxes
                        .iter()
                        .find(|view| view.id == id)
                        .ok_or("盒子已不存在")?;
                    let actions = Menu::new()?;
                    actions.add(1, "重新摆放", true)?;
                    actions.add(2, "解散盒子（保留文件）", true)?;
                    actions.add(3, "转为 Dock", true)?;
                    let choice = actions.open(window, point)?;
                    let mut model = self.model.borrow_mut();
                    let command = match choice {
                        1 => Command::SetBoxBounds {
                            id,
                            bounds: model
                                .geometry
                                .available_box_bounds(&model.profile, view.members.len())?,
                        },
                        2 => Command::DissolveBox { id },
                        3 => Command::SetContainerForm {
                            id,
                            form: ContainerForm::Dock,
                            first_box_bounds: None,
                        },
                        _ => return Ok(()),
                    };
                    model.commit_organizer(command)?;
                    return Ok(());
                }
                let (id, _, item) = rows.get(picked - 1).ok_or("该项目已不在待放置列表")?;
                let actions = Menu::new()?;
                actions.add(1, "打开", true)?;
                for (index, view) in boxes.iter().enumerate() {
                    actions.add(
                        index + 2,
                        &format!("移至 {}", view.title.replace('&', "&&")),
                        true,
                    )?;
                }
                match actions.open(window, point)? as usize {
                    0 => {}
                    1 => self.execute(window, Action::Open(vec![*id]))?,
                    n => {
                        let home = Home::Box(boxes.get(n - 2).ok_or("盒子已不存在")?.id);
                        self.model
                            .borrow_mut()
                            .commit_organizer(Command::PlaceItems {
                                items: vec![ItemPlacement {
                                    item: item.clone(),
                                    position: None,
                                }],
                                home,
                                before: None,
                            })?;
                    }
                }
            }
            Intent::MoveMenu => {
                let (move_out, boxes, at) = {
                    let model = self.model.borrow();
                    let workspace = model.organizer.as_ref().ok_or("收纳不可用")?;
                    let has_references = model
                        .input
                        .selected()
                        .iter()
                        .any(|id| model.geometry.references.contains_key(id));
                    let move_out = if has_references {
                        Vec::new()
                    } else {
                        model.geometry.selected_moving_home(
                            &model.visuals,
                            model.input.selected(),
                            Home::Desktop,
                        )
                    };
                    let at = model
                        .input
                        .focus()
                        .and_then(|id| model.visuals.iter().find(|v| v.item.id == id))
                        .map_or(Point { x: 12, y: 12 }, |v| Point {
                            x: v.icon.left,
                            y: v.icon.bottom,
                        });
                    (
                        move_out,
                        workspace
                            .model
                            .containers()
                            .filter(|view| view.form == ContainerForm::Box)
                            .map(|view| (view.title.clone(), model.selection_into_box(view.id)))
                            .collect::<Vec<_>>(),
                        at,
                    )
                };
                if move_out.is_empty() && boxes.iter().all(|(_, plan)| plan.is_none()) {
                    return Ok(());
                }
                let menu = Menu::new()?;
                if !move_out.is_empty() {
                    menu.add(1, "移出盒子", true)?;
                }
                for (index, (title, plan)) in boxes.iter().enumerate() {
                    menu.add(index + 2, &title.replace('&', "&&"), plan.is_some())?;
                }
                let picked = menu.open(window, at)? as usize;
                let command = match picked {
                    0 => None,
                    1 if !move_out.is_empty() => Some(Command::PlaceItems {
                        items: move_out,
                        home: Home::Desktop,
                        before: None,
                    }),
                    n if n >= 2 => boxes.into_iter().nth(n - 2).and_then(|(_, plan)| plan),
                    _ => None,
                };
                if let Some(command) = command {
                    self.model.borrow_mut().commit_organizer(command)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn organizer_key(&self, window: HWND, virtual_key: u16, mods: Modifiers) -> bool {
        if !mods.ctrl || mods.alt || self.busy.get() || self.model.borrow().organizer.is_none() {
            return false;
        }
        let intent = match (virtual_key, mods.shift) {
            (0x4e | 0x42, true) => Intent::Create,
            (0x44, true) => Intent::Dock(dock::Intent::Manage(Point { x: 12, y: 12 })),
            (0x4d, false) => Intent::MoveMenu,
            (0x4d, true) => {
                let model = self.model.borrow();
                let Some(button) = model
                    .geometry
                    .overflow_control
                    .filter(|_| model.geometry.has_overflow())
                else {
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

    fn add_submenu(&self, title: &str, submenu: Self) -> Result<()> {
        let title: Vec<_> = title.encode_utf16().chain([0]).collect();
        unsafe {
            AppendMenuW(
                self.0,
                MF_POPUP | MF_STRING,
                submenu.0.0 as usize,
                windows::core::PCWSTR(title.as_ptr()),
            )?;
        }
        // Windows now owns the submenu with the containing HMENU.
        std::mem::forget(submenu);
        Ok(())
    }

    pub(super) fn check(&self, id: usize, checked: bool) {
        unsafe {
            CheckMenuItem(
                self.0,
                id as u32,
                (MF_BYCOMMAND | if checked { MF_CHECKED } else { MF_UNCHECKED }).0,
            );
        }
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

//! One bounded snapshot. The binary fields are little-endian, with opaque
//! object keys (not paths) and UTF-8 titles. The CRC includes magic/version.
use super::placement::{Anchor, Area};
use super::*;
use std::collections::HashSet;

const V1: &[u8] = b"IconLayer shelf 1\n";
const V2: &[u8] = b"IconLayer shelf 2\n";
const V3: &[u8] = b"IconLayer shelf 3\n";
const V9: &[u8] = b"IconLayer shelf 9\n";
const V8: &[u8] = b"IconLayer shelf 8\n";
const V7: &[u8] = b"IconLayer shelf 7\n";
const V6: &[u8] = b"IconLayer shelf 6\n";
const V5: &[u8] = b"IconLayer shelf 5\n";
const MAGIC: &[u8] = b"IconLayer shelf 4\n";
// Extend the old label byte without reducing the snapshot capacity.
const INLINE: u8 = 1;
const HOVER: u8 = 2;
const FIT: u8 = 4;
const TUNING: u8 = 8;
const AREA: u8 = 16;
const OVERRIDE: u8 = 32;
const HIDE_HEADING: u8 = 64;
const COLUMNS: u8 = 128;
pub const INVALID: &str = "收纳配置损坏或版本不兼容，未覆盖原文件";
pub const LIMIT: usize = 16 << 20;
const MAX_KEYS: usize = 100_000;

// Only custom values add bytes, so even a full v1/v2 file can still be saved.
fn tuning(s: Style) -> [i32; 6] {
    [
        s.lens_radius,
        s.lens_lift,
        s.wheel_distance,
        s.scroll_ms,
        s.edge_speed,
        s.hover_ms,
    ]
}

fn validate(ws: &Workspace) -> AppResult<()> {
    if !ws.has_room(0, 0) {
        return Err(INVALID.into());
    }
    let mut bindings = HashSet::new();
    if ws.exempt.len() > MAX_KEYS
        || ws
            .exempt
            .iter()
            .any(|id| id.is_empty() || id.len() > u16::MAX as usize)
    {
        return Err(INVALID.into());
    }
    let mut ids = HashSet::new();
    let mut fresh = |id| (1..=ws.last_id).contains(&id) && ids.insert(id);
    for p in &ws.panels {
        if !fresh(p.id)
            || !p.placement.valid()
            || !p.style.valid()
            || !p.tabs.iter().any(|t| t.id == p.active)
            || p.alternate.as_ref().is_some_and(|(pos, style, _)| {
                !pos.valid()
                    || !style.valid()
                    || (p.style.layout == Layout::Dock) == (style.layout == Layout::Dock)
            })
        {
            return Err(INVALID.into());
        }
        for t in &p.tabs {
            if t.browse.root.as_ref().is_some_and(|f| {
                f.path.is_empty()
                    || f.path.contains('\0')
                    || f.identity.is_empty()
                    || f.identity.len() > 96
            }) || t.widths.iter().any(|&w| w > 4096)
                || !fresh(t.id)
                || (t.binding != 0 && !bindings.insert(t.binding))
                || commands::title(&t.name).ok() != Some(t.name.as_str())
            {
                return Err(INVALID.into());
            }
        }
    }
    let mut keys = HashSet::new();
    let mut identities = HashSet::new();
    for k in ws.members() {
        if !binding::valid(k) || !keys.insert(k) {
            return Err(INVALID.into());
        }
        identities.insert(&k.identity);
    }
    if keys.len() + ws.peers.len() > MAX_KEYS
        || ws
            .peers
            .iter()
            .any(|k| !binding::valid(k) || keys.contains(k) || !identities.contains(&k.identity))
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn field(out: &mut Vec<u8>, bytes: &[u8]) -> AppResult<()> {
    let len = u16::try_from(bytes.len()).map_err(|_| INVALID)?;
    if out.len() + bytes.len() + 2 > LIMIT {
        return Err("收纳配置过大".into());
    }
    out.extend(len.to_le_bytes());
    out.extend(bytes);
    Ok(())
}

fn keys<'a>(
    out: &mut Vec<u8>,
    keys: impl ExactSizeIterator<Item = &'a ObjectKey>,
) -> AppResult<()> {
    out.extend((keys.len() as u32).to_le_bytes());
    for k in keys {
        field(out, &k.identity)?;
        field(out, &k.leaf)?;
    }
    Ok(())
}

fn presentation(
    out: &mut Vec<u8>,
    p: &Placement,
    s: Style,
    basis: Option<Area>,
    ws: &Workspace,
) -> AppResult<()> {
    let area = basis.or_else(|| ws.display.initial.get(&p.screen).copied());
    if area.is_some() {
        out[..MAGIC.len()].copy_from_slice(MAGIC);
    }
    field(out, p.screen.as_bytes())?;
    for i in [p.x, p.y, p.width, p.height] {
        out.extend(i.to_le_bytes());
    }
    let custom = tuning(s) != tuning(Style::new(s.layout));
    out.extend([
        s.layout as u8,
        s.edge as u8,
        s.material as u8,
        s.header as u8,
        s.dark as u8,
        (s.labels as u8 * INLINE)
            | (s.hover_labels as u8 * HOVER)
            | (s.fit_content as u8 * FIT)
            | (s.hide_heading as u8 * HIDE_HEADING)
            | ((s.columns != DetailColumns::ALL) as u8 * COLUMNS)
            | (custom as u8 * TUNING)
            | (area.is_some() as u8 * AREA)
            | (basis.is_some() as u8 * OVERRIDE),
        s.auto_collapse as u8,
    ]);
    out.extend(s.tint.to_le_bytes());
    out.extend(s.accent.to_le_bytes());
    if let Some(area) = area {
        if !area.valid() {
            return Err(INVALID.into());
        }
        out.extend(area.width.to_le_bytes());
        out.extend(area.height.to_le_bytes());
        out.extend(area.dpi.to_le_bytes());
    }
    for i in [
        s.transparency,
        s.header_height,
        s.icon_size,
        s.font_size,
        s.gap,
        s.radius,
        s.border,
        s.zoom,
        s.duration_ms,
        s.delay_ms,
    ] {
        // All ten validated fields fit in u16. This buys the reference
        // without crowding out a single member of a full legacy file.
        if area.is_some() {
            out.extend(u16::try_from(i).map_err(|_| INVALID)?.to_le_bytes());
        } else {
            out.extend(i.to_le_bytes());
        }
    }
    if s.columns != DetailColumns::ALL {
        out.push(s.columns.0);
    }
    if custom {
        for i in tuning(s) {
            out.extend(i.to_le_bytes());
        }
    }
    Ok(())
}

pub fn encode(ws: &Workspace) -> AppResult<Vec<u8>> {
    validate(ws)?;
    let mut out = V3.to_vec();
    out.extend(ws.last_id.to_le_bytes());
    out.extend((ws.panels.len() as u32).to_le_bytes());
    for p in &ws.panels {
        out.extend(p.id.to_le_bytes());
        out.extend(p.active.to_le_bytes());
        out.extend([
            p.locked as u8,
            p.collapsed as u8,
            p.alternate.is_some() as u8,
        ]);
        presentation(&mut out, &p.placement, p.style, p.anchor.basis, ws)?;
        if let Some((pos, style, anchor)) = &p.alternate {
            presentation(&mut out, pos, *style, anchor.basis, ws)?;
        }
        out.extend((p.tabs.len() as u32).to_le_bytes());
        for t in &p.tabs {
            out.extend(t.id.to_le_bytes());
            field(&mut out, t.name.as_bytes())?;
            keys(&mut out, t.members.iter())?;
        }
    }
    keys(&mut out, ws.peers.iter())?;
    // Keep writing v3/v4 until the user actually uses a new feature.
    let needs_details = |s: Style| s.layout == Layout::Details || s.hide_heading;
    let v9 = ws
        .panels
        .iter()
        .flat_map(|p| &p.tabs)
        .any(|t| t.widths != [0; 5]);
    let v8 = v9
        || ws
            .panels
            .iter()
            .flat_map(|p| &p.tabs)
            .any(|t| t.browse != Browse::default());
    let v7 = v8
        || ws.panels.iter().any(|p| {
            p.style.columns != DetailColumns::ALL
                || p.alternate
                    .as_ref()
                    .is_some_and(|(_, s, _)| s.columns != DetailColumns::ALL)
        });
    let v6 = v7
        || ws.panels.iter().any(|p| {
            needs_details(p.style)
                || p.alternate
                    .as_ref()
                    .is_some_and(|(_, s, _)| needs_details(*s))
                || p.tabs.iter().any(|t| {
                    t.sort
                        .is_some_and(|sort| sort.default_order() == crate::model::Sort::Extension)
                })
        });
    if v6
        || !ws.exempt.is_empty()
        || ws.panels.iter().any(|p| {
            p.style.layout == Layout::Columns
                || p.alternate
                    .as_ref()
                    .is_some_and(|(_, s, _)| s.layout == Layout::Columns)
                || p.tabs.iter().any(|t| t.sort.is_some() || t.binding != 0)
        })
    {
        out[..V5.len()].copy_from_slice(if v9 {
            V9
        } else if v8 {
            V8
        } else if v7 {
            V7
        } else if v6 {
            V6
        } else {
            V5
        });
        for tab in ws.panels.iter().flat_map(|p| &p.tabs) {
            out.push(crate::model::codec::sort_code(tab.sort));
            out.extend(tab.binding.to_le_bytes());
            if v8 {
                let opts = &tab.browse;
                out.push(
                    opts.external as u8
                        | (opts.confined as u8) << 1
                        | (opts.read_only as u8) << 2
                        | (opts.root.is_some() as u8) << 3,
                );
                if let Some(root) = &opts.root {
                    field(&mut out, root.path.as_bytes())?;
                    field(&mut out, root.identity.as_bytes())?;
                }
            }
            if v9 {
                for width in tab.widths {
                    out.extend(width.to_le_bytes());
                }
            }
        }
        out.extend((ws.exempt.len() as u32).to_le_bytes());
        for id in &ws.exempt {
            field(&mut out, id)?;
        }
    }
    if out.len() > LIMIT - 4 {
        return Err("收纳配置过大".into());
    }
    out.extend(crc32fast::hash(&out).to_le_bytes());
    Ok(out)
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> AppResult<[u8; N]> {
        let (part, rest) = self.0.split_first_chunk::<N>().ok_or(INVALID)?;
        self.0 = rest;
        Ok(*part)
    }

    fn one_of<T: Copy>(&mut self, choices: &[T]) -> AppResult<T> {
        choices
            .get(self.bytes::<1>()?[0] as usize)
            .copied()
            .ok_or_else(|| INVALID.into())
    }

    fn flag(&mut self) -> AppResult<bool> {
        self.one_of(&[false, true])
    }
    fn id(&mut self) -> AppResult<u64> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
    fn i32(&mut self) -> AppResult<i32> {
        Ok(i32::from_le_bytes(self.bytes()?))
    }

    fn count(&mut self, limit: &mut usize) -> AppResult<usize> {
        let count = u32::from_le_bytes(self.bytes()?) as usize;
        *limit = limit.checked_sub(count).ok_or(INVALID)?;
        Ok(count)
    }

    fn field(&mut self) -> AppResult<Vec<u8>> {
        let len = u16::from_le_bytes(self.bytes()?) as usize;
        Ok(self.0.split_off(..len).ok_or(INVALID)?.to_vec())
    }

    fn text(&mut self) -> AppResult<String> {
        String::from_utf8(self.field()?).map_err(|_| INVALID.into())
    }

    fn keys(&mut self, limit: &mut usize) -> AppResult<Vec<ObjectKey>> {
        let mut result = Vec::new();
        for _ in 0..self.count(limit)? {
            result.push(ObjectKey {
                identity: self.field()?,
                leaf: self.field()?,
            });
        }
        Ok(result)
    }

    fn presentation(
        &mut self,
        v5: bool,
        allowed: u8,
        ws: &mut Workspace,
    ) -> AppResult<(Placement, Style, Anchor)> {
        let p = Placement {
            screen: self.text()?,
            x: self.i32()?,
            y: self.i32()?,
            width: self.i32()?,
            height: self.i32()?,
        };
        let layouts = [
            Layout::Grid,
            Layout::List,
            Layout::Dock,
            Layout::Columns,
            Layout::Details,
        ];
        let layout = self.one_of(
            &layouts[..if allowed & HIDE_HEADING != 0 {
                5
            } else if v5 {
                4
            } else {
                3
            }],
        )?;
        let edge = self.one_of(&[Edge::Free, Edge::Top, Edge::Bottom, Edge::Left, Edge::Right])?;
        let material = self.one_of(&[Material::Glass, Material::Mist, Material::Solid])?;
        let header =
            self.one_of(&[Header::Classic, Header::Pill, Header::Minimal, Header::None])?;
        let dark = self.flag()?;
        let [flags] = self.bytes()?;
        if flags & !allowed != 0 || flags & OVERRIDE != 0 && flags & AREA == 0 {
            return Err(INVALID.into());
        }
        let auto_collapse = self.flag()?;
        let tint = u32::from_le_bytes(self.bytes()?);
        let accent = u32::from_le_bytes(self.bytes()?);
        let mut basis = None;
        if flags & AREA != 0 {
            let area = Area {
                width: self.i32()?,
                height: self.i32()?,
                dpi: u32::from_le_bytes(self.bytes()?),
            };
            if !area.valid() {
                return Err(INVALID.into());
            }
            if flags & OVERRIDE != 0 {
                basis = Some(area);
            } else if ws
                .display
                .initial
                .insert(p.screen.clone(), area)
                .is_some_and(|old| old != area)
            {
                return Err(INVALID.into());
            }
        }
        let mut number = || {
            if flags & AREA != 0 {
                Ok(i32::from(u16::from_le_bytes(self.bytes()?)))
            } else {
                self.i32()
            }
        };
        let mut s = Style {
            layout,
            edge,
            material,
            header,
            dark,
            labels: flags & INLINE != 0,
            hover_labels: flags & HOVER != 0,
            hide_heading: flags & HIDE_HEADING != 0,
            fit_content: flags & FIT != 0,
            auto_collapse,
            tint,
            accent,
            transparency: number()?,
            header_height: number()?,
            icon_size: number()?,
            font_size: number()?,
            gap: number()?,
            radius: number()?,
            border: number()?,
            zoom: number()?,
            duration_ms: number()?,
            delay_ms: number()?,
            ..Style::new(layout)
        };
        if flags & COLUMNS != 0 {
            let [bits] = self.bytes()?;
            if bits == 0 || bits & !DetailColumns::ALL.0 != 0 {
                return Err(INVALID.into());
            }
            s.columns = DetailColumns(bits);
        }
        if flags & TUNING != 0 {
            s.lens_radius = self.i32()?;
            s.lens_lift = self.i32()?;
            s.wheel_distance = self.i32()?;
            s.scroll_ms = self.i32()?;
            s.edge_speed = self.i32()?;
            s.hover_ms = self.i32()?;
        }
        Ok((
            p,
            s,
            Anchor {
                basis,
                ..Anchor::default()
            },
        ))
    }
}

pub fn decode(bytes: &[u8]) -> AppResult<Workspace> {
    let (body, checksum) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if bytes.len() > LIMIT || crc32fast::hash(body) != u32::from_le_bytes(*checksum) {
        return Err(INVALID.into());
    }
    let v9 = body.starts_with(V9);
    let v8 = v9 || body.starts_with(V8);
    let v7 = v8 || body.starts_with(V7);
    let v6 = v7 || body.starts_with(V6);
    let v5 = v6 || body.starts_with(V5);
    let (mut r, allowed) = if let Some(data) = body
        .strip_prefix(MAGIC)
        .or_else(|| body.strip_prefix(V5))
        .or_else(|| body.strip_prefix(V6))
        .or_else(|| body.strip_prefix(V7))
        .or_else(|| body.strip_prefix(V8))
        .or_else(|| body.strip_prefix(V9))
    {
        (
            Reader(data),
            INLINE
                | HOVER
                | FIT
                | TUNING
                | AREA
                | OVERRIDE
                | if v6 { HIDE_HEADING } else { 0 }
                | if v7 { COLUMNS } else { 0 },
        )
    } else if let Some(data) = body.strip_prefix(V3) {
        (Reader(data), INLINE | HOVER | FIT | TUNING)
    } else if let Some(data) = body.strip_prefix(V2) {
        (Reader(data), INLINE | HOVER | FIT)
    } else {
        (Reader(body.strip_prefix(V1).ok_or(INVALID)?), INLINE)
    };
    let mut ws = Workspace {
        last_id: r.id()?,
        ..Workspace::default()
    };
    let (mut panels_left, mut tabs_left, mut keys_left) = (MAX_PANELS, MAX_TABS, MAX_KEYS);
    for _ in 0..r.count(&mut panels_left)? {
        let id = r.id()?;
        let active = r.id()?;
        let locked = r.flag()?;
        let collapsed = r.flag()?;
        let has_alternate = r.flag()?;
        let (placement, style, anchor) = r.presentation(v5, allowed, &mut ws)?;
        let alternate = has_alternate
            .then(|| r.presentation(v5, allowed, &mut ws))
            .transpose()?;
        let mut tabs = Vec::new();
        for _ in 0..r.count(&mut tabs_left)? {
            tabs.push(Tab {
                id: r.id()?,
                name: r.text()?,
                sort: None,
                binding: 0,
                browse: Default::default(),
                widths: [0; 5],
                members: r.keys(&mut keys_left)?,
            });
        }
        ws.panels.push(Panel {
            id,
            active,
            locked,
            collapsed,
            placement,
            anchor,
            style,
            alternate,
            tabs,
        });
    }
    for k in r.keys(&mut keys_left)? {
        if !ws.peers.insert(k) {
            return Err(INVALID.into());
        }
    }
    if v5 {
        for tab in ws.panels.iter_mut().flat_map(|p| &mut p.tabs) {
            tab.sort = crate::model::codec::decode_sort(r.bytes::<1>()?[0]).ok_or(INVALID)?;
            if !v6
                && tab
                    .sort
                    .is_some_and(|s| s.default_order() == crate::model::Sort::Extension)
            {
                return Err(INVALID.into());
            }
            tab.binding = u128::from_le_bytes(r.bytes()?);
            if v8 {
                let flags = r.bytes::<1>()?[0];
                if flags > 15 {
                    return Err(INVALID.into());
                }
                tab.browse = Browse {
                    external: flags & 1 != 0,
                    confined: flags & 2 != 0,
                    read_only: flags & 4 != 0,
                    root: if flags & 8 != 0 {
                        Some(Folder {
                            path: r.text()?,
                            identity: r.text()?,
                        })
                    } else {
                        None
                    },
                };
            }
            if v9 {
                for width in &mut tab.widths {
                    *width = u16::from_le_bytes(r.bytes()?);
                }
            }
        }
        let mut remaining = MAX_KEYS;
        for _ in 0..r.count(&mut remaining)? {
            if !ws.exempt.insert(r.field()?) {
                return Err(INVALID.into());
            }
        }
    }
    if !r.0.is_empty()
        || !v5
            && allowed & AREA != 0
            && !ws.panels.iter().any(|p| {
                ws.basis(p).is_some()
                    || p.alternate.as_ref().is_some_and(|(pos, _, a)| {
                        a.basis.is_some() || ws.display.initial.contains_key(&pos.screen)
                    })
            })
    {
        return Err(INVALID.into());
    }
    validate(&ws)?;
    Ok(ws)
}

// Only displays.bin carries a temporary projection. Keep the ordinary
// shelf and manual-archive codecs unchanged so the preferred DIP placement
// is still their sole source of truth. The profile CRC covers this prefix.
pub fn encode_display(ws: &Workspace) -> AppResult<Vec<u8>> {
    let body = encode(ws)?;
    let mut out = vec![0];
    for (i, panel) in ws.panels.iter().enumerate() {
        if let Some((preferred, visible)) = panel.anchor.adjustment {
            out[0] += 1;
            out.push(i as u8);
            for r in [preferred, visible] {
                for v in [r.left, r.top, r.right, r.bottom] {
                    out.extend(v.to_le_bytes());
                }
            }
        }
    }
    out.extend(body);
    Ok(out)
}

pub fn decode_display(bytes: &[u8]) -> AppResult<Workspace> {
    use crate::model::Rect;
    let mut r = Reader(bytes);
    let mut adjustments = Vec::new();
    for _ in 0..r.bytes::<1>()?[0] {
        let index = r.bytes::<1>()?[0] as usize;
        let mut rect = || -> AppResult<Rect> {
            Ok(Rect {
                left: r.i32()?,
                top: r.i32()?,
                right: r.i32()?,
                bottom: r.i32()?,
            })
        };
        let preferred = rect()?;
        let visible = rect()?;
        let extent = |r: Rect| (r.right.checked_sub(r.left), r.bottom.checked_sub(r.top));
        if preferred.left >= preferred.right
            || preferred.top >= preferred.bottom
            || extent(preferred) != extent(visible)
        {
            return Err(INVALID.into());
        }
        adjustments.push((index, (preferred, visible)));
    }
    let mut ws = decode(r.0)?;
    for (index, value) in adjustments {
        let panel = ws.panels.get_mut(index).ok_or(INVALID)?;
        if panel.anchor.adjustment.replace(value).is_some() {
            return Err(INVALID.into());
        }
    }
    Ok(ws)
}

//! One bounded snapshot. The binary fields are little-endian, with opaque
//! object keys (not paths) and UTF-8 titles. The CRC includes magic/version.
use super::*;
use std::collections::HashSet;

const V1: &[u8] = b"IconLayer shelf 1\n";
const V2: &[u8] = b"IconLayer shelf 2\n";
const MAGIC: &[u8] = b"IconLayer shelf 3\n";
// Extend the old label byte without reducing the snapshot capacity.
const INLINE: u8 = 1;
const HOVER: u8 = 2;
const FIT: u8 = 4;
const TUNING: u8 = 8;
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
    let mut ids = HashSet::new();
    let mut fresh = |id| (1..=ws.last_id).contains(&id) && ids.insert(id);
    for p in &ws.panels {
        if !fresh(p.id)
            || !p.placement.valid()
            || !p.style.valid()
            || !p.tabs.iter().any(|t| t.id == p.active)
            || p.alternate.as_ref().is_some_and(|(pos, style)| {
                !pos.valid()
                    || !style.valid()
                    || (p.style.layout == Layout::Dock) == (style.layout == Layout::Dock)
            })
        {
            return Err(INVALID.into());
        }
        for t in &p.tabs {
            if !fresh(t.id) || commands::title(&t.name).ok() != Some(t.name.as_str()) {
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

fn presentation(out: &mut Vec<u8>, p: &Placement, s: Style) -> AppResult<()> {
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
            | (custom as u8 * TUNING),
        s.auto_collapse as u8,
    ]);
    out.extend(s.tint.to_le_bytes());
    out.extend(s.accent.to_le_bytes());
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
        out.extend(i.to_le_bytes());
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
    let mut out = MAGIC.to_vec();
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
        presentation(&mut out, &p.placement, p.style)?;
        if let Some((pos, style)) = &p.alternate {
            presentation(&mut out, pos, *style)?;
        }
        out.extend((p.tabs.len() as u32).to_le_bytes());
        for t in &p.tabs {
            out.extend(t.id.to_le_bytes());
            field(&mut out, t.name.as_bytes())?;
            keys(&mut out, t.members.iter())?;
        }
    }
    keys(&mut out, ws.peers.iter())?;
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

    fn presentation(&mut self, allowed: u8) -> AppResult<(Placement, Style)> {
        let p = Placement {
            screen: self.text()?,
            x: self.i32()?,
            y: self.i32()?,
            width: self.i32()?,
            height: self.i32()?,
        };
        let layout = self.one_of(&[Layout::Grid, Layout::List, Layout::Dock])?;
        let edge = self.one_of(&[Edge::Free, Edge::Top, Edge::Bottom, Edge::Left, Edge::Right])?;
        let material = self.one_of(&[Material::Glass, Material::Mist, Material::Solid])?;
        let header =
            self.one_of(&[Header::Classic, Header::Pill, Header::Minimal, Header::None])?;
        let dark = self.flag()?;
        let [flags] = self.bytes()?;
        if flags & !allowed != 0 {
            return Err(INVALID.into());
        }
        let mut s = Style {
            layout,
            edge,
            material,
            header,
            dark,
            labels: flags & INLINE != 0,
            hover_labels: flags & HOVER != 0,
            fit_content: flags & FIT != 0,
            auto_collapse: self.flag()?,
            tint: u32::from_le_bytes(self.bytes()?),
            accent: u32::from_le_bytes(self.bytes()?),
            transparency: self.i32()?,
            header_height: self.i32()?,
            icon_size: self.i32()?,
            font_size: self.i32()?,
            gap: self.i32()?,
            radius: self.i32()?,
            border: self.i32()?,
            zoom: self.i32()?,
            duration_ms: self.i32()?,
            delay_ms: self.i32()?,
            ..Style::new(layout)
        };
        if flags & TUNING != 0 {
            s.lens_radius = self.i32()?;
            s.lens_lift = self.i32()?;
            s.wheel_distance = self.i32()?;
            s.scroll_ms = self.i32()?;
            s.edge_speed = self.i32()?;
            s.hover_ms = self.i32()?;
        }
        Ok((p, s))
    }
}

pub fn decode(bytes: &[u8]) -> AppResult<Workspace> {
    let (body, checksum) = bytes.split_last_chunk::<4>().ok_or(INVALID)?;
    if bytes.len() > LIMIT || crc32fast::hash(body) != u32::from_le_bytes(*checksum) {
        return Err(INVALID.into());
    }
    let (mut r, allowed) = if let Some(data) = body.strip_prefix(MAGIC) {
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
        let (placement, style) = r.presentation(allowed)?;
        let alternate = has_alternate.then(|| r.presentation(allowed)).transpose()?;
        let mut tabs = Vec::new();
        for _ in 0..r.count(&mut tabs_left)? {
            tabs.push(Tab {
                id: r.id()?,
                name: r.text()?,
                members: r.keys(&mut keys_left)?,
            });
        }
        ws.panels.push(Panel {
            id,
            active,
            locked,
            collapsed,
            placement,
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
    if !r.0.is_empty() {
        return Err(INVALID.into());
    }
    validate(&ws)?;
    Ok(ws)
}

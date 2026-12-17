//! Named, bounded records. Unstyled desktops need no additional records.
use super::{AppResult, codec::INVALID};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord)]
pub enum Scope {
    #[default]
    Global,
    Panel(u64),
    Item(u64),
}

impl Scope {
    fn key(self) -> String {
        match self {
            Self::Global => "all".into(),
            Self::Panel(id) => format!("p{id:016x}"),
            Self::Item(id) => format!("i{id:016x}"),
        }
    }
    fn parse(t: &str) -> Option<Self> {
        if t == "all" {
            return Some(Self::Global);
        }
        if t.len() != 17 || !t.is_ascii() {
            return None;
        }
        let id = u64::from_str_radix(&t[1..], 16).ok()?;
        match &t[..1] {
            "p" => Some(Self::Panel(id)),
            "i" => Some(Self::Item(id)),
            _ => None,
        }
    }
}
macro_rules! choice {
    ($name:ident: $first:ident $(,$other:ident)*) => {
        #[derive(Debug,Clone,Copy,PartialEq,Eq,Default)]
        pub enum $name { #[default] $first, $($other),* }
        impl $name {
            pub const ALL:&'static [Self]=&[Self::$first,$(Self::$other),*];
            fn parse(s:&str)->Option<Self>{match s { stringify!($first)=>Some(Self::$first),$(stringify!($other)=>Some(Self::$other),)* _=>None}}
        }
    }
}
choice!(Shape: Original,Circle,Rounded,Square);
choice!(Plate: None,Circle,Rounded,Square);
choice!(Hover: System,Circle,Rounded,Off);
choice!(Selected: System,Fill,Outline,Both);
choice!(Check: System,Circle,Square);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Style {
    pub plate: Plate,
    pub hover: Hover,
    pub selected: Selected,
    pub check: Check,
    pub color: Option<u32>,
    pub opacity: u8,
    pub radius: u8,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            plate: Plate::None,
            hover: Hover::System,
            selected: Selected::System,
            check: Check::System,
            color: None,
            opacity: 36,
            radius: 10,
        }
    }
}
/// DIP radius, mask size and artwork scale in percent, translation as a
/// percentage of the unscaled square (positive = right/down).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub radius: i32,
    pub extent: i32,
    pub zoom: i32,
    pub x: i32,
    pub y: i32,
}
impl Default for Crop {
    fn default() -> Self {
        Self {
            radius: 10,
            extent: 100,
            zoom: 100,
            x: 0,
            y: 0,
        }
    }
}
impl Crop {
    pub const LIMITS: [(i32, i32); 5] = [(0, 64), (20, 100), (25, 300), (-50, 50), (-50, 50)];
    pub fn values(self) -> [i32; 5] {
        [self.radius, self.extent, self.zoom, self.x, self.y]
    }
    pub fn from_values(values: [i32; 5]) -> Option<Self> {
        let [radius, extent, zoom, x, y] = values;
        values
            .into_iter()
            .zip(Self::LIMITS)
            .all(|(n, (lo, hi))| (lo..=hi).contains(&n))
            .then_some(Self {
                radius,
                extent,
                zoom,
                x,
                y,
            })
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Styles {
    pub crops: BTreeMap<Scope, Crop>,
    pub shapes: BTreeMap<Scope, Shape>,
    pub global: Style,
    pub overrides: BTreeMap<Scope, Style>,
}
impl Styles {
    pub fn crop(&self, scope: Scope, parent: Scope) -> Crop {
        self.crops
            .get(&scope)
            .or_else(|| self.crops.get(&parent))
            .or_else(|| self.crops.get(&Scope::Global))
            .copied()
            .unwrap_or_default()
    }
    pub fn set_crop(&mut self, scope: Scope, value: Option<Crop>) {
        if let Some(v) = value {
            self.crops.insert(scope, v);
        } else {
            self.crops.remove(&scope);
        }
    }
    pub(crate) fn parse_crop(line: &str) -> Option<(Scope, Crop)> {
        let mut fields = line.strip_prefix("crop ")?.split(' ');
        let scope = Scope::parse(fields.next()?)?;
        let mut v = [0; 5];
        for n in &mut v {
            *n = fields.next()?.parse().ok()?;
        }
        if fields.next().is_some() {
            return None;
        }
        Some((scope, Crop::from_values(v)?))
    }

    pub fn shape(&self, scope: Scope, parent: Scope) -> Shape {
        self.shapes
            .get(&scope)
            .or_else(|| self.shapes.get(&parent))
            .or_else(|| self.shapes.get(&Scope::Global))
            .copied()
            .unwrap_or_default()
    }
    pub fn set_shape(&mut self, scope: Scope, shape: Option<Shape>) {
        if let Some(shape) = shape {
            self.shapes.insert(scope, shape);
        } else {
            self.shapes.remove(&scope);
        }
    }
    pub(crate) fn parse_shape(line: &str) -> Option<(Scope, Shape)> {
        let (key, value) = line.strip_prefix("shape ")?.split_once(' ')?;
        Some((Scope::parse(key)?, Shape::parse(value)?))
    }
    pub fn resolve(&self, scope: Scope, parent: Scope) -> Style {
        self.overrides
            .get(&scope)
            .or_else(|| self.overrides.get(&parent))
            .copied()
            .unwrap_or(self.global)
    }
    pub fn set(&mut self, scope: Scope, s: Style) {
        if scope == Scope::Global {
            self.global = s;
        } else {
            self.overrides.insert(scope, s);
        }
    }
    pub fn reset(&mut self, scope: Scope) {
        self.crops.remove(&scope);
        self.shapes.remove(&scope);
        if scope == Scope::Global {
            self.global = Style::default();
        } else {
            self.overrides.remove(&scope);
        }
    }
    pub(crate) fn write(&self, text: &mut String) -> AppResult<()> {
        for (&scope, c) in &self.crops {
            if Crop::from_values(c.values()).is_none() {
                return Err(INVALID.into());
            }
            let [r, e, z, x, y] = c.values();
            text.push_str(&format!("crop {} {r} {e} {z} {x} {y}\n", scope.key()));
        }
        for (&scope, shape) in &self.shapes {
            text.push_str(&format!("shape {} {shape:?}\n", scope.key()));
        }
        for (&scope, s) in std::iter::once((&Scope::Global, &self.global)).chain(&self.overrides) {
            if scope == Scope::Global {
                if self.overrides.contains_key(&scope) {
                    return Err(INVALID.into());
                }
                if *s == Style::default() {
                    continue;
                }
            }
            let target = scope.key();
            if s.opacity > 100 || s.radius > 32 || s.color.is_some_and(|c| c > 0xffffff) {
                return Err(INVALID.into());
            }
            let color = s
                .color
                .map_or_else(|| "theme".into(), |c| format!("{c:06x}"));
            text.push_str(&format!(
                "icons {target} {:?} {:?} {:?} {:?} {color} {} {}\n",
                s.plate, s.hover, s.selected, s.check, s.opacity, s.radius
            ));
        }
        Ok(())
    }
    pub(crate) fn parse(line: &str) -> Option<(Scope, Style)> {
        let fields: Vec<_> = line.split(' ').collect();
        let ["icons", target, p, h, s, c, color, o, r] = fields.as_slice() else {
            return None;
        };
        let scope = Scope::parse(target)?;
        let color = match *color {
            "theme" => None,
            t if t.len() == 6 => Some(u32::from_str_radix(t, 16).ok()?),
            _ => return None,
        };
        let opacity = o.parse().ok()?;
        let radius = r.parse().ok()?;
        if opacity > 100 || radius > 32 {
            return None;
        }
        Some((
            scope,
            Style {
                plate: Plate::parse(p)?,
                hover: Hover::parse(h)?,
                selected: Selected::parse(s)?,
                check: Check::parse(c)?,
                color,
                opacity,
                radius,
            },
        ))
    }
}

#[test]
fn inheritance_and_roundtrip() {
    use super::{Preferences, codec};
    let mut p = Preferences::default();
    let panel = Scope::Panel(3);
    let item = Scope::Item(7);
    let custom = Style {
        plate: Plate::Circle,
        hover: Hover::Off,
        selected: Selected::Both,
        check: Check::Square,
        color: Some(0x12abcd),
        opacity: 100,
        radius: 32,
    };
    p.icons.set_shape(Scope::Global, Some(Shape::Circle));
    p.icons.set_shape(panel, Some(Shape::Square));
    assert_eq!(p.icons.shape(item, panel), Shape::Square);
    p.icons.set_crop(
        panel,
        Some(Crop {
            radius: 17,
            extent: 80,
            zoom: 135,
            x: -20,
            y: 50,
        }),
    );
    assert_eq!(p.icons.crop(item, panel).x, -20);
    p.icons.set(panel, custom);
    p.icons.set(item, Style::default());
    let text = codec::encode(&p).unwrap();
    assert_eq!(codec::decode(&text).unwrap(), p);
    assert!(codec::decode(&text.replace("135 -20", "0 -20")).is_err());
    assert_eq!(p.icons.resolve(item, panel), Style::default());
    p.icons.reset(item);
    assert_eq!(p.icons.resolve(item, panel), custom);
    assert!(codec::decode(&text.replace("100 32", "101 32")).is_err());
    assert!(codec::decode(&text.replace("100 32", "100 33")).is_err());
}

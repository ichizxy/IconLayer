use super::super::TextKey;
use super::*;
use std::{collections::hash_map::Entry, sync::Arc};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, CreateFontIndirectW, DEFAULT_CHARSET, LOGFONTW,
};

#[derive(Clone, Copy)]
pub(super) struct Type {
    pub px: i32,
    pub ink: Option<u32>,
    pub strong: bool,
    pub tail: bool,
    /// Horizontal alignment: 0 = flush left, 255 = centred, 510 = flush right.
    pub center: u32,
    pub alpha: u32,
}

impl Type {
    pub fn new(px: i32, ink: Option<u32>) -> Self {
        Self {
            px,
            ink,
            strong: false,
            tail: false,
            center: 255,
            alpha: 255,
        }
    }
}

#[derive(Hash, Eq, PartialEq)]
struct Key {
    px: i32,
    ink: Option<u32>,
    strong: bool,
    tail: bool,
    limit: i32,
}

impl Key {
    fn scale(&self) -> i32 {
        // GDI may still return monochrome CJK runs at small sizes. Resolve
        // these once at twice the requested em. The desktop outline, on
        // the other hand, must remain exactly one physical pixel wide.
        if self.ink.is_some() && self.px <= 32 {
            2
        } else {
            1
        }
    }
}

fn resolve(image: Image) -> Image {
    use surface::mix;
    let (w, h) = (image.w / 2, image.h / 2);
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * image.w + x) * 2) as usize;
            let pair = |i: usize| mix(image.data[i], image.data[i + 1], 128);
            data.push(mix(pair(i), pair(i + image.w as usize), 128));
        }
    }
    Image { w, h, data }
}

#[derive(Default)]
pub(super) struct Cache {
    family: String,
    fonts: HashMap<(i32, bool), text::Font>,
    widths: HashMap<TextKey<'static, str, (i32, bool)>, i32>,
    glyphs: HashMap<TextKey<'static, str, Key>, Image>,
    // Only one pointer. Retain its run while the icon moves underneath.
    tooltip: Option<(TextKey<'static, str, Key>, Arc<Image>)>,
    bytes: usize,
}

pub(super) fn make_font(family: &str, px: i32, strong: bool) -> AppResult<text::Font> {
    let mut lf = LOGFONTW {
        lfHeight: -px,
        lfWeight: if strong { 600 } else { 400 },
        lfCharSet: DEFAULT_CHARSET,
        lfQuality: ANTIALIASED_QUALITY,
        ..Default::default()
    };
    for (slot, ch) in lf.lfFaceName.iter_mut().take(31).zip(family.encode_utf16()) {
        *slot = ch;
    }
    let font = unsafe { CreateFontIndirectW(&lf) };
    if font.is_invalid() {
        return Err("无法创建收纳盒字体".into());
    }
    Ok(text::Font(font))
}

impl Cache {
    pub fn select(&mut self, font: &text::LabelFont, fallback: &str) {
        let family = font.family.as_deref().unwrap_or(fallback);
        if self.family != family {
            *self = Self {
                family: family.to_owned(),
                ..Self::default()
            };
        }
    }

    fn font(&mut self, px: i32, strong: bool) -> AppResult<&text::Font> {
        Ok(match self.fonts.entry((px, strong)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(make_font(&self.family, px, strong)?),
        })
    }

    fn raster(&mut self, name: &str, key: &Key) -> AppResult<Image> {
        let scale = key.scale();
        let font = self.font(key.px * scale, key.strong)?;
        let (line, size) = if key.tail {
            text::shelf_name(font, name, key.limit)?
        } else {
            text::caption(font, name, key.limit)?
        };
        let image = text::raster_width(font, size.cy, &[line], false, key.ink, size.cx + 4)?;
        Ok(if scale == 2 { resolve(image) } else { image })
    }

    pub fn tooltip(&mut self, name: &str, px: i32, limit: i32, ink: u32) -> AppResult<Arc<Image>> {
        let key = TextKey::new(
            name,
            Key {
                px,
                limit,
                ink: Some(ink),
                strong: false,
                tail: false,
            },
        );
        if let Some((old, mask)) = &self.tooltip
            && old == &key
        {
            return Ok(mask.clone());
        }
        let scale = key.style.scale();
        let font = self.font(px * scale, false)?;
        let image = text::shelf_tooltip(font, name, limit * scale, ink)?;
        let mask = Arc::new(if scale == 2 { resolve(image) } else { image });
        self.tooltip = Some((key.into_owned(), mask.clone()));
        Ok(mask)
    }

    pub fn draw(&mut self, out: &mut Paint<'_>, r: Rect, name: &str, ty: Type) -> AppResult<()> {
        let Some(mut out) = out.clipped(r) else {
            return Ok(());
        };
        self.run(Some(&mut out), r, name, ty).map(|_| ())
    }

    /// Measurement and paint share glyph caching, fitting, scale and origin.
    pub(super) fn run(
        &mut self,
        out: Option<&mut Paint<'_>>,
        r: Rect,
        name: &str,
        ty: Type,
    ) -> AppResult<Option<Rect>> {
        if w(r) < 6 || h(r) < 5 || name.is_empty() {
            return Ok(None);
        }
        // The full run is independent of motion and available width. Only
        // clipped names need an additional (cluster-aware) fitted version.
        let mut key = Key {
            px: ty.px.max(1),
            ink: ty.ink,
            strong: ty.strong,
            tail: ty.tail,
            limit: 2048,
        };
        let scale = key.scale();
        key.limit *= scale;
        let measure = TextKey::new(name, (key.px * scale, key.strong));
        let full = if let Some(&width) = self.widths.get(&measure) {
            width
        } else {
            let font = self.font(key.px * scale, key.strong)?;
            let (_, size) = text::caption(font, name, key.limit)?;
            if self.widths.len() >= DESKTOP.limits().glyphs.entries {
                self.widths.clear();
            }
            self.widths.insert(measure.into_owned(), size.cx);
            size.cx
        };
        if full > (w(r) - 4) * scale {
            key.limit = ((w(r) - 4) / 4 * 4).max(1) * scale;
        }
        let key = TextKey::new(name, key);
        let temporary;
        let mask = if let Some(img) = self.glyphs.get(&key) {
            img
        } else {
            let image = self.raster(name, &key.style)?;
            if let Some(slot) =
                DESKTOP
                    .limits()
                    .glyphs
                    .insert_mask(self.bytes, self.glyphs.len(), image.data.len())
            {
                if slot.clear {
                    self.glyphs.clear();
                }
                self.bytes = slot.bytes;
                self.glyphs.entry(key.into_owned()).or_insert(image)
            } else {
                temporary = image;
                &temporary
            }
        };
        let x = r.left + (w(r) - mask.w) * ty.center as i32 / 510;
        let y = r.top + (h(r) - mask.h) / 2 + i32::from(scale == 1);
        if let Some(out) = out {
            out.image(mask.view(), x, y, mask.w, mask.h, ty.alpha);
        }
        Ok(r.intersection(rect(x, y, mask.w, mask.h)))
    }
}

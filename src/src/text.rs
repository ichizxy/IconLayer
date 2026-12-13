//! The Win32 adapter measures full words/grapheme clusters at each physical
//! DPI. The model alone decides which measured lines are visible and hittable.
use crate::{
    AppResult, Item,
    model::{MeasuredLabels, NativeTitle, Rect, Screen, metrics},
    pixels::{Dib, Image, fade, over},
};
use unicode_segmentation::UnicodeSegmentation;
use windows::Win32::{
    Foundation::{COLORREF, LPARAM, RECT, SIZE},
    Graphics::Gdi::*,
    UI::{
        Controls::DrawShadowText, HiDpi::SystemParametersInfoForDpi,
        WindowsAndMessaging::SPI_GETICONTITLELOGFONT,
    },
};

pub(crate) const MIN_LABEL_PT: u8 = 6;
pub(crate) const MAX_LABEL_PT: u8 = 24;

/// Each unset attribute follows the corresponding icon-title default.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct LabelFont {
    pub family: Option<String>,
    pub points: Option<u8>,
}

impl LabelFont {
    pub(crate) fn validate(&self) -> AppResult<()> {
        if self.family.as_deref().is_some_and(|name| {
            name.is_empty()
                || name.trim() != name
                || name.starts_with('@')
                || name.chars().any(char::is_control)
                || name.encode_utf16().count() >= 32
        }) {
            return Err("无效的桌面字体名称".into());
        }
        if self
            .points
            .is_some_and(|pt| !(MIN_LABEL_PT..=MAX_LABEL_PT).contains(&pt))
        {
            return Err(format!("桌面字号应为 {MIN_LABEL_PT}–{MAX_LABEL_PT} 磅"));
        }
        Ok(())
    }
}

fn face_name(name: &str) -> [u16; 32] {
    let mut face = [0; 32];
    for (dst, src) in face.iter_mut().zip(name.encode_utf16()) {
        *dst = src;
    }
    face
}

// CreateFontIndirectW can silently substitute an unrelated typeface. A
// removed family should follow the desktop default, retaining just the size.
fn installed(face: [u16; 32]) -> AppResult<bool> {
    unsafe extern "system" fn found(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        param: LPARAM,
    ) -> i32 {
        unsafe { *(param.0 as *mut bool) = true };
        0
    }
    let request = LOGFONTW {
        lfCharSet: DEFAULT_CHARSET,
        lfFaceName: face,
        ..Default::default()
    };
    let mut present = false;
    let dib = Dib::new(1, 1)?;
    unsafe {
        EnumFontFamiliesExW(
            dib.dc,
            &request,
            Some(found),
            LPARAM((&raw mut present) as isize),
            0,
        );
    }
    Ok(present)
}

pub struct Font(pub HFONT);

impl Font {
    pub(crate) fn for_label(spec: &LabelFont, dpi: u32, native: bool) -> AppResult<Self> {
        spec.validate()?;
        let mut lf = LOGFONTW::default();
        if native {
            unsafe {
                SystemParametersInfoForDpi(
                    SPI_GETICONTITLELOGFONT.0,
                    size_of::<LOGFONTW>() as u32,
                    Some((&raw mut lf).cast()),
                    0,
                    dpi,
                )
                .map_err(|e| format!("无法读取桌面图标字体: {e}"))?;
            }
        } else {
            lf.lfHeight = -metrics(dpi).font_px;
            lf.lfWeight = 400;
            lf.lfCharSet = DEFAULT_CHARSET;
            lf.lfQuality = ANTIALIASED_QUALITY;
            lf.lfFaceName = face_name("Microsoft YaHei UI");
        }
        if let Some(name) = &spec.family {
            let face = face_name(name);
            if installed(face)? {
                lf.lfFaceName = face;
                lf.lfCharSet = DEFAULT_CHARSET;
                lf.lfWidth = 0;
            }
        }
        if let Some(pt) = spec.points {
            // Negative height is the character em, not the entire line box.
            lf.lfHeight = -((i64::from(pt) * i64::from(dpi) + 36) / 72).max(1) as i32;
            lf.lfWidth = 0;
        }
        let font = unsafe { CreateFontIndirectW(&lf) };
        if font.is_invalid() {
            return Err("不能创建桌面图标字体".into());
        }
        Ok(Self(font))
    }

    pub(crate) fn desktop(dpi: u32) -> AppResult<Self> {
        Self::for_label(&LabelFont::default(), dpi, true)
    }

    pub fn line_px(&self) -> AppResult<i32> {
        let dib = Dib::new(1, 1)?;
        unsafe { SelectObject(dib.dc, self.0.into()) };
        Ok(size(dib.dc, "国Ag")?.cy)
    }

    pub fn new(dpi: u32) -> AppResult<Self> {
        Self::for_label(&LabelFont::default(), dpi, false)
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

fn size(dc: HDC, s: &str) -> AppResult<SIZE> {
    let mut size = SIZE::default();
    unsafe { GetTextExtentPoint32W(dc, &s.encode_utf16().collect::<Vec<_>>(), &mut size) }
        .ok()
        .map_err(|e| e.to_string())?;
    Ok(size)
}

fn wrap(dc: HDC, text: &str, width: i32) -> AppResult<Vec<String>> {
    let mut lines = vec![];
    let mut line = String::new();
    for cluster in text.graphemes(true) {
        let before = line.len();
        line.push_str(cluster);
        if before > 0 && size(dc, &line)?.cx > width {
            line.truncate(before);
            if cluster == "."
                && let Some((i, _)) = line.grapheme_indices(true).next_back()
                && i > 0
            {
                let tail = line.split_off(i);
                lines.push(line);
                line = tail + cluster;
                continue;
            }
            lines.push(line);
            line = cluster.to_owned();
        }
    }
    lines.push(line);
    Ok(lines)
}

/// A normal ListView label wraps at words and CJK boundaries. A focused
/// label also breaks an overlong word. Keep the full runs for expansion;
/// apply the compact row limit and ellipsis only when building a frame.
fn native_title(
    dc: HDC,
    name: &str,
    width: i32,
    line_px: i32,
) -> AppResult<(Vec<String>, NativeTitle)> {
    let mut text = name.encode_utf16().collect::<Vec<_>>();
    let area = RECT {
        right: width,
        bottom: line_px,
        ..Default::default()
    };
    let flags = DT_WORDBREAK | DT_NOPREFIX;
    let mut compact = area;
    let mut full = area;
    if !text.is_empty() {
        unsafe {
            if DrawTextW(dc, &mut text, &mut compact, flags | DT_CALCRECT) == 0
                || DrawTextW(
                    dc,
                    &mut text,
                    &mut full,
                    flags | DT_CALCRECT | DT_EDITCONTROL,
                ) == 0
            {
                return Err("无法测量桌面图标标题".into());
            }
        }
    }
    let title = NativeTitle {
        width: full.right.clamp(1, width),
        compact_lines: (compact.bottom / line_px).clamp(1, 2) as usize,
    };
    if full.bottom <= line_px {
        return Ok((vec![name.into()], title));
    }
    let mut lines = vec![];
    let mut start = 0;
    let mut rest = name;
    while !rest.is_empty() {
        let mut params = DRAWTEXTPARAMS {
            cbSize: size_of::<DRAWTEXTPARAMS>() as u32,
            ..Default::default()
        };
        let mut row = area;
        unsafe {
            DrawTextExW(
                dc,
                &mut text[start..],
                &mut row,
                flags | DT_EDITCONTROL,
                Some(&raw mut params),
            );
        }
        // uiLengthDrawn is in UTF-16 units. Snap back to a grapheme
        // boundary, always consuming at least one whole cluster.
        let mut bytes = 0;
        let mut units = 0;
        for cluster in rest.graphemes(true) {
            let next = units + cluster.encode_utf16().count();
            if bytes != 0 && next > params.uiLengthDrawn as usize {
                break;
            }
            bytes += cluster.len();
            units = next;
        }
        lines.push(rest[..bytes].to_owned());
        rest = &rest[bytes..];
        start += units;
    }
    Ok((lines, title))
}

pub(crate) fn measure_labels(
    items: &[Item],
    dpi: u32,
    spec: &LabelFont,
    native_width: Option<i32>,
) -> AppResult<MeasuredLabels> {
    let font = Font::for_label(spec, dpi, native_width.is_some())?;
    let dib = Dib::new(1, 1)?;
    unsafe { SelectObject(dib.dc, font.0.into()) };
    let line_px = size(dib.dc, "国Ag")?.cy;
    if !(1..=2048).contains(&line_px) {
        return Err("无效的桌面字体行高".into());
    }
    let mut labels = Vec::with_capacity(items.len());
    let mut titles = Vec::new();
    for item in items {
        if let Some(width) = native_width {
            let (lines, title) = native_title(dib.dc, &item.name, width, line_px)?;
            labels.push(lines);
            titles.push(title);
        } else {
            labels.push(wrap(dib.dc, &item.name, metrics(dpi).text_width)?);
        }
    }
    Ok(MeasuredLabels {
        line_px,
        labels,
        titles,
    })
}

pub fn measure(
    items: &[Item],
    id: String,
    work: Rect,
    dpi: u32,
    checkboxes: bool,
) -> AppResult<Screen> {
    let text = measure_labels(items, dpi, &LabelFont::default(), None)?;
    Ok(Screen {
        id,
        work,
        dpi,
        physical_dpi: dpi,
        line_px: text.line_px,
        labels: text.labels,
        checkboxes,
    })
}

fn fit(dc: HDC, line: &str, width: i32, clipped: bool) -> AppResult<String> {
    if !clipped {
        return Ok(line.into());
    }
    let mut fitted = format!("{line}...");
    for (index, _) in line.grapheme_indices(true).rev() {
        if size(dc, &fitted)?.cx <= width {
            break;
        }
        fitted.truncate(index);
        fitted.push_str("...");
    }
    Ok(fitted)
}

/// Keep both ends, including the extension and the often-distinguishing
/// characters just before it. Never slice a combined glyph to fit the gap.
fn middle_fit(dc: HDC, name: &str, width: i32) -> AppResult<String> {
    if size(dc, name)?.cx <= width {
        return Ok(name.into());
    }
    let clusters = name
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .chain([name.len()])
        .collect::<Vec<_>>();
    let cut = |n: usize| {
        let end = clusters[clusters.len() - 1 - n.div_ceil(2)];
        format!("{}…{}", &name[..clusters[n / 2]], &name[end..])
    };
    let (mut low, mut high) = (0, clusters.len() - 1);
    while high > low + 1 {
        let mid = (low + high) / 2;
        if size(dc, &cut(mid))?.cx <= width {
            low = mid;
        } else {
            high = mid;
        }
    }
    Ok(cut(low))
}

pub(crate) fn caption(font: &Font, name: &str, width: i32) -> AppResult<(String, SIZE)> {
    let dib = Dib::new(1, 1)?;
    unsafe { SelectObject(dib.dc, font.0.into()) };
    let text = middle_fit(dib.dc, name, width)?;
    let measured = size(dib.dc, &text)?;
    Ok((text, measured))
}

pub fn raster(
    dpi: u32,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
) -> AppResult<Image> {
    raster_width(
        &Font::new(dpi)?,
        line_px,
        lines,
        clipped,
        ink,
        metrics(dpi).text_width + 4,
    )
}

pub(crate) fn raster_native(
    dpi: u32,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
    w: i32,
) -> AppResult<Image> {
    raster_title(&Font::desktop(dpi)?, line_px, lines, clipped, ink, w)
}

/// The wallpaper isn't in the layer. Recover premultiplied coverage from
/// the same system shadow and glyphs painted on black and on white.
pub(crate) fn raster_title(
    font: &Font,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
    w: i32,
) -> AppResult<Image> {
    let h = line_px * lines.len() as i32 + 4;
    let mut mask = Dib::new(w, h)?;
    unsafe {
        SelectObject(mask.dc, font.0.into());
        SetTextColor(mask.dc, COLORREF(0xffffff));
        SetBkMode(mask.dc, TRANSPARENT);
    }
    let mut runs = lines
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let text = fit(
                mask.dc,
                s.trim_end_matches(' '),
                w - 4,
                clipped && i + 1 == lines.len(),
            )?;
            Ok(text.encode_utf16().collect::<Vec<_>>())
        })
        .collect::<AppResult<Vec<_>>>()?;
    let mut paint = |mask: &mut Dib, bg| -> AppResult<()> {
        mask.pixels().fill(bg);
        for (i, run) in runs.iter_mut().enumerate() {
            if run.is_empty() {
                continue;
            }
            let top = i as i32 * line_px;
            let mut r = RECT {
                left: 2,
                top,
                right: w - 2,
                bottom: top + line_px,
            };
            let flags = DT_CENTER | DT_SINGLELINE | DT_NOPREFIX;
            let result = unsafe {
                if ink.is_some() {
                    DrawTextW(mask.dc, run, &mut r, flags)
                } else {
                    DrawShadowText(
                        mask.dc,
                        run,
                        &r,
                        flags.0,
                        COLORREF(0xffffff),
                        COLORREF(0),
                        1,
                        1,
                    )
                }
            };
            if result == 0 {
                return Err("无法绘制桌面图标标题".into());
            }
        }
        Ok(())
    };
    paint(&mut mask, 0)?;
    let mut data = mask.pixels().to_vec();
    let gray = |p: u32| ((p & 255) + 2 * ((p >> 8) & 255) + ((p >> 16) & 255) + 2) / 4;
    if let Some(color) = ink {
        for p in &mut data {
            *p = fade(color, gray(*p));
        }
    } else {
        paint(&mut mask, 0xffffff)?;
        for (p, &white) in data.iter_mut().zip(mask.pixels().iter()) {
            // ClearType has different transmittance in each channel; use
            // a single alpha large enough to contain every color component.
            let peak = (*p & 255).max((*p >> 8) & 255).max((*p >> 16) & 255);
            let alpha = (255 - gray(white).saturating_sub(gray(*p))).max(peak);
            *p = (alpha << 24) | (*p & 0xffffff);
        }
    }
    Ok(Image { w, h, data })
}

pub(crate) fn raster_width(
    font: &Font,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
    w: i32,
) -> AppResult<Image> {
    let h = line_px * lines.len() as i32 + 4;
    let mut mask = Dib::new(w, h)?;
    unsafe {
        SelectObject(mask.dc, font.0.into());
        SetTextColor(mask.dc, COLORREF(0xffffff));
        SetBkMode(mask.dc, TRANSPARENT);
        for (i, line) in lines.iter().enumerate() {
            let fitted = fit(mask.dc, line, w - 4, clipped && i + 1 == lines.len())?;
            let x = (w - size(mask.dc, &fitted)?.cx) / 2;
            TextOutW(
                mask.dc,
                x,
                i as i32 * line_px + 1,
                &fitted.encode_utf16().collect::<Vec<_>>(),
            )
            .ok()
            .map_err(|e| e.to_string())?;
        }
    }
    // GDI writes coverage to RGB, not alpha. High contrast uses the system
    // ink as-is; ordinary labels must also work over an unknown wallpaper.
    let raw = mask.pixels();
    if let Some(ink) = ink {
        return Ok(Image {
            w,
            h,
            data: raw.iter().map(|p| fade(ink, p & 255)).collect(),
        });
    }
    let mut data = vec![0; raw.len()];
    for y in 0..h {
        for x in 1..w - 1 {
            let i = (y * w + x) as usize;
            let mut total = 0;
            for row in (y - 2).max(0)..=y {
                let p = (row * w + x) as usize;
                total += (raw[p - 1] & 255) + (raw[p] & 255) * 2 + (raw[p + 1] & 255);
            }
            // Keep the soft downward shadow. A one-physical-pixel rim follows
            // the nearest strokes, including their top and sides. Never blur
            // the white coverage itself or widen this rim with display DPI.
            let above = ((y - 1).max(0) * w + x) as usize;
            let below = ((y + 1).min(h - 1) * w + x) as usize;
            let adjacent = [i - 1, i + 1, above, below]
                .into_iter()
                .map(|p| raw[p] & 255)
                .max()
                .unwrap();
            // Cap the rim at 60% opacity: fully covered runs would otherwise
            // become a heavy black border, especially in dense CJK labels.
            let rim = (adjacent * 3 / 4).min(153);
            let shadow = (total / 18).max(rim) << 24;
            data[i] = over(shadow, fade(0xffffffff, raw[i] & 255));
        }
    }
    Ok(Image { w, h, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requested(font: &Font) -> LOGFONTW {
        let mut lf = LOGFONTW::default();
        let bytes = size_of::<LOGFONTW>() as i32;
        assert_eq!(
            unsafe { GetObjectW(font.0.into(), bytes, Some((&raw mut lf).cast())) },
            bytes
        );
        lf
    }

    #[test]
    fn label_font_changes_only_requested_axes_and_missing_faces_keep_the_size() -> AppResult<()> {
        let spec = LabelFont {
            family: Some("Consolas".into()),
            points: None,
        };
        for dpi in [96, 120, 144, 192] {
            let mut system = LOGFONTW::default();
            unsafe {
                SystemParametersInfoForDpi(
                    SPI_GETICONTITLELOGFONT.0,
                    size_of::<LOGFONTW>() as u32,
                    Some((&raw mut system).cast()),
                    0,
                    dpi,
                )
                .map_err(|e| e.to_string())?;
            }
            let base = requested(&Font::desktop(dpi)?);
            assert_eq!(base.lfHeight, system.lfHeight);
            assert_eq!(base.lfFaceName, system.lfFaceName);
            let family = requested(&Font::for_label(&spec, dpi, true)?);
            assert_eq!(family.lfHeight, base.lfHeight);
            assert_eq!(family.lfFaceName, face_name("Consolas"));
            for pt in [MIN_LABEL_PT, 11, MAX_LABEL_PT] {
                let points = Some(pt);
                let font = Font::for_label(
                    &LabelFont {
                        family: None,
                        points,
                    },
                    dpi,
                    true,
                )?;
                let sized = requested(&font);
                assert_eq!(sized.lfFaceName, base.lfFaceName);
                assert_eq!(-sized.lfHeight, ((u32::from(pt) * dpi + 36) / 72) as i32);
                let missing = LabelFont {
                    family: Some("Unavailable-IconLayer-Face".into()),
                    points,
                };
                assert_eq!(requested(&Font::for_label(&missing, dpi, true)?), sized);
                println!(
                    "{dpi} dpi, {pt} pt: em={} line={}",
                    -sized.lfHeight,
                    font.line_px()?
                );
            }
        }
        for bad in ["", " name", "name\0x", "@vertical", &"a".repeat(32)] {
            assert!(
                LabelFont {
                    family: Some(bad.into()),
                    points: None
                }
                .validate()
                .is_err()
            );
        }
        for bad in [0, 5, 25, 255] {
            assert!(
                LabelFont {
                    family: None,
                    points: Some(bad)
                }
                .validate()
                .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn wrapped_runs_keep_clusters_across_user_sizes_and_native_and_preview_fonts() -> AppResult<()>
    {
        let items = ["Project Q4 2026.txt", "春日会计报告编辑版e\u{301}.txt"].map(|name| Item {
            name: name.into(),
            source: Default::default(),
        });
        for width in [Some(111), None] {
            let measure = |pt| {
                measure_labels(
                    &items,
                    144,
                    &LabelFont {
                        family: Some("Consolas".into()),
                        points: Some(pt),
                    },
                    width,
                )
            };
            let small = measure(MIN_LABEL_PT)?;
            let large = measure(MAX_LABEL_PT)?;
            assert!(large.line_px > small.line_px);
            for (id, item) in items.iter().enumerate() {
                assert!(small.labels[id].len() < large.labels[id].len());
                assert!(
                    large.labels[id]
                        .iter()
                        .flat_map(|s| s.graphemes(true))
                        .eq(item.name.graphemes(true))
                );
                println!(
                    "{width:?} {}: {:?} -> {:?}",
                    item.name, small.labels[id], large.labels[id]
                );
            }
        }
        Ok(())
    }

    #[test]
    fn native_compact_words_keep_full_graphemes_and_system_shadow() {
        let font = Font::desktop(144).unwrap();
        let dib = Dib::new(1, 1).unwrap();
        unsafe { SelectObject(dib.dc, font.0.into()) };
        let line = size(dib.dc, "国Ag").unwrap().cy;
        for name in [
            "2.zip",
            "校外住宿文件.zip",
            "uiPSF-main.zip",
            "MRA-SecMRA-deconvolution.zip",
            "super-agent_delegate-execution.zip",
            "Annual Report 2026 12 Final.zip",
            "数据e\u{301}👨‍👩‍👧文件12345.zip",
        ] {
            let (runs, title) = native_title(dib.dc, name, 111, line).unwrap();
            assert_eq!(runs.concat(), name);
            assert!(
                runs.iter()
                    .flat_map(|s| s.graphemes(true))
                    .eq(name.graphemes(true))
            );
            let n = title.compact_lines.min(runs.len());
            let clipped = n < runs.len();
            if name.is_ascii() && !name.contains(' ') {
                assert_eq!(n, 1);
            }
            let shown = fit(dib.dc, &runs[n - 1], title.width, clipped).unwrap();
            println!(
                "{name}: {runs:?} compact={n} width={} last={shown:?} clipped={clipped}",
                title.width
            );
            if clipped {
                assert!(shown.ends_with("..."));
            }
            let render =
                |ink| raster_native(144, line, &runs[..n], clipped, ink, title.width + 4).unwrap();
            let normal = render(None);
            let contrast = render(Some(0xffffffff));
            assert!(normal.data.iter().all(|p| {
                [0, 8, 16]
                    .into_iter()
                    .all(|s| ((p >> s) & 255u32) <= p >> 24)
            }));
            assert!(normal.data.iter().any(|p| p >> 24 > 0 && p & 0xffffff == 0));
            assert!(contrast.data.iter().any(|p| p >> 24 > 0));
            assert!(contrast.data.iter().all(|p| p >> 24 == p & 255));
        }
    }

    #[test]
    fn compact_caption_keeps_both_ends_at_grapheme_boundaries() {
        let font = Font::new(144).unwrap();
        let dib = Dib::new(1, 1).unwrap();
        unsafe { SelectObject(dib.dc, font.0.into()) };
        let name = "报告e\u{301}👨‍👩‍👧相同前缀不同版本01.txt";
        for width in 105..230 {
            let text = middle_fit(dib.dc, name, width).unwrap();
            assert!(size(dib.dc, &text).unwrap().cx <= width);
            assert!(text.ends_with(".txt"));
            if let Some((start, end)) = text.split_once('…') {
                let mut clusters = name.graphemes(true);
                assert!(start.graphemes(true).all(|g| Some(g) == clusters.next()));
                assert!(
                    end.graphemes(true)
                        .rev()
                        .all(|g| Some(g) == clusters.next_back())
                );
            } else {
                assert_eq!(text, name);
            }
        }
    }

    #[test]
    fn wrapping_preserves_composed_graphemes() {
        let dc = Dib::new(1, 1).unwrap();
        let lines = wrap(dc.dc, "a\u{301}👨‍👩‍👧文", 1).unwrap();
        assert_eq!(lines, ["a\u{301}", "👨‍👩‍👧", "文"]);
    }

    #[test]
    fn ellipsis_fits_measured_clusters_only_when_clipped() {
        let font = Font::new(144).unwrap();
        let dib = Dib::new(1, 1).unwrap();
        unsafe {
            SelectObject(dib.dc, font.0.into());
        }
        for tail in ["a\u{301}", "👨‍👩‍👧", "中", "W"] {
            let width = size(dib.dc, "文件Ab...").unwrap().cx;
            let input = format!("文件Ab{tail}");
            assert_eq!(fit(dib.dc, &input, width, true).unwrap(), "文件Ab...");
        }
        assert_eq!(fit(dib.dc, "留白…", 110, false).unwrap(), "留白…");
    }
}

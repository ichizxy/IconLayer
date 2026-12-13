//! The Win32 adapter measures full words/grapheme clusters at each physical
//! DPI. The model alone decides which measured lines are visible and hittable.
use crate::{
    AppResult, Item,
    model::{NativeTitle, Rect, Screen, metrics},
    pixels::{Dib, Image, fade, over},
};
use unicode_segmentation::UnicodeSegmentation;
use windows::{
    Win32::{
        Foundation::{COLORREF, RECT, SIZE},
        Graphics::Gdi::*,
        UI::{
            Controls::DrawShadowText, HiDpi::SystemParametersInfoForDpi,
            WindowsAndMessaging::SPI_GETICONTITLELOGFONT,
        },
    },
    core::w,
};

pub struct Font(pub HFONT);

impl Font {
    pub(crate) fn desktop(dpi: u32) -> AppResult<Self> {
        let mut lf = LOGFONTW::default();
        unsafe {
            SystemParametersInfoForDpi(
                SPI_GETICONTITLELOGFONT.0,
                size_of::<LOGFONTW>() as u32,
                Some((&raw mut lf).cast()),
                0,
                dpi,
            )
            .map_err(|e| format!("无法读取桌面图标字体: {e}"))?;
            let font = CreateFontIndirectW(&lf);
            if font.is_invalid() {
                return Err("不能创建桌面图标字体".into());
            }
            Ok(Self(font))
        }
    }

    pub fn line_px(&self) -> AppResult<i32> {
        let dib = Dib::new(1, 1)?;
        unsafe { SelectObject(dib.dc, self.0.into()) };
        Ok(size(dib.dc, "国Ag")?.cy)
    }

    pub fn new(dpi: u32) -> AppResult<Self> {
        let handle = unsafe {
            CreateFontW(
                -metrics(dpi).font_px,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Microsoft YaHei UI"),
            )
        };
        if handle.is_invalid() {
            return Err("不能创建桌面字体".into());
        }
        Ok(Self(handle))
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

pub(crate) fn measure_native(
    items: &[Item],
    id: String,
    work: Rect,
    dpi: u32,
    checkboxes: bool,
    width: i32,
) -> AppResult<(Screen, Vec<NativeTitle>)> {
    let font = Font::desktop(dpi)?;
    let dib = Dib::new(1, 1)?;
    unsafe { SelectObject(dib.dc, font.0.into()) };
    let line_px = size(dib.dc, "国Ag")?.cy;
    let mut labels = Vec::with_capacity(items.len());
    let mut titles = Vec::with_capacity(items.len());
    for item in items {
        let (lines, title) = native_title(dib.dc, &item.name, width, line_px)?;
        labels.push(lines);
        titles.push(title);
    }
    Ok((
        Screen {
            id,
            work,
            dpi,
            physical_dpi: dpi,
            line_px,
            labels,
            checkboxes,
        },
        titles,
    ))
}

pub fn measure(
    items: &[Item],
    id: String,
    work: Rect,
    dpi: u32,
    checkboxes: bool,
) -> AppResult<Screen> {
    let font = Font::new(dpi)?;
    let dib = Dib::new(1, 1)?;
    unsafe {
        SelectObject(dib.dc, font.0.into());
    }
    let line_px = size(dib.dc, "国Ag")?.cy;
    let labels = items
        .iter()
        .map(|i| wrap(dib.dc, &i.name, metrics(dpi).text_width))
        .collect::<AppResult<_>>()?;
    Ok(Screen {
        id,
        work,
        dpi,
        physical_dpi: dpi,
        line_px,
        labels,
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

pub(crate) fn caption(dpi: u32, name: &str, width: i32) -> AppResult<(String, SIZE)> {
    let font = Font::new(dpi)?;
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
        dpi,
        line_px,
        lines,
        clipped,
        ink,
        metrics(dpi).text_width + 4,
    )
}

/// The wallpaper isn't in the layer. Recover premultiplied coverage from
/// the same system shadow and glyphs painted on black and on white.
pub(crate) fn raster_native(
    dpi: u32,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
    w: i32,
) -> AppResult<Image> {
    let font = Font::desktop(dpi)?;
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
    dpi: u32,
    line_px: i32,
    lines: &[String],
    clipped: bool,
    ink: Option<u32>,
    w: i32,
) -> AppResult<Image> {
    let font = Font::new(dpi)?;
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

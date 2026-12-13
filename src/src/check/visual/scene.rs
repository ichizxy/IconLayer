//! Feed the actual transparent layer to two independent consumers: GDI's
//! source-alpha blend over generated pixels, and a numeric RGB oracle.
#[cfg(test)]
mod labels;

use super::*;
use unicode_segmentation::UnicodeSegmentation;
use windows::Win32::Graphics::Gdi::{AC_SRC_ALPHA, AlphaBlend, BLENDFUNCTION};

const DARK: u32 = 0xff132235;
const HC: Contrast = Contrast {
    window: 0xff000000,
    text: 0xffffffff,
    highlight: 0xffffff00,
    active_text: 0xff000000,
};

#[derive(Clone, Copy)]
enum Paper {
    Light,
    Dark,
    Pattern,
}
impl Paper {
    fn pixel(self, x: i32, y: i32) -> u32 {
        match self {
            Self::Light => 0xfff8f9fb,
            Self::Dark => DARK,
            Self::Pattern => {
                // Fixed hard edges and fine detail with broad bright/dark bands.
                let i = (((x + 2 * y) / 60) ^ ((x - y).div_euclid(81))) & 3;
                let tint = ((x * 17 + y * 31) & 15) as u32;
                [0xff12253b, 0xffc77549, 0xffece8df, 0xff10716b][i as usize] + tint * 0x10101
            }
        }
    }
}

fn composite(canvas: &mut Canvas, paper: Paper) -> AppResult<(Image, u32)> {
    let (w, h) = (canvas.dib.w, canvas.dib.h);
    let mut target = Dib::new(w, h)?;
    for (i, p) in target.pixels().iter_mut().enumerate() {
        *p = paper.pixel(i as i32 % w, i as i32 / w);
    }
    let blend = BLENDFUNCTION {
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    unsafe { AlphaBlend(target.dc, 0, 0, w, h, canvas.dib.dc, 0, 0, w, h, blend) }
        .ok()
        .map_err(error)?;
    let output = target.image();
    let mut worst = 0;
    for (i, (&src, &actual)) in canvas.dib.pixels().iter().zip(&output.data).enumerate() {
        let bg = paper.pixel(i as i32 % w, i as i32 / w);
        for s in [0, 8, 16] {
            let channel = |c: u32| (c >> s) & 255u32;
            let expected = channel(src) + (channel(bg) * (255 - (src >> 24)) + 127) / 255;
            worst = worst.max(expected.abs_diff(channel(actual)));
        }
    }
    Ok((output, worst))
}

fn lum(p: u32) -> f64 {
    let channel = |s| {
        let v = f64::from((p >> s) & 255u32) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055_f64).powf(2.4)
        }
    };
    channel(16) * 0.2126 + channel(8) * 0.7152 + channel(0) * 0.0722
}

// A local legibility guardrail, not a claim about accessibility compliance.
// For each opaque-ish stroke sample find the strongest contrast within two
// physical pixels, including a potential outline/shadow. Return the worst
// label, not the average across a mostly empty image.
fn legibility(image: &Image, desktop: &Desktop) -> AppResult<(usize, usize)> {
    let mut worst = (101, 0);
    for f in desktop.frames() {
        let white = Some(0xffffffff);
        let mask = if desktop.native_pixels() {
            crate::text::raster_native(
                f.dpi,
                f.line_px,
                &f.lines,
                f.clipped,
                white,
                width(f.label) + 4,
            )?
        } else {
            crate::text::raster(f.dpi, f.line_px, &f.lines, f.clipped, white)?
        };
        let mut n = 0;
        let mut clear = 0;
        let at = |x: i32, y: i32| lum(image.data[(y * image.w + x) as usize]) + 0.05;
        for (i, alpha) in mask.data.iter().enumerate() {
            if alpha >> 24 < 192 {
                continue;
            }
            let x = f.label.left - 2 + i as i32 % mask.w;
            let y = f.label.top + i as i32 / mask.w;
            n += 1;
            if !(0..image.w).contains(&x) || !(0..image.h).contains(&y) {
                continue;
            }
            let l = at(x, y);
            let ok = ((y - 2).max(0)..=(y + 2).min(image.h - 1)).any(|yy| {
                ((x - 2).max(0)..=(x + 2).min(image.w - 1)).any(|xx| {
                    let near = at(xx, yy);
                    l.max(near) >= 3. * l.min(near)
                })
            });
            clear += usize::from(ok);
        }
        worst = worst.min((clear * 100 / n.max(1), f.id));
    }
    Ok(worst)
}

fn glyphs(f: &Frame, name: &str) -> AppResult<bool> {
    let mut at = 0;
    let intact = f.lines.iter().all(|line| {
        at += line.len();
        at == name.len() || name.grapheme_indices(true).any(|(i, _)| i == at)
    });
    let ink = |s: &str| {
        crate::text::raster(f.dpi, f.line_px, &[s.into()], false, Some(0xffffffff)).map(|i| i.data)
    };
    let bike = ink("🚲")?;
    Ok(intact
        && !f.clipped
        && f.lines.concat() == name
        && bike.iter().any(|&a| a > 0)
        && bike != ink("�")?
        && bike != ink("😃")?
        && ink("e\u{301}")? != ink("e")?)
}

fn content(
    report: &mut Report,
    images: &Images,
    layer: &Image,
    desktop: &Desktop,
    dpi: u32,
    name: &str,
) {
    let px = (dpi / 2) as i32;
    let kinds = [FOLDER, LINK, EXE, PHOTO, LONG, UNICODE, MISSING].map(|i| images.kind(i, px));
    let thumb = crop(layer, desktop.icon_frame(PHOTO).icon);
    let mut red = 0;
    let mut blue = 0;
    for p in thumb.data {
        let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
        if r > 170 && g < 130 && b < 120 {
            red += 1;
        }
        if b > 155 && r < 80 && g > 100 {
            blue += 1;
        }
    }
    let correct = kinds[PHOTO] == Some(Kind::Thumbnail)
        && kinds[MISSING] == Some(Kind::Fallback)
        && kinds[EXE] == Some(Kind::Icon)
        && kinds[LINK] == Some(Kind::Icon)
        && kinds[..MISSING]
            .iter()
            .all(|k| matches!(k, Some(Kind::Icon | Kind::Thumbnail)))
        && red * 10 >= px * px
        && blue * 10 >= px * px;
    report.check(
        &format!("shell-{dpi}"),
        "real icons, both thumbnail colours >=10%, missing fallback",
        format!("kinds={kinds:?} red={red} blue={blue} area={}", px * px),
        name,
        correct,
        "wrong_kind_or_thumbnail",
    );
    let mut partial = 0;
    let mut invalid = 0;
    for f in desktop.frames() {
        for p in crop(layer, f.icon).data {
            let alpha = p >> 24;
            if (2..255).contains(&alpha) {
                partial += 1;
            }
            if [0, 8, 16].into_iter().any(|s| ((p >> s) & 255u32) > alpha) {
                invalid += 1;
            }
        }
    }
    report.check(
        &format!("alpha-{dpi}"),
        "premultiplied icons; >=16 partial pixels; empty alpha 1",
        format!(
            "partial={partial} invalid={invalid} blank={:08x}",
            layer.data.last().unwrap()
        ),
        name,
        partial >= 16 && invalid == 0 && layer.data.last() == Some(&0x01000000),
        "broken_transparency",
    );
}

pub(super) fn inspect(
    report: &mut Report,
    items: &[Item],
    images: &mut Images,
    dpi: u32,
) -> AppResult<()> {
    let m = crate::model::metrics(dpi);
    let bounds = rect(4 * m.step_x, 3 * m.step_y);
    let mut desktop = Desktop::new(vec![crate::text::measure(
        items,
        "scene".into(),
        bounds,
        dpi,
        true,
    )?])?;
    let mut canvas = Canvas::new(bounds, Background::Transparent)?;
    canvas.draw(&desktop, images, true)?;
    let base = canvas.dib.image();
    let dark = format!("dark-{dpi}.png");
    content(report, images, &base, &desktop, dpi, &dark);
    let unicode = desktop.icon_frame(UNICODE);
    report.check(
        &format!("unicode-{dpi}"),
        "intact graphemes; accent visible and distinct emoji masks",
        format!("lines={} clipped={}", unicode.lines.len(), unicode.clipped),
        &dark,
        glyphs(&unicode, &items[UNICODE].name)?,
        "split_or_missing_glyph",
    );
    let mut worst = 0;
    for (paper, id) in [
        (Paper::Dark, "dark"),
        (Paper::Light, "light"),
        (Paper::Pattern, "pattern"),
    ] {
        let (rendered, delta) = composite(&mut canvas, paper)?;
        worst = worst.max(delta);
        let name = format!("{id}-{dpi}.png");
        report.save(&name, &rendered)?;
        let (clear, item) = legibility(&rendered, &desktop)?;
        report.check(
            &format!("{id}-{dpi}"),
            "each label >=75% core pixels local 3:1 within 2px",
            format!("weakest_item={item} percent={clear}"),
            &name,
            clear >= 75,
            "low_label_contrast",
        );
        if id == "dark" {
            overlay::inspect(
                report,
                &items[LINK],
                crop(&rendered, desktop.icon_frame(EXE).icon),
                crop(&rendered, desktop.icon_frame(LINK).icon),
                DARK,
            )?;
        }
    }
    report.check(
        &format!("gdi-no-dwm-simulation-{dpi}"),
        "DIB AlphaBlend vs RGB source-over, max delta <=1",
        format!("max_channel_delta={worst}"),
        &dark,
        worst <= 1,
        "blend_difference",
    );

    // Select a different item from the focused one and cut only the photo.
    let name = format!("states-{dpi}.png");
    desktop.select_item(FOLDER);
    desktop.set_selected(EXE, true);
    desktop.focus_item(LINK);
    canvas.cut.push(PHOTO);
    canvas.draw(&desktop, images, true)?;
    let states = canvas.dib.image();
    let (picture, _) = composite(&mut canvas, Paper::Pattern)?;
    report.save(&name, &picture)?;
    let photo = desktop.icon_frame(PHOTO);
    let focus = desktop.icon_frame(LINK).bounds;
    let tick = desktop.icon_frame(FOLDER).checkbox.ok_or("未绘制复选框")?;
    let faded = crop(&states, photo.icon)
        .data
        .into_iter()
        .map(|p| p >> 24)
        .max()
        .unwrap();
    let label_same = crop(&base, photo.label).data == crop(&states, photo.label).data;
    // Inspect the interior: the themed border is as dark as the check,
    // and must not make an empty checkbox count as a selected one.
    let marks = crop(
        &states,
        Rect {
            left: tick.left + 2,
            top: tick.top + 2,
            right: tick.right - 2,
            bottom: tick.bottom - 2,
        },
    );
    let dark = marks
        .data
        .iter()
        .filter(|p| {
            let [a, r, g, b] = p.to_be_bytes();
            a == 255 && r.max(g).max(b) <= 0x50
        })
        .count();
    let selected = marks.data.contains(&0xffffffff) && dark >= marks.w as usize / 2;
    let ring = |image: &Image| {
        (focus.left + 1..focus.right - 1)
            .filter(|&x| image.data[((focus.top + 1) * image.w + x) as usize] >> 24 == 255)
            .count()
    };
    report.check(
        &format!("states-{dpi}"),
        "cut peak 107+/-1 only icon; selection tick; separate focus stroke",
        format!(
            "peak={faded} label_unchanged={label_same} tick={selected} focus_width={}",
            ring(&states)
        ),
        &name,
        (106..=108).contains(&faded)
            && label_same
            && selected
            && ring(&states) > width(focus) as usize / 3,
        "missing_cut_selection_or_focus",
    );

    let hc_name = format!("contrast-{dpi}.png");
    canvas.contrast = Some(HC);
    canvas.draw(&desktop, images, true)?;
    let high = canvas.dib.image();
    let (rendered, _) = composite(&mut canvas, Paper::Pattern)?;
    report.save(&hc_name, &rendered)?;
    let (clear, item) = legibility(&rendered, &desktop)?;
    let area = desktop.icon_frame(FOLDER).bounds;
    let pixel = |x, y| high.data[(y * high.w + x) as usize];
    let opaque =
        pixel(area.left, area.top) == HC.highlight && pixel(focus.left, focus.top) == HC.window;
    let edge = [1, 2]
        .into_iter()
        .all(|n| pixel(focus.left + n, focus.top + n) == HC.text);
    report.check(
        &format!("contrast-simulation-{dpi}"),
        "opaque selected/focused items, double focus edge and >=75% local 3:1",
        format!("opaque={opaque} double_edge={edge} weakest_item={item} percent={clear}"),
        &hc_name,
        opaque && edge && clear >= 75,
        "high_contrast_visibility",
    );

    let name = format!("expanded-{dpi}.png");
    canvas.contrast = None;
    canvas.cut.clear();
    let short = desktop.icon_frame(LONG);
    desktop.select_item(LONG);
    canvas.draw(&desktop, images, true)?;
    let expanded = desktop.icon_frame(LONG);
    let (rendered, _) = composite(&mut canvas, Paper::Dark)?;
    report.save(&name, &rendered)?;
    let last = Rect {
        top: expanded.label.bottom - expanded.line_px,
        ..expanded.label
    };
    let extension = crop(&rendered, last)
        .data
        .into_iter()
        .filter(|p| p & 0x00ff_ffff >= 0x00e0_0000)
        .count();
    report.check(
        &format!("expand-{dpi}"),
        "2 clipped lines -> full Chinese name and .txt; last line drawn and hittable",
        format!(
            "lines={}->{} ink={extension}",
            short.lines.len(),
            expanded.lines.len()
        ),
        &name,
        short.clipped
            && short.lines.len() == 2
            && !expanded.clipped
            && expanded.lines.concat() == fixture::LONG
            && extension >= 8
            && desktop.hit(center(last)) == Some(LONG),
        "label_or_hit_loss",
    );
    Ok(())
}

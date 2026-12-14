use super::*;
use surface::ring;
use typography::Cache;

fn center(r: Rect) -> (i32, i32) {
    (r.left + w(r) / 2, r.top + h(r) / 2)
}

// Rounded strokes for small glyphs. Work in physical pixel centres; taking a
// smaller dirty patch never changes the line endpoints.
fn stroke(out: &mut Paint<'_>, a: (f32, f32), b: (f32, f32), width: f32, color: u32) {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).max(0.01);
    let radius = width * 0.5 + 0.5;
    let bounds = Rect {
        left: (a.0.min(b.0) - radius).floor() as i32,
        top: (a.1.min(b.1) - radius).floor() as i32,
        right: (a.0.max(b.0) + radius).ceil() as i32,
        bottom: (a.1.max(b.1) + radius).ceil() as i32,
    };
    let Some(area) = intersection(out.clip, bounds) else {
        return;
    };
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let (u, v) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
            let t = ((u * dx + v * dy) / length).clamp(0., 1.);
            let distance = ((u - t * dx).powi(2) + (v - t * dy).powi(2)).sqrt();
            let alpha = ((radius - distance).clamp(0., 1.) * 255.).round() as u32;
            if alpha != 0 {
                out.dot(x, y, fade(color, alpha));
            }
        }
    }
}

fn button(out: &mut Paint<'_>, f: &PanelFrame, c: Palette, r: Rect, part: Part) {
    let hot = f.hot == Some(part);
    let (x, y) = center(r);
    let scale = (f.dpi as f32 / 96.).min(w(r) as f32 / 18.);
    if hot {
        let bg = c.high.map_or(fade(c.ink, 35), |hc| hc.highlight);
        round(out, inset(r, dp(f.dpi, 2)), w(r) / 2, bg);
    }
    let color = if hot {
        c.high.map_or(c.ink, |hc| hc.active_text)
    } else {
        c.secondary
    };
    let mut draw = |extra: f32, color| {
        let p = |dx: f32, dy: f32| (x as f32 + dx * scale, y as f32 + dy * scale);
        if part == Part::More {
            for i in [-4., 0., 4.] {
                stroke(out, p(i, 0.), p(i, 0.), 2.45 * scale + extra, color);
            }
        } else {
            let sign = if f.collapsed { 1. } else { -1. };
            for side in [-4., 4.] {
                stroke(
                    out,
                    p(0., 1.8 * sign),
                    p(side, -1.8 * sign),
                    1.65 * scale + extra,
                    color,
                );
            }
        }
    };
    if c.text(color).is_none() {
        draw(2., 0x72000000);
    }
    draw(0., color);
}

fn lock(out: &mut Paint<'_>, x: i32, y: i32, dpi: u32, color: u32) {
    let d = |n| dp(dpi, n);
    let body = rect(x - d(5), y - d(1), 2 * d(5), d(7));
    ring(
        out,
        rect(x - d(4), y - d(7), 2 * d(4), d(10)),
        d(4),
        0,
        color,
        d(2),
    );
    round(out, body, d(2), color);
}

fn title(
    out: &mut Paint<'_>,
    text: &mut Cache,
    f: &PanelFrame,
    mut r: Rect,
    c: Palette,
) -> AppResult<()> {
    let d = |n| dp(f.dpi, n);
    let y = center(r).1;
    let color = if c.alpha < 152 { c.ink } else { c.active_ink };
    if w(r) >= d(64) && f.locked {
        lock(out, r.left + d(8), y, f.dpi, color);
        r.left += d(20);
    } else if w(r) >= d(64) {
        match f.style.header {
            Header::Pill => {
                // A four-piece grouping mark, not a button.
                let size = d(7);
                let x = r.left + d(3);
                for (dx, dy, alpha) in [(0, 0, 255), (1, 0, 158), (0, 1, 158), (1, 1, 255)] {
                    let cell = rect(x + dx * d(9), y - d(8) + dy * d(9), size, size);
                    round(
                        out,
                        cell,
                        d(2),
                        fade(if c.alpha < 152 { color } else { c.accent }, alpha),
                    );
                }
                r.left += d(25);
            }
            Header::Classic => {
                round(out, rect(r.left + d(4), y - d(6), d(3), d(12)), d(2), color);
                r.left += d(12);
            }
            Header::Minimal | Header::None => r.left += d(3),
        }
    }
    if f.collapsed && f.total > 0 && w(r) > d(80) {
        let count = f.total.to_string();
        let width = d(13 + 7 * count.len() as i32);
        let badge = rect(r.right - width - d(4), y - d(9), width, 2 * d(9));
        round(out, badge, d(9), fade(c.ink, c.alpha * 23 / 255));
        text.draw(out, badge, &count, Type::new(d(11), c.text(c.secondary)))?;
        r.right = badge.left - d(3);
    }
    let ty = Type::new(d(14), c.text(c.ink));
    text.draw(
        out,
        r,
        &f.name,
        Type {
            left: true,
            strong: true,
            ..ty
        },
    )
}

fn tabs(out: &mut Paint<'_>, text: &mut Cache, f: &PanelFrame, c: Palette) -> AppResult<()> {
    let d = |n| dp(f.dpi, n);
    let grip = f.grip;
    let y = center(grip).1;
    let x = grip.left + d(13);
    if f.locked {
        lock(out, x, y, f.dpi, c.secondary);
    } else if f.heat > 0 {
        for i in [-1, 0, 1] {
            round(
                out,
                rect(x - d(1), y + i * d(4) - d(1), d(2), d(2)),
                d(1),
                fade(c.secondary, u32::from(f.heat) * 2 / 3),
            );
        }
    }
    let pill = f.style.header == Header::Pill && c.alpha >= 152;
    if let Some(r) = f.indicator {
        if let Some(high) = c.high {
            round(out, r, h(r) / 2, high.highlight);
        } else if pill {
            let base = if c.dark { 0xff191e2b } else { 0xffffffff };
            let glow = fade(c.accent, if c.dark { 76 } else { 26 });
            round(out, r, h(r) / 2, fade(over(base, glow), c.alpha));
        } else {
            let width = (w(r) - d(10)).min(d(42));
            let bar = rect(center(r).0 - width / 2, r.bottom - d(2), width, d(2));
            round(out, bar, d(1), if c.alpha < 152 { c.ink } else { c.accent });
        }
    }
    for tab in &f.tabs {
        let active = f.active == tab.id;
        let mut r = tab.bounds;
        if !active && f.hot == Some(Part::Tab(tab.id)) {
            round(out, r, h(r) / 2, fade(c.ink, 22));
        }
        if !pill && c.high.is_none() {
            r.bottom -= d(2);
        }
        let ink = if active {
            c.high
                .map_or(if pill { c.active_ink } else { c.ink }, |hc| hc.active_text)
        } else {
            c.secondary
        };
        let ty = Type::new(d(13), c.text(ink));
        text.draw(
            out,
            r,
            &tab.name,
            Type {
                strong: active,
                ..ty
            },
        )?;
    }
    Ok(())
}

pub(super) fn header(
    out: &mut Paint<'_>,
    text: &mut Cache,
    f: &PanelFrame,
    c: Palette,
) -> AppResult<()> {
    let old = out.clip;
    let Some(grip) = intersection(old, f.grip) else {
        return Ok(());
    };
    out.clip = grip;
    if let Some(r) = f.title {
        title(out, text, f, r, c)?;
    } else if !f.tabs.is_empty() {
        tabs(out, text, f, c)?;
    } else if f.heat > 0 {
        let (x, y) = center(f.grip);
        let width = dp(f.dpi, 32);
        let height = dp(f.dpi, 3);
        round(
            out,
            rect(x - width / 2, y - height / 2, width, height),
            height / 2,
            fade(c.ink, u32::from(f.heat) / 3),
        );
    }
    if let Some(r) = f.more {
        button(out, f, c, r, Part::More);
    }
    if let Some(r) = f.fold {
        button(out, f, c, r, Part::Fold);
    }
    out.clip = old;
    Ok(())
}

pub(super) fn empty(
    out: &mut Paint<'_>,
    text: &mut Cache,
    f: &PanelFrame,
    c: Palette,
) -> AppResult<()> {
    let d = |n| dp(f.dpi, n);
    let (x, y) = center(f.content);
    let small = w(f.content) < d(86);
    let mut r = f.content;
    if h(r) < d(19) {
        return Ok(());
    }
    if !small {
        let cx = (x - d(32)) as f32;
        let p = |dx: f32, dy: f32| {
            (
                cx + dx * (f.dpi as f32 / 96.),
                y as f32 + dy * (f.dpi as f32 / 96.),
            )
        };
        let color = if c.alpha < 152 { c.ink } else { c.active_ink };
        let mut segment =
            |x0, y0, x1, y1| stroke(out, p(x0, y0), p(x1, y1), 1.6 * f.dpi as f32 / 96., color);
        segment(-7., 2., -7., 6.);
        segment(-7., 6., 7., 6.);
        segment(7., 6., 7., 2.);
        segment(0., -7., 0., 2.);
        segment(-3.5, -1.5, 0., 2.);
        segment(3.5, -1.5, 0., 2.);
        r.left += d(23);
    }
    text.draw(
        out,
        r,
        "拖入图标",
        Type::new(d(if small { 11 } else { 13 }), c.text(c.secondary)),
    )
}

pub(super) fn hint(
    out: &mut Paint<'_>,
    text: &mut Cache,
    scene: &Scene,
    hint: Hint,
) -> AppResult<()> {
    let layers = &scene.panels.layers;
    let target = layers.iter().rev().find(|l| l.frame.bounds == hint.bounds);
    let source = hint.ghost.and_then(|(id, r)| {
        layers.iter().find_map(|l| {
            l.frame
                .tabs
                .iter()
                .find(|t| t.id == id)
                .map(|t| (&l.frame, t, r))
        })
    });
    let Some(f) = target.map(|l| &l.frame).or_else(|| source.map(|p| p.0)) else {
        return Ok(());
    };
    let d = |n| dp(f.dpi, n);
    let c = Palette::new(f.style, scene.contrast);
    let color = c.high.map_or(c.accent, |hc| hc.highlight);
    let opacity = match hint.kind {
        HintKind::Merge => 55,
        HintKind::Detach => 34,
        HintKind::Insert => 25,
        HintKind::Reorder => 0,
    };
    if hint.kind != HintKind::Reorder {
        ring(
            out,
            hint.bounds,
            f.radius,
            fade(color, opacity),
            color,
            d(2),
        );
    }
    if let Some(r) = hint.marker {
        if h(r).min(w(r)) > d(6) {
            ring(out, r, h(r) / 2, fade(color, 70), color, d(2));
        } else {
            round(out, r, d(2), color);
        }
    }
    if let Some((frame, tab, r)) = source {
        let colors = Palette::new(frame.style, scene.contrast);
        let bg = colors.high.map_or(colors.accent, |hc| hc.highlight);
        let fg = colors.high.map_or(
            if surface::light(bg) {
                0xff141e2a
            } else {
                0xffffffff
            },
            |hc| hc.active_text,
        );
        round(out, r, h(r) / 2, bg);
        let ty = Type::new(dp(frame.dpi, 13), Some(fg));
        text.draw(out, r, &tab.name, Type { strong: true, ..ty })?;
    }
    Ok(())
}

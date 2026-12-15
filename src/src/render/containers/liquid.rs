//! One antialiased contour, from the lip of the rail to the lifted pill.
//! This is a short-range field around the capture, not a full-window filter.
use super::*;
use surface::{light, mix, ring};

pub(super) fn area(c: Contact) -> Rect {
    let d = dp(c.dpi, 19);
    Rect {
        left: c.root.x.min(c.tip.x) - d,
        top: c.root.y.min(c.tip.y) - d,
        right: c.root.x.max(c.tip.x) + d,
        bottom: c.root.y.max(c.tip.y) + d,
    }
}

pub(super) fn lift(c: Contact) -> u32 {
    let x = (c.root.x - c.tip.x) as f32;
    let y = (c.root.y - c.tip.y) as f32;
    let t = (x.hypot(y) / c.reach as f32).clamp(0., 1.);
    (255. * t * t * (3. - 2. * t)).round() as u32
}

fn join(a: f32, b: f32, smooth: f32) -> f32 {
    let overlap = (smooth - (a - b).abs()).max(0.);
    a.min(b) - overlap * overlap / (4. * smooth)
}

pub(super) fn neck(out: &mut Paint<'_>, c: Contact, ghost: Option<Rect>) {
    let bounds = ghost.map_or(area(c), |g| super::super::enclosing(area(c), g));
    let Some(clip) = intersection(out.clip(), bounds) else {
        return;
    };
    let scale = c.dpi as f32 / 96.;
    let dx = (c.tip.x - c.root.x) as f32;
    let dy = (c.tip.y - c.root.y) as f32;
    let length = (dx * dx + dy * dy).sqrt().max(1.);
    let (u, v) = if dx == 0. && dy == 0. {
        (1., 0.)
    } else {
        (dx / length, dy / length)
    };
    let tension = 1. - lift(c) as f32 / 255.;
    let tint = 0xff000000 | c.accent;
    let flare = mix(tint, 0xffffffff, 98);
    let root = (if c.departing { 7. } else { 9. } + 4. * tension) * scale;
    let tip = (8. + 4. * tension) * scale;
    let pull = tension * (length / (17. * scale)).min(1.);
    for y in clip.top..clip.bottom {
        for x in clip.left..clip.right {
            let (a, b) = ((x - c.root.x) as f32 + 0.5, (y - c.root.y) as f32 + 0.5);
            let along = a * u + b * v;
            let across = b * u - a * v;
            let t = (along / length).clamp(0., 1.);
            // The middle loses volume faster than the two lobes. Reversing
            // the same gesture recovers the same contour at every distance.
            let waist = scale * (9. * tension + 2. * (2. * t - 1.).powi(2));
            let stem = (across.abs() - waist).max((-along).max(along - length));
            let da = (a * a + b * b).sqrt() - root;
            let db = ((a - dx).powi(2) + (b - dy).powi(2)).sqrt() - tip;
            let field = join(stem, da.min(db), 7. * scale);
            let mut distance = field;
            let alpha = (pull.sqrt()
                * if ghost.is_some() {
                    88. + 167. * t
                } else {
                    164.
                }) as u32;
            let mut base = 0.;
            if let Some(r) = ghost {
                let radius = h(r).min(w(r)) as f32 * 0.5;
                let px = x as f32 + 0.5 - (r.left + r.right) as f32 * 0.5;
                let py = y as f32 + 0.5 - (r.top + r.bottom) as f32 * 0.5;
                let side = (px.abs() - (w(r) as f32 * 0.5 - radius)).max(0.);
                let pill = (side * side + py * py).sqrt() - radius;
                distance = join(field, pill, 8. * scale * pull.max(0.01));
                // At rupture the tail leaves the exact default pill behind.
                base = (0.5 - pill).clamp(0., 1.) * 255.;
            }
            if distance < 0.5 {
                let rim = ((distance + scale * 1.2).clamp(0., 1.) * 210. * pull) as u32;
                let cover = (0.5 - distance).clamp(0., 1.);
                out.dot(
                    x,
                    y,
                    fade(
                        mix(tint, flare, rim),
                        (alpha as f32 * cover).max(base).round() as u32,
                    ),
                );
            }
        }
    }
}

pub(super) fn transfer(
    out: &mut Paint<'_>,
    text: &mut typography::Cache,
    f: &PanelFrame,
    t: Transfer,
) -> AppResult<()> {
    if intersection(t.bounds, out.clip()).is_none() {
        return Ok(());
    }
    let alpha = u32::from(t.alpha);
    let c = Palette::new(t.style, None);
    let (body, edge, ink) = if t.pill {
        (
            c.accent,
            c.accent,
            if light(c.accent) {
                0xff141e2a
            } else {
                0xffffffff
            },
        )
    } else {
        let tone = if c.dark { 0xff1e2c43 } else { 0xffeaf4ff };
        (
            fade(mix(tone, c.accent, 32), c.alpha * 2 / 3),
            fade(c.accent, c.alpha),
            c.ink,
        )
    };
    ring(
        out,
        t.bounds,
        t.radius,
        fade(body, alpha),
        fade(edge, alpha),
        dp(f.dpi, 1),
    );
    let dest = Palette::new(f.style, None);
    let final_ink = if f.style.header == Header::Pill && dest.alpha >= 152 {
        dest.active_ink
    } else {
        dest.ink
    };
    text.draw(
        out,
        t.title,
        &f.name,
        Type {
            strong: true,
            ..Type::new(dp(f.dpi, 13), Some(mix(final_ink, ink, alpha)))
        },
    )
}

//! Composite only the footprint of the expanded control. Cache the pixels
//! behind it at entry and on theme changes, not on each spring sample.
use super::frame::{center, circle, lerp, phase};
use super::*;
use crate::settings::theme::{Canvas, inset, mix, rgb};
use crate::shelf::edit::Choice;
use ui_core::{Family, scene::Projection};

fn blend(a: u32, b: u32, t: f64) -> u32 {
    mix(a, b, (255. * t.clamp(0., 1.)) as u32)
}

// All legends are short. Keep the per-frame UTF-16 scratch space on stack.
fn label(b: &Canvas, mut r: RECT, text: &str, font: &Font, ink: u32) {
    let mut chars = [0u16; 24];
    let mut n = 0;
    for (unit, slot) in text.encode_utf16().zip(chars.iter_mut()) {
        *slot = unit;
        n += 1;
    }
    unsafe {
        SelectObject(b.image.dc, font.0.into());
        SetTextColor(b.image.dc, rgb(ink));
        DrawTextW(
            b.image.dc,
            &mut chars[..n],
            &mut r,
            DT_CENTER | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
        );
    }
}

impl Dialog {
    pub(in super::super) fn print_palette(&self, dc: HDC, nonclient: bool) {
        let host = self.geometry().host;
        let mut origin = POINT::default();
        unsafe {
            if nonclient {
                let mut r = RECT::default();
                if GetWindowRect(self.hwnd, &mut r).is_err()
                    || !ClientToScreen(self.hwnd, &mut origin).as_bool()
                {
                    return;
                }
                origin.x -= r.left;
                origin.y -= r.top;
            }
            let saved = SaveDC(dc);
            let _ = OffsetViewportOrgEx(dc, host.left + origin.x, host.top + origin.y, None);
            send(
                self.child(QUICK),
                WM_PRINTCLIENT,
                dc.0 as _,
                PRF_CLIENT as _,
            );
            let _ = RestoreDC(dc, saved);
        }
    }

    pub(super) fn cache_backdrop(&self) -> AppResult<()> {
        let r = self.geometry().host;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let img = match self.palette.backdrop.take() {
            Some(img) if img.w == w && img.h == h => img,
            _ => Dib::new(w, h)?,
        };
        let draw = |x, y| unsafe {
            let saved = SaveDC(img.dc);
            let _ = SetViewportOrgEx(img.dc, x - r.left, y - r.top, None);
            saved
        };
        let saved = draw(0, 0);
        self.background(img.dc)?;
        unsafe {
            let _ = RestoreDC(img.dc, saved);
        }
        for c in self.look.borrow().form.widgets() {
            let a = c.area;
            if c.id == QUICK
                || !c.visible(self.page.get())
                || a.bottom <= r.top
                || a.left >= r.right
                || a.right <= r.left
                || a.top >= r.bottom
            {
                continue;
            }
            let saved = draw(a.left, a.top);
            send(
                self.child(c.id),
                WM_PRINT,
                img.dc.0 as _,
                (PRF_CLIENT | PRF_ERASEBKGND) as _,
            );
            unsafe {
                let _ = RestoreDC(img.dc, saved);
            }
        }
        self.palette.backdrop.replace(Some(img));
        Ok(())
    }

    pub(super) fn paint_palette(&self, hwnd: HWND, msg: u32, w: WPARAM) -> AppResult<()> {
        let mut r = RECT::default();
        unsafe { GetClientRect(hwnd, &mut r) }.map_err(error)?;
        let mut layer = match self.palette.layer.take() {
            Some(img) if img.w >= r.right && img.h >= r.bottom => img,
            _ => Dib::new(r.right, r.bottom)?,
        };
        let look = self.look.borrow();
        let colors = self.colors();
        let g = self.geometry();
        let mut frame = Frame::layout(look.scale, g, &self.palette);
        if frame.track.reveal > 0. {
            let area = frame.face.project().child(frame.track).node.bounds;
            frame.rail = Some(Rail::read(self.quick(RAIL), native(area)));
        }
        let mut ps = PAINTSTRUCT::default();
        let dc = if msg == WM_PAINT {
            unsafe { BeginPaint(hwnd, &mut ps) }
        } else {
            HDC(w.0 as _)
        };
        let focus = unsafe { GetFocus() };
        let focused = if !focus.is_invalid()
            && unsafe { IsChild(hwnd, focus) }.as_bool()
            && send(focus, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0
        {
            unsafe { GetDlgCtrlID(focus) }
        } else {
            0
        };
        let mut content = Ok(());
        let result = self
            .palette
            .buffer
            .paint(dc, r, |image| {
                let mut b = Canvas {
                    image,
                    dpi: look.scale.dpi,
                    colors,
                };
                if self.palette.lifted.get() {
                    if let Some(img) = self.palette.backdrop.borrow().as_ref() {
                        unsafe {
                            let _ =
                                BitBlt(b.image.dc, 0, 0, img.w, img.h, Some(img.dc), 0, 0, SRCCOPY);
                        }
                    }
                } else {
                    b.fill(r, colors.paper, 0);
                }
                let surface = Surface {
                    look: &look,
                    g,
                    m: self.palette.motion.get(),
                    p: &self.palette,
                    focused,
                    style: self.palette_style(),
                    aim: match self.palette.drag.get() {
                        Some(Drag::Seeking(screen)) => Some(input::map(screen, None, Some(hwnd))),
                        _ => None,
                    },
                    frame,
                };
                content = surface.draw(&mut b, &mut layer);
            })
            .and(content);
        self.palette.layer.replace(Some(layer));
        if msg == WM_PAINT {
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            // Neither an off-screen WM_PRINT nor an empty update exposes
            // targets. Publish only after the composited frame was copied.
            if result.is_ok() && !unsafe { IsRectEmpty(&ps.rcPaint) }.as_bool() {
                self.present(frame)?;
            }
        }
        result
    }
}

struct Surface<'a> {
    look: &'a Look,
    g: Geometry,
    m: Motion,
    p: &'a Quick,
    focused: i32,
    frame: Frame,
    style: Style,
    aim: Option<POINT>,
}

impl Surface<'_> {
    fn hover(&self, id: i32) -> f64 {
        if id == self.p.hot.get() {
            self.m.hover.value()
        } else {
            0.
        }
    }
    fn press(&self, id: i32) -> f64 {
        if id == self.p.pressed.get() {
            self.m.press.value()
        } else {
            0.
        }
    }

    fn draw(&self, b: &mut Canvas, layer: &mut Dib) -> AppResult<()> {
        let px = |n| self.look.scale.px(n);
        let a = b.colors;
        let f = self.frame;
        let root = f.face.project();
        let r = native(f.face.bounds);
        let corner = f.face.radius;
        let rise = f.rise;
        let material = f.material;
        let blue = if a.contrast {
            a.blue
        } else {
            blend(a.blue, 0, 0.16 * self.hover(TRIGGER))
        };
        let paper = match a.design.family() {
            Family::Island if !a.contrast => blend(a.paper, a.active, 0.19),
            Family::Deck => a.soft,
            _ => a.paper,
        };
        if rise > 0. && !self.look.contrast {
            shadow(b, r, corner, px(9), phase(rise, 0., 0.18));
        }
        b.panel(
            r,
            blend(blue, paper, material),
            blend(blue, a.border, material),
            corner,
        );
        if rise > 0.40 {
            composite(b, layer, &root, |b| {
                self.sample(b, r, phase(rise, 0.40, 0.65));
                if let Some(rail) = f.rail {
                    self.rail(b, rail, f.track.reveal, paper)?;
                }
                Ok(())
            })?;
        }
        for swatch in f.swatches {
            if swatch.reveal > 0. {
                let projected = root.child(swatch);
                composite(b, layer, &projected, |b| {
                    self.swatch(b, &projected);
                    Ok(())
                })?;
            }
        }
        let trigger = root.child(f.trigger);
        let key = native(trigger.node.bounds);
        let radius = trigger.node.radius;
        let down = material > 0.58;
        let ink = if down && !a.contrast {
            a.accent
        } else {
            a.on_blue
        };
        let face = blend(
            blue,
            blend(a.active, a.border, self.hover(TRIGGER) * 0.4),
            material,
        );
        if material > 0. {
            b.fill(key, face, radius);
        }
        if self.focused == TRIGGER {
            b.panel(inset(key, px(3)), face, ink, radius - px(3));
        }
        composite(b, layer, &trigger, |b| {
            if f.legend > 0. {
                label(
                    b,
                    rect(
                        key.left + px(6),
                        f.glyph.top,
                        self.g.button.left,
                        f.glyph.bottom,
                    ),
                    "快速样式",
                    &self.look.font,
                    blend(face, a.on_blue, f.legend),
                );
            }
            let icon = if down { "\u{e70d}" } else { "\u{e790}" };
            label(b, f.glyph, icon, &self.look.icon, ink);
            Ok(())
        })
    }

    fn swatch(&self, b: &mut Canvas, projected: &Projection) {
        let px = |n| self.look.scale.px(n);
        let id = projected.node.id;
        let i = (id - SWATCH) as usize;
        let r = native(projected.node.bounds);
        let t = projected.node.reveal;
        let recipe = &RECIPES[i];
        let a = b.colors;
        let selected = recipe.selected(self.style);
        let outline = if selected {
            a.accent
        } else {
            blend(a.border, a.accent, self.hover(id))
        };
        let ink = match (selected, a.contrast, a.design.family()) {
            (true, true, Family::Deck | Family::Index) => a.on_blue,
            (true, _, _) => a.accent,
            _ => a.ink,
        };
        match a.design.family() {
            Family::Index => {
                let row = r;
                let fill = if selected {
                    a.active
                } else {
                    blend(a.paper, a.hover, self.hover(id))
                };
                b.fill(row, fill, px(2));
                if selected {
                    b.fill(
                        RECT {
                            bottom: row.top + px(2),
                            ..row
                        },
                        a.accent,
                        0,
                    );
                }
                if t >= 0.65 {
                    let x = center(row).0;
                    let y = row.top + px(16);
                    let size = px(11) - lerp(0, px(2), self.press(id));
                    b.panel(circle(x, y, size), recipe.tint, a.border, px(2));
                    b.fill(circle(x, y, size / 2), recipe.accent, px(1));
                    label(
                        b,
                        RECT {
                            top: y + size,
                            ..row
                        },
                        recipe.name,
                        &self.look.caption,
                        ink,
                    );
                }
            }
            Family::Deck => {
                let base = r;
                let depth = lerp(px(3), px(1), self.press(id));
                let cap = RECT {
                    top: base.top + px(3) - depth,
                    bottom: base.bottom - depth,
                    ..base
                };
                if cap.bottom <= cap.top {
                    return;
                }
                let shadow = if a.contrast {
                    a.border
                } else {
                    blend(a.border, 0, 0.28)
                };
                b.fill(base, shadow, px(4));
                b.panel(
                    cap,
                    if selected { a.active } else { a.paper },
                    outline,
                    px(4),
                );
                let x = center(r).0;
                let y = cap.top + lerp(0, px(18), t);
                let size = lerp(0, px(12), t);
                if size > 1 {
                    b.panel(circle(x, y, size), recipe.tint, outline, px(3));
                    b.fill(circle(x, y, size * 3 / 4), recipe.accent, size);
                    if selected && t > 0.85 {
                        let check = if recipe.dark { 0x191c26 } else { 0xffffff };
                        label(b, circle(x, y, size), "\u{e73e}", &self.look.icon, check);
                    }
                }
                if t >= 0.85 {
                    let text = RECT {
                        top: y + size,
                        ..cap
                    };
                    label(b, text, recipe.name, &self.look.caption, ink);
                }
            }
            Family::Island => {
                let aim = self.aim.filter(|&at| self.frame.swatch(at) == Some(id));
                let mut x = center(r).0;
                // Fit the ring and the caption between the two focus strokes.
                let y = r.top + px(23);
                let mut growth = self.hover(id) * 1.5 - self.press(id) * 2.;
                if let Some(at) = aim {
                    // Pull each chip towards the finger; only the committed
                    // recipe wears a checkmark.
                    x += (at.x - x) / 8;
                    growth = 1.5;
                    let key = rect(
                        r.left + px(1),
                        r.top - px(2),
                        r.right - px(1),
                        r.bottom + px(5),
                    );
                    b.fill(key, a.blue, px(18));
                }
                let ring = selected || self.focused == id;
                if ring {
                    growth = growth.min(1.);
                }
                let size = ((px(16) as f64 + px(1) as f64 * growth) * t).round() as i32;
                if size < 2 {
                    return;
                }
                if ring {
                    let outer = (size + px(4)).min(px(20));
                    b.fill(circle(x, y, outer), outline, outer);
                    b.fill(circle(x, y, outer - px(2)), a.paper, outer - px(2));
                }
                let dot = circle(x, y, size);
                b.panel(dot, recipe.tint, outline, size);
                let v = (size as f64 * 0.65).round() as i32;
                b.fill(circle(x, y, v), recipe.accent, v);
                if selected && t > 0.65 {
                    let check = if recipe.dark { 0x191c26 } else { 0xffffff };
                    label(b, dot, "\u{e73e}", &self.look.icon, check);
                }
                if t > 0.55 {
                    label(
                        b,
                        rect(r.left, y + px(19), r.right, y + px(35)),
                        recipe.name,
                        &self.look.caption,
                        if aim.is_some() {
                            a.on_blue
                        } else {
                            blend(a.paper, ink, phase(t, 0.55, 1.))
                        },
                    );
                }
            }
        }
        if self.focused == id
            && let Some(mut area) = self.frame.bounds(id)
        {
            if a.design.family() == Family::Island {
                // Canvas::focus insets by 3 DIP. Use the full projected
                // height, retaining the horizontal inset between siblings.
                area.top -= px(3);
                area.bottom += px(3);
            }
            b.focus(area, false);
        }
    }

    fn rail(&self, b: &mut Canvas, rail: Rail, t: f64, paper: u32) -> AppResult<()> {
        let px = |n| self.look.scale.px(n);
        let area = rail.area;
        let a = b.colors;
        let ink = blend(paper, a.ink, t);
        let text = |left, right| rect(left, area.top, right, area.bottom);
        label(
            b,
            text(self.g.body.left + px(5), area.left),
            "透明度",
            &self.look.caption,
            ink,
        );
        label(
            b,
            text(area.right, self.g.body.right - px(4)),
            &format!("{}%", self.style.transparency),
            &self.look.font,
            ink,
        );
        let focused = self.focused == RAIL;
        let state = theme::State {
            enabled: true,
            checked: false,
            hot: self.p.hot.get() == RAIL,
            pressed: matches!(self.p.drag.get(), Some(Drag::Rail(_))),
            focused,
            heat: self.hover(RAIL),
            press: self.press(RAIL),
            rate: 0.,
        };
        let x = (rail.thumb.left + rail.thumb.right) as f64 * 0.5;
        let lag = rail.start() as f64
            + rail.span() as f64 * (self.m.value.value() - ALPHA_MIN as f64) / ALPHA_SPAN as f64;
        self.look.buffer.paint(b.image.dc, area, |image| {
            let mut local = Canvas {
                image,
                dpi: b.dpi,
                colors: a,
            };
            let bounds = rect(0, 0, area.right - area.left, area.bottom - area.top);
            local.fill(bounds, paper, 0);
            local.rail(bounds, rail.channel, state, x, lag);
            if focused {
                local.focus(bounds, false);
            }
            // Blend the projected rail in lockstep with the two labels.
            // Touch just its rectangle, not the entire shared scratch DIB.
            if t < 1. {
                let stride = image.w as usize;
                for row in image
                    .pixels()
                    .chunks_exact_mut(stride)
                    .take(bounds.bottom as usize)
                {
                    for pixel in &mut row[..bounds.right as usize] {
                        *pixel = blend(paper, *pixel, t);
                    }
                }
            }
        })
    }

    // A small sample of the actual material rotates around a vertical axis.
    // At a half turn the other face takes over; the far edge foreshortens.
    fn sample(&self, b: &mut Canvas, r: RECT, reveal: f64) {
        let px = |n| self.look.scale.px(n);
        let a = b.colors;
        let (x, y) = (r.left + px(49), center(self.g.button).1);
        let top = y - px(26);
        if reveal > 0.5 {
            b.fill(
                rect(r.left + px(17), top, r.right - px(17), top + 1),
                a.line,
                0,
            );
        }
        let t = self.m.flip.value().clamp(0., 1.);
        let index = usize::from(t >= 0.5);
        let mut style = self.p.faces.get().map_or(self.style, |pair| pair[index]);
        if index == self.m.flip.target() as usize {
            style = self.style;
        }
        let angle = std::f64::consts::PI * t;
        let width = (px(32) as f64 * angle.cos().abs() * reveal).round() as i32;
        let height = (px(15) as f64 * reveal).round() as i32;
        let lean = (angle.sin() * angle.cos().signum() * px(4) as f64) as i32;
        let shape = (style.radius / 4).clamp(1, 7);
        let alpha = 1. - style.transparency as f64 / 100.;
        let mut pen = Pen::new(b.image);
        for i in -width..width {
            let h = height + lean * i / width;
            let radius = px(shape).min(h).min(width);
            let side = radius - (width - 1 - i).min(width + i);
            let (cut, coverage) = if side > 0 {
                let (inset, weight) = theme::corner(radius, side);
                (inset as i32, weight as f64 / 255.)
            } else {
                (0, 1.)
            };
            let u = (i + width) * 56 / (2 * width);
            for j in (-h + cut)..(h - cut) {
                let v = (j + h) * 30 / (2 * h);
                let under = if (u / 6 + v / 6) % 2 == 0 {
                    a.line
                } else {
                    a.paper
                };
                let mut tint = style.tint;
                if style.material == Material::Glass && v < 14 {
                    tint = blend(tint, 0xffffff, 0.15);
                }
                let mut color = blend(under, tint, alpha);
                let edge = j == -h + cut || j == h - cut - 1 || i == -width || i == width - 1;
                if edge && style.border > 0 {
                    color = blend(color, a.muted, 0.44);
                }
                let dock = style.layout == Layout::Dock;
                if !dock && (5..21).contains(&u) && (5..9).contains(&v) {
                    color = style.accent;
                }
                if (6..50).contains(&u)
                    && (u - 6) % 12 < 8
                    && if dock {
                        (11..19).contains(&v)
                    } else {
                        (14..22).contains(&v)
                    }
                {
                    color = blend(style.tint, style.accent, 0.86);
                }
                pen.pixel(x + i, y + j, color, if edge { coverage } else { 1. });
            }
        }
        if reveal > 0.7 {
            let name = self
                .look
                .form
                .choice_label(Choice::Material(style.material))
                .unwrap_or_default();
            let text = rect(
                r.left + px(84),
                y - px(14),
                self.g.button.left - px(7),
                y + px(14),
            );
            label(
                b,
                text,
                name,
                &self.look.font,
                blend(a.paper, a.ink, angle.cos().abs()),
            );
        }
    }
}

// Canvas mixes CPU writes and GDI text. A DC clip alone cannot constrain
// both. Composite only the projected spans from a reusable scratch DIB.
pub(super) fn composite(
    b: &mut Canvas,
    layer: &mut Dib,
    clip: &Projection,
    draw: impl FnOnce(&mut Canvas) -> AppResult<()>,
) -> AppResult<()> {
    let Some(r) = clip.visible_bounds() else {
        return Ok(());
    };
    let (left, top) = (r.left.max(0), r.top.max(0));
    let right = r.right.min(b.image.w).min(layer.w);
    let bottom = r.bottom.min(b.image.h).min(layer.h);
    if right <= left || bottom <= top {
        return Ok(());
    }
    let saved = unsafe {
        BitBlt(
            layer.dc,
            left,
            top,
            right - left,
            bottom - top,
            Some(b.image.dc),
            left,
            top,
            SRCCOPY,
        )
        .map_err(error)?;
        let saved = SaveDC(layer.dc);
        SetBkMode(layer.dc, TRANSPARENT);
        saved
    };
    let result = draw(&mut Canvas {
        image: layer,
        dpi: b.dpi,
        colors: b.colors,
    });
    unsafe {
        let _ = RestoreDC(layer.dc, saved);
    }
    result?;
    let (src_w, dst_w) = (layer.w, b.image.w);
    let src = layer.pixels();
    let dst = b.image.pixels();
    for y in top..bottom {
        if let Some((l, r)) = clip.span(y) {
            let l = l.max(left);
            let r = r.min(right);
            if l < r {
                let range = |w| (y * w + l) as usize..(y * w + r) as usize;
                dst[range(dst_w)].copy_from_slice(&src[range(src_w)]);
            }
        }
    }
    Ok(())
}

struct Pen<'a> {
    bits: &'a mut [u32],
    w: i32,
    h: i32,
}

impl<'a> Pen<'a> {
    fn new(dib: &'a mut Dib) -> Self {
        Self {
            w: dib.w,
            h: dib.h,
            bits: dib.pixels(),
        }
    }
    fn pixel(&mut self, x: i32, y: i32, ink: u32, a: f64) {
        if x >= 0 && x < self.w && y >= 0 && y < self.h && a > 0. {
            let v = &mut self.bits[(y * self.w + x) as usize];
            *v = if a >= 1. { ink } else { blend(*v, ink, a) };
        }
    }
}

// Touch only the narrow annulus outside the opaque face.
fn shadow(b: &mut Canvas, r: RECT, radius: i32, spread: i32, strength: f64) {
    let mut pen = Pen::new(b.image);
    let x0 = r.left + radius;
    let x1 = r.right - radius;
    let y0 = r.top + radius;
    let y1 = r.bottom - radius;
    let max = radius + spread;
    for y in r.top - spread..r.bottom + spread {
        let dy = (y0 - y).max(y - y1 + 1).max(0);
        let end = ((max * max - dy * dy).max(0) as f64).sqrt() as i32;
        let start = ((radius * radius - dy * dy).max(0) as f64).sqrt() as i32;
        let opacity = |d: f64| 0.22 * strength * (1. - (d - radius as f64) / spread as f64).powi(2);
        for i in start..end {
            let a = opacity(((i * i + dy * dy) as f64).sqrt());
            pen.pixel(x0 - i - 1, y, 0x142746, a);
            pen.pixel(x1 + i, y, 0x142746, a);
        }
        if dy >= radius {
            let a = opacity(dy as f64);
            for x in x0..x1 {
                pen.pixel(x, y, 0x142746, a);
            }
        }
    }
}

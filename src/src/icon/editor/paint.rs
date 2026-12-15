//! Paint only the on-screen samples while dragging. The checkerboard and
//! desktop swatch are composited here; neither enters the saved icon.
use super::*;
use crate::{
    pixels::{Dib, over},
    text::Font,
};
use theme::{Button, Canvas};
use ui_core::Family;

#[derive(Default)]
struct Sample {
    raster: Option<(Dib, Crop, bool)>,
    xs: Vec<(usize, usize, u32)>,
}

pub(super) struct Look {
    body: Font,
    heading: Font,
    pub buffer: theme::Buffer,
    stage: RefCell<Sample>,
    preview: RefCell<Sample>,
}

impl Look {
    pub fn new(layout: Layout) -> AppResult<Self> {
        let face = w!("Microsoft YaHei UI");
        Ok(Self {
            body: theme::font(layout.px(14), 400, face)?,
            heading: theme::font(layout.px(16), 600, face)?,
            buffer: theme::Buffer::default(),
            stage: RefCell::default(),
            preview: RefCell::default(),
        })
    }

    pub fn font(&self, id: i32) -> HFONT {
        if id == NOTICE {
            self.heading.0
        } else {
            self.body.0
        }
    }

    pub fn forget_samples(&self) {
        self.stage.borrow_mut().raster = None;
        self.preview.borrow_mut().raster = None;
    }
}

fn mix(a: u32, b: u32, t: u32) -> u32 {
    let pair = |a: u32, b: u32| -> u32 {
        (((a & 0xff00ff) * (256 - t) + (b & 0xff00ff) * t) >> 8) & 0xff00ff
    };
    pair(a, b) | pair(a >> 8, b >> 8) << 8
}

fn sample(
    src: &Image,
    crop: Crop,
    dst: &mut Dib,
    frame: RECT,
    tile: i32,
    mask: bool,
    xs: &mut Vec<(usize, usize, u32)>,
) {
    let side = (frame.right - frame.left) as i64;
    // Map pixel centers. Interpolate premultiplied channels so transparent
    // edges never pick up an opaque black fringe.
    let axis = |offset: i32, start: i32, limit: i32| {
        // On magnification the first/last tap must stay within the chosen
        // square, even when zooming all the way to one source pixel.
        let (low, high) = if (0..side).contains(&(offset as i64)) {
            (start, start + crop.side - 1)
        } else {
            (0, limit - 1)
        };
        let p = (start as i64 * 256 + (2 * offset as i64 + 1) * 128 * crop.side as i64 / side - 128)
            .clamp(low as i64 * 256, high as i64 * 256) as usize;
        (p >> 8, ((p >> 8) + 1).min(high as usize), (p & 255) as u32)
    };
    xs.clear();
    xs.extend((0..dst.w).map(|x| axis(x - frame.left, crop.left, src.w)));
    let stride = dst.w as usize;
    let edge = |d: i32, margin: i32| (d as i64 * crop.side as i64) < -(margin as i64 * side);
    for (y, row) in dst.pixels().chunks_exact_mut(stride).enumerate() {
        let y = y as i32;
        if tile == 0 && !(frame.top..frame.bottom).contains(&y) {
            continue;
        }
        let (y0, y1, ty) = axis(y - frame.top, crop.top, src.h);
        let beyond_y = edge(y - frame.top, crop.top)
            || edge(frame.bottom - 1 - y, src.h - crop.top - crop.side);
        for (i, p) in row.iter_mut().enumerate() {
            let x = i as i32;
            let outside =
                !((frame.left..frame.right).contains(&x) && (frame.top..frame.bottom).contains(&y));
            if tile == 0 && outside {
                continue;
            }
            if tile != 0 {
                *p = if (y / tile + x / tile) % 2 == 0 {
                    0xfff6f7fa
                } else {
                    0xffe4e8ef
                };
            }
            if !beyond_y
                && !edge(x - frame.left, crop.left)
                && !edge(frame.right - 1 - x, src.w - crop.left - crop.side)
            {
                let (x0, x1, tx) = xs[i];
                let pixel = |line| {
                    let j = line * src.w as usize;
                    mix(src.data[j + x0], src.data[j + x1], tx)
                };
                *p = over(*p, mix(pixel(y0), pixel(y1), ty));
            }
            if mask && outside {
                *p = mix(*p, 0xff101825, 150);
            }
        }
    }
}

// Only resample after a source, crop, size or mask change. Drag guides,
// focus, progress and button feedback never touch the source pixels.
impl Sample {
    fn raster(&mut self, d: &Dialog<'_>, stage: bool) -> AppResult<&Dib> {
        let layout = d.layout.get();
        let r = layout.at(if stage { STAGE } else { PREVIEW });
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let crop = d.crop.get();
        let mask = stage && d.cropping();
        if !self
            .raster
            .as_ref()
            .is_some_and(|(dib, c, m)| *c == crop && *m == mask && (dib.w, dib.h) == (w, h))
        {
            let mut dib = match self.raster.take() {
                Some((dib, _, _)) if (dib.w, dib.h) == (w, h) => dib,
                _ => Dib::new(w, h)?,
            };
            let a = d.colors.get();
            let (area, tile) = if stage {
                (layout.frame(), layout.px(10).max(1))
            } else {
                // A quiet, opaque swatch so alpha edges remain visible at
                // desktop size. Never tint the source or its crop.
                let ground = match a.design.family() {
                    _ if a.contrast => a.paper,
                    Family::Island => 0x526d91,
                    Family::Deck => 0x373631,
                    Family::Index => 0x536e70,
                };
                dib.pixels().fill(ground);
                let side = layout.px(56).min(w.min(h) * 3 / 4);
                let (x, y) = ((w - side) / 2, (h - side) / 2);
                (rect(x, y, x + side, y + side), 0)
            };
            sample(
                &d.image.borrow(),
                crop,
                &mut dib,
                area,
                tile,
                mask,
                &mut self.xs,
            );
            let corner = match a.design.family() {
                _ if a.contrast => 0,
                Family::Island => 12,
                Family::Deck => 5,
                Family::Index => 2,
            };
            let radius = layout.px(corner).min(w.min(h) / 2);
            let paper = a.paper;
            let data = dib.pixels();
            for y in 0..radius {
                for x in 0..radius {
                    let dx = (radius - x) as f32 - 0.5;
                    let dy = (radius - y) as f32 - 0.5;
                    let coverage = (dx.hypot(dy) - radius as f32 + 0.5).clamp(0., 1.);
                    if coverage == 0. {
                        break;
                    }
                    for i in [x, w - x - 1] {
                        for j in [y, h - y - 1] {
                            let p = &mut data[(j * w + i) as usize];
                            *p = mix(*p, paper, (256. * coverage) as u32);
                        }
                    }
                }
            }
            self.raster = Some((dib, crop, mask));
        }
        Ok(&self.raster.as_ref().unwrap().0)
    }
}

// The handles compress towards the corners on zoom and reach into the
// exposed grid while dragging. The exact one-pixel crop boundary stays put.
fn guides(c: &mut Canvas, d: &Dialog<'_>, focused: bool) {
    let layout = d.layout.get();
    let area = layout.frame();
    let grab = d.motion.contact.get().value().clamp(0., 1.1);
    let zoom = d.motion.zoom.get();
    let pulse = ((zoom.target() - zoom.value()) / 25.).tanh();
    let unit = layout.dpi as f64 / 96.;
    let (length, weight) = match c.colors.design.family() {
        Family::Island => (15., 2.6),
        Family::Deck => (10., 3.5),
        Family::Index => (20., 2.),
    };
    let corner = ((length + 8. * grab - 5. * pulse) * unit).round() as i32;
    let width = ((weight + grab + pulse.abs()) * unit).round().max(2.) as i32;
    let side = area.right - area.left;
    let stride = c.image.w as usize;
    let data = c.image.pixels();
    let mut blend = |x: i32, y: i32, color, amount| {
        let p = &mut data[(y + area.top) as usize * stride + (x + area.left) as usize];
        *p = mix(*p, color, amount);
    };
    for n in 0..side {
        let h = n.min(side - 1 - n);
        for j in 0..width.min(side) {
            let (color, alpha) = if j == 0 || h < corner {
                (0xffffff, 256)
            } else if j == 1 {
                (0x000000, 78)
            } else {
                continue;
            };
            for v in [j, side - 1 - j] {
                blend(n, v, color, alpha);
                blend(v, n, color, alpha);
            }
        }
        if grab > 0. && h >= width {
            for v in [side / 3, side - 1 - side / 3] {
                let alpha = (grab * 145.) as u32;
                blend(n, v, 0xffffff, alpha);
                blend(v, n, 0xffffff, alpha);
            }
        }
    }
    if focused && d.drag.get().is_none() {
        let r = layout.at(STAGE);
        let bounds = rect(0, 0, r.right - r.left, r.bottom - r.top);
        if c.colors.contrast {
            unsafe {
                let _ = DrawFocusRect(c.image.dc, &theme::inset(bounds, 3));
            }
        } else {
            c.focus(bounds, true);
        }
    }
}

// Three orbiting dots become the two segments of the check or exclamation.
// No fake progress: rotation is driven solely by the live import.
fn badge(c: &mut Canvas, d: &Dialog<'_>, r: RECT) {
    let m = &d.motion;
    let size = m.badge.get().value().max(0.);
    let mark = m.mark.get().value().clamp(-1., 1.);
    let abs = mark.abs();
    let unit = c.dpi as f64 / 96.;
    let radius = 11. * unit * size;
    if radius < 0.75 {
        return;
    }
    let x = r.right as f64 - 17. * unit;
    let y = r.bottom as f64 - 17. * unit;
    let a = c.colors;
    let error = (-mark * 255.) as u32;
    let color = theme::mix(a.blue, a.error, error);
    let ink = theme::mix(a.on_blue, a.paper, error);
    let disk = |v: f64| {
        rect(
            (x - v).round() as i32,
            (y - v).round() as i32,
            (x + v).round() as i32,
            (y + v).round() as i32,
        )
    };
    let corner = match a.design.family() {
        Family::Island => 1.,
        Family::Deck => 0.38,
        Family::Index => 0.18,
    };
    let edge = (radius * corner).round() as i32;
    c.fill(disk(radius + unit), a.paper, edge + unit.round() as i32);
    c.fill(disk(radius), color, edge);
    let points = if mark >= 0. {
        [(-0.49, 0.), (-0.14, 0.34), (0.51, -0.39)]
    } else {
        [(0., -0.50), (0., 0.04), (0., 0.46)]
    };
    let mut dots = [(0., 0.); 3];
    for (i, (a, b)) in points.into_iter().enumerate() {
        let (dy, dx) = ((m.phase.get() + i as f64 / 3.) * std::f64::consts::TAU).sin_cos();
        dots[i] = (
            x + radius * (dx * 0.5 * (1. - abs) + a * abs),
            y + radius * (dy * 0.5 * (1. - abs) + b * abs),
        );
    }
    let w = c.image.w;
    let pixels = c.image.pixels();
    let edges = disk(radius);
    for j in edges.top.max(0)..edges.bottom.min(r.bottom) {
        for i in edges.left.max(0)..edges.right.min(r.right) {
            let mut distance = f64::MAX;
            for n in 0..3 {
                let (a, b) = dots[n];
                let (u, v) = dots[(n + 1) % 3];
                let (dx, dy) = (u - a, v - b);
                let (xx, yy) = (i as f64 + 0.5 - a, j as f64 + 0.5 - b);
                let end = if n == 0 || (n == 1 && mark > 0.) {
                    abs
                } else {
                    0.
                };
                let t = ((xx * dx + yy * dy) / (dx * dx + dy * dy).max(0.01)).clamp(0., end);
                distance = distance.min((xx - t * dx).hypot(yy - t * dy));
            }
            let alpha = ((radius * 0.12 + 0.5 - distance).clamp(0., 1.) * 256.) as u32;
            let p = &mut pixels[(j * w + i) as usize];
            *p = mix(*p, ink, alpha);
        }
    }
}

impl Dialog<'_> {
    pub fn button(&self, draw: &NMCUSTOMDRAW) -> bool {
        let id = draw.hdr.idFrom as i32;
        if draw.dwDrawStage != CDDS_PREPAINT
            || self.colors.get().contrast
            || !matches!(
                id,
                SELECT | RESET | RESTORE | CLEAN | CONFIRM | SAVE | CANCEL | ZOOM
            )
        {
            return false;
        }
        let mut r = RECT::default();
        let h = draw.hdr.hwndFrom;
        if unsafe { GetClientRect(h, &mut r) }.is_err() || r.right <= 0 || r.bottom <= 0 {
            return false;
        }
        let look = self.look.borrow();
        look.buffer
            .paint(draw.hdc, r, |image| {
                let mut a = self.colors.get();
                let primary = id == SAVE
                    || id == SELECT && !self.cropping() && !self.restore.get()
                    || id == CANCEL && self.prompt.get().is_some();
                let kind = match id {
                    CONFIRM => {
                        a.ink = a.error;
                        a.accent = a.error;
                        a.border = theme::mix(a.paper, a.error, 116);
                        a.hover = theme::mix(a.paper, a.error, 16);
                        a.active = theme::mix(a.paper, a.error, 31);
                        Button::Secondary
                    }
                    CLEAN | RESTORE | RESET => {
                        if id != RESET {
                            a.accent = a.muted;
                        }
                        Button::Link
                    }
                    _ if primary => Button::Primary,
                    _ => Button::Secondary,
                };
                let mut c = Canvas {
                    image,
                    dpi: self.layout.get().dpi,
                    colors: a,
                };
                c.fill(r, a.paper, 0);
                let state = if id == ZOOM {
                    c.slider(r, draw, &self.controls)
                } else {
                    let state = self.controls.button(draw, false);
                    let mut buf = [0; 32];
                    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
                    let label = String::from_utf16_lossy(&buf[..n]);
                    c.button(r, state, kind, &label, &look.body, &look.body);
                    state
                };
                if state.focused {
                    c.focus(r, primary && state.enabled);
                }
            })
            .is_ok()
    }

    // Ordinary decode failures are inline and announced, so a replacement
    // choice needs no extra click. Never truncate an unusual system error.
    pub fn show_error(&self, e: &str) -> bool {
        use windows::Win32::UI::Accessibility::NotifyWinEvent;
        let alert = self.child(ALERT);
        let r = self.layout.get().at(ALERT);
        self.status(Status::Error);
        unsafe {
            let dc = GetDC(Some(alert));
            if dc.is_invalid() {
                return false;
            }
            let mut size = r;
            let old = SelectObject(dc, self.look.borrow().body.0.into());
            let height = DrawTextW(
                dc,
                &mut e.encode_utf16().collect::<Vec<_>>(),
                &mut size,
                DT_NOPREFIX | DT_WORDBREAK | DT_CALCRECT,
            );
            SelectObject(dc, old);
            ReleaseDC(Some(alert), dc);
            if height <= 0
                || height > r.bottom - r.top
                || size.right > r.right
                || SetWindowTextW(alert, &HSTRING::from(e)).is_err()
            {
                return false;
            }
            let top = r.bottom - height;
            if SetWindowPos(
                alert,
                Some(HWND_TOP),
                r.left,
                top,
                r.right - r.left,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
            .is_err()
            {
                return false;
            }
            let _ = SetFocus(Some(self.child(SELECT)));
            invalidate(self.child(STAGE));
            NotifyWinEvent(EVENT_OBJECT_NAMECHANGE, alert, OBJID_CLIENT.0, 0);
            NotifyWinEvent(EVENT_SYSTEM_ALERT, alert, OBJID_CLIENT.0, 0);
        }
        true
    }

    fn draw(&self, hwnd: HWND, dc: HDC, dirty: Option<RECT>) -> AppResult<()> {
        let layout = self.layout.get();
        let look = self.look.borrow();
        let a = self.colors.get();
        let stage = hwnd == self.child(STAGE);
        let projection = hwnd == self.child(LAYER);
        let prompt = projection || self.prompt.get().is_some();
        let mut bounds = layout.at(if stage { STAGE } else { 0 });
        if stage {
            bounds = rect(0, 0, bounds.right - bounds.left, bounds.bottom - bounds.top);
        }
        let mut result = Ok(());
        look.buffer.paint(dc, bounds, |image| {
            let mut c = Canvas {
                image,
                dpi: layout.dpi,
                colors: a,
            };
            if prompt && !stage {
                self.draw_sheet(&mut c, projection, dirty.is_some());
                return;
            }
            let preview = layout.at(PREVIEW);
            let copy = |dst: &mut Canvas, sample: &RefCell<Sample>, r: RECT| -> AppResult<()> {
                let mut cached = sample.borrow_mut();
                let src = cached.raster(self, stage)?;
                unsafe {
                    BitBlt(
                        dst.image.dc,
                        r.left,
                        r.top,
                        src.w,
                        src.h,
                        Some(src.dc),
                        0,
                        0,
                        SRCCOPY,
                    )
                }
                .map_err(error)
            };
            if stage {
                result = copy(&mut c, &look.stage, bounds);
                if result.is_ok() && self.cropping() {
                    guides(&mut c, self, unsafe { GetFocus() } == hwnd);
                }
                if self.motion.status.get() == Status::Error {
                    let alert = self.child(ALERT);
                    let mut r = RECT::default();
                    if unsafe {
                        IsWindowVisible(alert).as_bool() && GetWindowRect(alert, &mut r).is_ok()
                    } {
                        let area = layout.at(ALERT);
                        let stage = layout.at(STAGE);
                        let bottom = area.bottom - stage.top;
                        let msg = rect(
                            area.left - stage.left,
                            bottom - (r.bottom - r.top),
                            area.right - stage.left,
                            bottom,
                        );
                        c.panel(
                            theme::inset(msg, -layout.px(7)),
                            a.paper,
                            a.border,
                            layout.px(6),
                        );
                    }
                }
                return;
            }
            // Status changes only touch the preview. Keep text and footer
            // work out of the high-frequency path.
            if dirty == Some(preview) {
                result = copy(&mut c, &look.preview, preview);
                badge(&mut c, self, preview);
                return;
            }
            c.fill(dirty.unwrap_or(bounds), a.paper, 0);
            let footer = layout.at(FOOTER);
            c.fill(rect(0, footer.top, footer.right, footer.top + 1), a.line, 0);
            if self.restore.get() {
                c.text(
                    RECT {
                        right: layout.at(SAVE).left,
                        ..layout.at(RESTORE)
                    },
                    "恢复原图标？",
                    &look.body,
                    a.ink,
                    DT_LEFT,
                );
            }
            result = copy(&mut c, &look.preview, preview);
            badge(&mut c, self, preview);
            let r = layout.at(PERCENT);
            let color = if self.editable() { a.muted } else { a.disabled };
            c.text(r, "缩放", &look.body, color, DT_LEFT);
            let src = self.image.borrow();
            let percent =
                ((src.w.min(src.h) as f64 / self.crop.get().side as f64) * 100.).round() as i32;
            c.text(r, &format!("{percent}%"), &look.body, color, DT_RIGHT);
        })?;
        result
    }

    pub fn paint(&self, hwnd: HWND, msg: u32, w: WPARAM) -> LRESULT {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = if msg == WM_PAINT {
                BeginPaint(hwnd, &mut ps)
            } else {
                HDC(w.0 as _)
            };
            let result = self.draw(hwnd, dc, (msg == WM_PAINT).then_some(ps.rcPaint));
            if msg == WM_PAINT {
                let _ = EndPaint(hwnd, &ps);
            }
            if let Err(e) = result {
                self.finish(Err(e));
            }
            LRESULT(0)
        }
    }
}

#[test]
fn preview_does_not_sample_outside_a_one_pixel_crop() -> AppResult<()> {
    let mut src = Image {
        w: 3,
        h: 3,
        data: vec![0xff000000; 9],
    };
    src.data[4] = 0xff7699ff;
    let mut dib = Dib::new(16, 16)?;
    sample(
        &src,
        Crop {
            left: 1,
            top: 1,
            side: 1,
        },
        &mut dib,
        rect(0, 0, 16, 16),
        0,
        false,
        &mut Vec::new(),
    );
    assert!(dib.pixels().iter().all(|&p| p == src.data[4]));
    Ok(())
}

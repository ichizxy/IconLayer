//! Owned preview skies and the spatial filter shared with live wallpaper.
//! Never sample the final exposure, even on a clipped repaint.
use super::{AppResult, Canvas, Desktop, Images, Rect, Scene, mix};

#[derive(Default)]
pub(super) struct Preview {
    daylight: u8,
    transition: Option<Transition>,
    fog: Option<Fog>,
    exposures: Option<Exposures>,
}

struct Exposures {
    dusk: Vec<u32>,
    dawn: Vec<u32>,
}

impl Canvas {
    pub(crate) fn draw_preview(
        &mut self,
        desktop: &Desktop,
        images: &mut Images,
        focused: bool,
        daylight: u8,
    ) -> AppResult<()> {
        self.draw_frame(desktop, images, focused, Some(daylight))
    }

    // For a stationary scene, filter and composite each sky just once,
    // then interpolate the two full-resolution exposures. Scene damage
    // includes image serials and focus: never blend across a UI change.
    pub(super) fn relight(
        &mut self,
        scene: &Scene,
        images: &Images,
        daylight: Option<u8>,
        damage: &mut Option<Vec<Rect>>,
    ) -> AppResult<()> {
        let Some(preview) = &mut self.preview else {
            return Ok(());
        };
        let from = preview.daylight;
        let cached = preview.exposures.take();
        let daylight = daylight.filter(|_| self.contrast.is_none());
        let light = daylight.unwrap_or(from);
        let endpoint = matches!(light, 0 | 255);
        if daylight.is_none()
            || !damage.as_ref().is_some_and(Vec::is_empty)
            || endpoint && cached.is_none()
        {
            if cached.is_some() || light != from {
                self.set_preview_light(light);
                *damage = None;
            }
            return Ok(());
        }

        let frames = if let Some(frames) = cached {
            frames
        } else {
            // Usually one endpoint is already in the DIB. A scene that
            // just came to rest mid-transition needs both endpoints.
            if !matches!(from, 0 | 255) {
                self.set_preview_light(0);
                self.paint(scene, images, self.bounds)?;
            }
            let first = self.dib.pixels().to_vec();
            self.set_preview_light(if from == 255 { 0 } else { 255 });
            self.paint(scene, images, self.bounds)?;
            let second = self.dib.pixels().to_vec();
            if from == 255 {
                Exposures {
                    dawn: first,
                    dusk: second,
                }
            } else {
                Exposures {
                    dusk: first,
                    dawn: second,
                }
            }
        };
        self.mark_dirty(self.bounds);
        if endpoint {
            self.set_preview_light(light);
            let pixels = if light == 0 {
                &frames.dusk
            } else {
                &frames.dawn
            };
            self.dib.pixels().copy_from_slice(pixels);
        } else {
            dissolve(self.dib.pixels(), &frames.dusk, &frames.dawn, light);
            if let Some(preview) = &mut self.preview {
                preview.exposures = Some(frames);
            }
        }
        Ok(())
    }
}

struct Transition {
    dusk: Vec<u32>,
    dawn: Vec<u32>,
    // Convolution is linear. Crossfade the two filtered skies instead of
    // convolving a new full-resolution frame on every change of light.
    filtered: Option<(Fog, Fog)>,
}

// Reframe and relight the existing relief. Its crest moves up and to
// the other side of the panes; no second landscape synthesis on first use.
fn sunrise(dusk: &[u32], w: usize, h: usize) -> Vec<u32> {
    let ramp = [
        0xff121e35, 0xff263347, 0xff785b68, 0xffaf7271, 0xffeea377, 0xffffc89b, 0xffffdeb0,
        0xffffebc4, 0xfffff3dd,
    ];
    let palette: [u32; 256] =
        std::array::from_fn(|i| mix(ramp[i / 32], ramp[i / 32 + 1], (i % 32) as u32 * 8));
    let mut day = Vec::with_capacity(dusk.len());
    for y in 0..h {
        let row = (y + (h - y) * 2 / 9).min(h - 1) * w;
        let sky = ((h.saturating_sub(3 * y)) * 210 / h) as u32;
        let sun = (198 - y * 108 / h) as u32;
        let mut x = 0;
        let step = (1 << 24) / w;
        for &p in dusk[row..row + w].iter().rev() {
            let tone = palette[((p >> 8) & 255) as usize];
            let horizon = mix(tone, 0xff91cce8, sky);
            let u = x >> 16;
            day.push(mix(horizon, 0xffffdc9d, sun * (256 - u as u32) / 256));
            x += step;
        }
    }
    day
}

fn dissolve(out: &mut [u32], a: &[u32], b: &[u32], light: u8) {
    let t = u32::from(light) + u32::from(light > 127);
    for ((p, &a), &b) in out.iter_mut().zip(a).zip(b) {
        *p = mix(a, b, t);
    }
}

impl Preview {
    pub(super) fn set_light(&mut self, pixels: &mut [u32], w: i32, h: i32, light: u8) -> bool {
        if self.daylight == light {
            return false;
        }
        let skies = self.transition.get_or_insert_with(|| Transition {
            dusk: pixels.to_vec(),
            dawn: sunrise(pixels, w as usize, h as usize),
            filtered: None,
        });
        dissolve(pixels, &skies.dusk, &skies.dawn, light);
        self.daylight = light;
        if let Some(fog) = &mut self.fog {
            skies.blend(fog, w as usize, light);
        }
        true
    }

    pub(super) fn frost(&mut self, pixels: &[u32], width: usize) -> &Fog {
        self.fog.get_or_insert_with(|| {
            if let Some(skies) = &mut self.transition {
                let mut fog = Fog::new(&skies.dusk, width);
                skies.blend(&mut fog, width, self.daylight);
                fog
            } else {
                Fog::new(pixels, width)
            }
        })
    }
}

impl Transition {
    fn blend(&mut self, fog: &mut Fog, width: usize, light: u8) {
        let (a, b) = self
            .filtered
            .get_or_insert_with(|| (fog.clone(), Fog::new(&self.dawn, width)));
        dissolve(&mut fog.data, &a.data, &b.data, light);
    }
}

/// Eight-pixel area prefilter followed by a separable binomial blur.
/// Retain just 1/64 of the source, interpolate only inside damaged glass.
#[derive(Clone)]
pub(super) struct Fog {
    data: Vec<u32>,
    w: usize,
    h: usize,
}

impl Fog {
    fn new(src: &[u32], width: usize) -> Self {
        let height = src.len() / width;
        let w = width.div_ceil(8);
        let h = height.div_ceil(8);
        let mut data = Vec::with_capacity(w * h);
        for tile in src.chunks(width * 8) {
            for x in (0..width).step_by(8) {
                let right = (x + 8).min(width);
                let (mut rb, mut g) = (0, 0);
                for row in tile.chunks_exact(width) {
                    for &p in &row[x..right] {
                        rb += p & 0xff00ff;
                        g += p & 0xff00;
                    }
                }
                let n = ((right - x) * (tile.len() / width)) as u32;
                let avg = |v: u32| (v + n / 2) / n;
                data.push(0xff000000 | avg(rb >> 16) << 16 | avg(g >> 8) << 8 | avg(rb & 65535));
            }
        }
        blur(&mut data, w, h);
        Self { data, w, h }
    }

    #[inline]
    pub(super) fn sample(&self, x: usize, y: usize) -> u32 {
        let axis = |v: usize, len: usize| {
            let p = (2 * v).saturating_sub(7);
            (p >> 4, ((p >> 4) + 1).min(len - 1), ((p & 15) * 16) as u32)
        };
        let (a, b, t) = axis(x, self.w);
        let (c, d, u) = axis(y, self.h);
        let row = |j| mix(self.data[j * self.w + a], self.data[j * self.w + b], t);
        mix(row(c), row(d), u)
    }
}

pub(super) fn blur(data: &mut [u32], w: usize, h: usize) {
    let mut temp = vec![0; data.len()];
    for _ in 0..2 {
        sweep(data, &mut temp, w, h);
        sweep(&temp, data, h, w);
    }
}

// Clamp only at actual texture edges. Transpose on write for the next sweep.
fn sweep(src: &[u32], dst: &mut [u32], w: usize, h: usize) {
    for (y, row) in src.chunks_exact(w).enumerate() {
        for x in 0..w {
            let a = row[x.saturating_sub(2)];
            let b = row[x.saturating_sub(1)];
            let c = row[x];
            let d = row[(x + 1).min(w - 1)];
            let e = row[(x + 2).min(w - 1)];
            let sum = |mask: u32| -> u32 {
                let n = (a & mask) + 4 * (b & mask) + 6 * (c & mask) + 4 * (d & mask) + (e & mask);
                ((n + (mask & 0x80808)) >> 4) & mask
            };
            dst[x * h + y] = 0xff000000 | sum(0xff00ff) | sum(0xff00);
        }
    }
}

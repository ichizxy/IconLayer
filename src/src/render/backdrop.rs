//! Owned preview skies and their cached exposures.
//! Never sample the final exposure, even on a clipped repaint.
use super::{AppResult, Canvas, Desktop, Images, Paint, Rect, Scene, mix};
use ui_core::material::{Fog, dissolve};

pub(super) enum Base {
    Solid(u32),
    Preview {
        pixels: Vec<u32>,
        state: Box<Preview>,
    },
}

impl Base {
    pub(super) fn restore(&self, out: &mut Paint<'_>, area: Rect) {
        match self {
            Self::Solid(color) => out.clear(area, *color),
            Self::Preview { pixels, .. } => out.restore(area, pixels),
        }
    }

    #[cfg(test)]
    pub(super) fn preview_pixels(&mut self) -> &mut [u32] {
        let Self::Preview { pixels, .. } = self else {
            panic!("expected preview pixels");
        };
        pixels
    }
}

#[derive(Default)]
pub(super) struct Preview {
    colors: Option<(u32, u32)>,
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
    // Only the sample canvas owns a sky. Do not replace a transparent
    // desktop, a live texture or a system-contrast solid with theme colors.
    pub(super) fn select_preview(&mut self, colors: Option<(u32, u32)>) {
        let Base::Preview {
            pixels,
            state: preview,
        } = &mut self.backdrop
        else {
            return;
        };
        let colors = colors.filter(|_| self.contrast.is_none());
        if preview.colors == colors {
            return;
        }
        let light = preview.daylight;
        // Both cached exposures and both filtered planes belong to the
        // old pair. Keep just the progress of the ongoing transition.
        **preview = Preview {
            colors,
            ..Default::default()
        };
        if let Some((dusk, _)) = colors {
            pixels.fill(0xff000000 | dusk);
        } else {
            *pixels = super::wallpaper(self.dib.w, self.dib.h);
        }
        preview.set_light(pixels, self.dib.w, self.dib.h, light);
        self.previous = None;
    }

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
        let Base::Preview { state: preview, .. } = &mut self.backdrop else {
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
            if let Base::Preview { state, .. } = &mut self.backdrop {
                state.exposures = Some(frames);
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

impl Preview {
    pub(super) fn discard_exposures(&mut self) {
        self.exposures = None;
    }

    pub(super) fn set_light(&mut self, pixels: &mut [u32], w: i32, h: i32, light: u8) -> bool {
        if self.daylight == light {
            return false;
        }
        let skies = self.transition.get_or_insert_with(|| Transition {
            dusk: pixels.to_vec(),
            dawn: match self.colors {
                Some((_, dawn)) => vec![0xff000000 | dawn; pixels.len()],
                None => sunrise(pixels, w as usize, h as usize),
            },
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
        fog.blend(a, b, light);
    }
}

#[test]
fn swapping_preview_colors_preserves_the_light_but_not_the_old_exposures() -> AppResult<()> {
    let area = Rect {
        right: 48,
        bottom: 40,
        ..Default::default()
    };
    let mut sample = Canvas::new(area, super::Background::Preview)?;
    sample.set_preview_light(140);
    let original = sample.backdrop.preview_pixels().to_vec();
    let colors = Some((0x102030, 0x506070));
    sample.select_preview(colors);
    let mut expected = [0];
    dissolve(&mut expected, &[0xff102030], &[0xff506070], 140);
    assert!(
        sample
            .backdrop
            .preview_pixels()
            .iter()
            .all(|&p| p == expected[0])
    );
    sample.set_preview_light(255);
    assert!(
        sample
            .backdrop
            .preview_pixels()
            .iter()
            .all(|&p| p == 0xff506070)
    );
    sample.select_preview(None);
    sample.set_preview_light(140);
    assert_eq!(sample.backdrop.preview_pixels(), original);

    let mut desk = Canvas::new(area, super::Background::Transparent)?;
    desk.select_preview(colors);
    assert!(matches!(desk.backdrop, Base::Solid(0x01000000)));
    Ok(())
}

#[test]
fn uniform_canvases_restore_only_the_damage_without_a_pixel_plane() -> AppResult<()> {
    let area = Rect {
        left: -81,
        top: -23,
        right: 79,
        bottom: 81,
    };
    let strip = Rect {
        left: -5,
        right: -4,
        ..area
    };
    for (background, clear) in [
        (super::Background::Transparent, 0x01000000),
        (super::Background::Solid(0), 0),
        (super::Background::Solid(0xff509040), 0xff509040),
    ] {
        let mut canvas = Canvas::new(area, background)?;
        assert!(matches!(canvas.backdrop, Base::Solid(p) if p == clear));
        let pixels = canvas.dib.pixels();
        pixels.fill(0xffffffff);
        canvas
            .backdrop
            .restore(&mut Paint::new(area, strip, pixels), area);
        for (i, &pixel) in pixels.iter().enumerate() {
            let x = area.left + (i % 160) as i32;
            assert_eq!(pixel, if x == strip.left { clear } else { 0xffffffff });
        }
        canvas
            .backdrop
            .restore(&mut Paint::new(area, area, pixels), area);
        assert!(pixels.iter().all(|&pixel| pixel == clear));
    }
    Ok(())
}

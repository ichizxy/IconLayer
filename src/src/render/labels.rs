//! Style the existing glyph mask, never the measurements used for wrapping,
//! hit tests or placement. The cached result fades as one image during drag.
use super::{Image, fade, over};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LabelStyle {
    Native,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Plate {
    pub ink: u32,
    paper: u32,
    pub extra: i32,
}

fn px(dpi: u32, dip: i32) -> i32 {
    (dpi as i32 * dip + 48) / 96
}

impl LabelStyle {
    pub(super) fn plate(self, dpi: u32, margin: i32) -> Option<Plate> {
        let (ink, paper) = match self {
            Self::Native => return None,
            Self::Light => (0xff142032, fade(0xfff8fbff, 216)),
            Self::Dark => (0xffffffff, fade(0xff101a28, 194)),
        };
        // Short native titles are measured tightly. Borrow only spare space
        // within the frame, beyond the raster's existing two-pixel inset.
        Some(Plate {
            ink,
            paper,
            extra: (margin - 2).clamp(0, px(dpi, 5)),
        })
    }
}

impl Plate {
    pub(super) fn mount(self, mask: Image, dpi: u32, height: i32) -> Image {
        let w = mask.w + self.extra * 2;
        let h = mask.h;
        // A preview mask may span the whole column, even for a single
        // letter. Size the backing to the widest visible ink, not the slot.
        let inset = mask
            .data
            .chunks_exact(mask.w as usize)
            .filter_map(|row| {
                let left = row.iter().position(|&p| p != 0)?;
                let right = row.iter().rev().position(|&p| p != 0)?;
                Some(self.extra + left.min(right) as i32)
            })
            .min();
        let Some(inset) = inset else {
            return mask;
        };
        let mut data = vec![0; (w * h) as usize];
        // Preserve a gutter even when two full-width titles meet.
        let left = (inset - px(dpi, 5)).max(1);
        let right = w - left;
        // The last four pixels of an ordinary mask are reserved for the
        // native shadow. In an upward expansion they can touch the icon.
        let radius = px(dpi, 4).min((right - left) / 2).min(height / 2);
        for y in 0..height {
            let row = &mut data[(y * w) as usize..((y + 1) * w) as usize];
            let dy = radius - y.min(height - 1 - y);
            if dy > 0 {
                let r = radius as f32;
                let edge = r - (r * r - (dy as f32 - 0.5).powi(2)).sqrt();
                let offset = edge as i32;
                let color = fade(self.paper, ((1. - edge.fract()) * 255.) as u32);
                row[(left + offset) as usize] = color;
                row[(right - offset - 1) as usize] = color;
                row[(left + offset + 1) as usize..(right - offset - 1) as usize].fill(self.paper);
            } else {
                row[left as usize..right as usize].fill(self.paper);
            }
        }
        for (dest, src) in data
            .chunks_exact_mut(w as usize)
            .zip(mask.data.chunks_exact(mask.w as usize))
        {
            for (p, &ink) in dest[self.extra as usize..].iter_mut().zip(src) {
                *p = over(*p, ink);
            }
        }
        Image { w, h, data }
    }
}

//! Opaque fallback for native child windows. The untextured top of the
//! pane meets the navigation controls without seams. A child can pass
//! the same bounds translated to its own origin to sample the same wash.
use super::*;

impl Canvas<'_> {
    pub(in crate::settings) fn mist(&mut self, r: RECT) {
        let a = self.colors;
        self.fill(r, a.soft, 0);
        if !a.frosted() {
            return;
        }
        let width = r.right - r.left;
        let height = r.bottom - r.top;
        let stride = self.image.w;
        let left = r.left.max(0);
        let right = r.right.min(stride);
        if left >= right || height <= 0 {
            return;
        }
        let bottom = r.bottom.min(self.image.h);
        let pixels = self.image.pixels();
        // Low-frequency, overlapping cool reflections. Interpolate only
        // the visible span; no wallpaper capture or per-frame blur.
        let mist = a.design.definition().mist;
        let sky = mix(a.soft, a.accent, mist.sky_weight);
        let ice = mix(a.soft, mist.ice, mist.ice_weight);
        for y in (r.top + height * 45 / 100).max(0)..bottom {
            let t = (y - r.top) as f32 / height as f32;
            let falloff = |d: f32| ((1. - d * d).max(0.).powi(2) * 255.) as u32;
            let l = mix(a.soft, sky, falloff((t - 0.84) / 0.39));
            let z = mix(
                mix(a.soft, a.paper, falloff((t - 0.62) / 0.17)),
                ice,
                falloff((t - 1.03) / 0.33),
            );
            let row = &mut pixels[(y * stride + left) as usize..(y * stride + right) as usize];
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = mix(l, z, ((x as i32 + left - r.left) * 255 / width) as u32);
            }
        }
    }
}

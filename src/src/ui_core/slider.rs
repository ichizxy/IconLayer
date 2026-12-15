use super::{Colors, Family, Interaction};

/// Fractional physical pixels. The caller owns clipping and compositing.
pub trait Painter {
    fn shape(&mut self, bounds: [f64; 4], radius: f64, rgb: u32);

    /// The visible grip can receive a material finish without deriving
    /// a second thumb position or changing the hit geometry.
    fn thumb(&mut self, bounds: [f64; 4], radius: f64, rgb: u32) {
        self.shape(bounds, radius, rgb);
    }
}

/// Geometry supplied by the actual input control. Animation follows the
/// native thumb, never the other way round, even during rapid reversals.
#[derive(Clone, Copy, Debug)]
pub struct Slider {
    pub width: f64,
    pub height: f64,
    pub unit: f64,
    pub start: f64,
    pub end: f64,
    pub thumb: f64,
    pub lag: f64,
}

impl Slider {
    pub fn tail(self) -> f64 {
        ((self.lag - self.thumb) / self.unit / 7.).tanh()
    }

    /// The console has its own graduated scale and calibrated keycap.
    /// Return false before drawing to delegate that legacy path to the host.
    pub fn paint(self, out: &mut impl Painter, family: Family, a: Colors, s: Interaction) -> bool {
        let Self {
            start,
            end,
            thumb: x,
            unit: u,
            width,
            height,
            ..
        } = self;
        let y = height / 2.;
        let tail = self.tail();
        let pulse = (s.press + tail.abs() * 0.7).clamp(-0.12, 1.);
        let accent = if s.enabled { a.accent } else { a.disabled };
        match family {
            Family::Island => {
                let band = (2. + pulse * 0.65) * u;
                out.shape([start, y - band, end, y + band], band, a.line);
                out.shape([start, y - band, x, y + band], band, accent);
                let ry = ((8. + s.heat + 1.4 * pulse - 1.2 * tail.abs()) * u).min(y);
                let rx = ry + tail.abs() * 2. * u;
                let cx = x + 2.4 * u * tail;
                let l = (cx - rx).max(0.);
                let z = (cx + rx).min(width);
                out.thumb([l, y - ry, z, y + ry], ry, accent);
                let core = ((5. - pulse * 1.6) * u).min(ry).min(x - l).min(z - x);
                out.shape([x - core, y - core, x + core, y + core], core, a.paper);
            }
            Family::Index => {
                out.shape([start, y - u, end, y + u], 0., a.border);
                out.shape([start, y - u, x, y + u], 0., accent);
                let ry = ((7. + s.heat + 1.3 * pulse) * u).min(y);
                let rx = (2.5 + pulse) * u;
                out.thumb([x - rx, y - ry, x + rx, y + ry], u, accent);
            }
            Family::Deck => return false,
        }
        true
    }
}

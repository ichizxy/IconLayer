//! Closed-form, critically damped motion. One shared degree of freedom keeps
//! a moving panel, its header and its slots together even on a dropped frame.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Spring {
    omega: f64,
    launch: f64,
    residual: f64,
    slope: f64,
}

impl Spring {
    pub(super) fn new(omega: f64, launch: f64) -> Self {
        let end = (-omega).exp();
        Self {
            omega,
            launch,
            residual: (1. + omega - launch) * end,
            slope: (launch + omega * (omega - launch)) * end,
        }
    }

    /// Solve x'' + 2ωx' + ω²(x − 1) = 0 in units of one user duration.
    /// A cubic removes just the terminal error and velocity, without
    /// changing either initial condition. No long tail or final pixel jump.
    pub(super) fn sample(self, t: f64) -> (f64, f64) {
        let delta = (self.omega - self.launch) * t;
        let decay = (-self.omega * t).exp();
        let position =
            1. - (1. + delta) * decay + self.residual * smooth(t) + self.slope * t * t * (1. - t);
        let velocity = (self.launch + self.omega * delta) * decay
            + self.residual * 6. * t * (1. - t)
            + self.slope * t * (2. - 3. * t);
        (position, velocity)
    }

    pub(super) fn retarget(
        pace: Pace,
        previous: Option<&Motion>,
        from: &PanelFrame,
        to: &PanelFrame,
        duration: Duration,
    ) -> Option<Self> {
        let motion = to.design.panel_motion();
        let omega = match pace {
            Pace::Fold => motion.fold,
            Pace::Peek => motion.peek,
            Pace::Page => motion.page,
            Pace::Lens => motion.lens,
            Pace::Standard => return None,
        };
        let mut launch = 0.;
        if let Some(old) = previous.filter(|p| p.pace == pace)
            && let Some(spring) = old.spring
        {
            let seconds = old.duration.as_secs_f64();
            let speed = spring.sample(old.elapsed.as_secs_f64() / seconds).1;
            let scale = project(old, from, to) * duration.as_secs_f64() / seconds;
            // Near the destination a single physical pixel may be the entire
            // remaining distance. Bound that quantization impulse.
            launch = (speed * scale).clamp(-omega, omega);
        }
        Some(Self::new(omega, launch))
    }
}

// Project physical velocity onto the new displacement. A reversal changes
// its sign; a move to an unrelated icon must not inherit the previous zoom.
fn project(old: &Motion, from: &PanelFrame, to: &PanelFrame) -> f64 {
    let (a, b) = (&old.start, &old.target);
    let (mut dot, mut norm) = (0., 0.);
    let mut axis = |x: i32, y: i32, u: i32, v: i32| {
        let d = f64::from(v - u);
        dot += f64::from(y - x) * d;
        norm += d * d;
    };
    match old.pace {
        Pace::Peek => axis(h(a.content), h(b.content), h(from.content), h(to.content)),
        Pace::Fold => axis(
            a.paint.closed.into(),
            b.paint.closed.into(),
            from.paint.closed.into(),
            to.paint.closed.into(),
        ),
        Pace::Page => {
            if let (Some(a), Some(b), Some(u), Some(v)) =
                (a.indicator, b.indicator, from.indicator, to.indicator)
            {
                axis(center(a).x, center(b).x, center(u).x, center(v).x);
            }
        }
        Pace::Lens => {
            for ((a, b), (u, v)) in a
                .slots
                .iter()
                .zip(&b.slots)
                .zip(from.slots.iter().zip(&to.slots))
            {
                if a.id == u.id {
                    axis(w(a.icon), w(b.icon), w(u.icon), w(v.icon));
                }
            }
        }
        Pace::Standard => {}
    }
    if norm == 0. { 0. } else { dot / norm }
}

#[test]
fn the_deadline_is_at_rest_even_with_an_incoming_velocity() {
    for omega in [6., 6.2, 7.8] {
        for launch in [-4., 0., 2., 5.] {
            let spring = Spring::new(omega, launch);
            assert_eq!(spring.sample(0.), (0., launch));
            let (p, v) = spring.sample(1.);
            assert!((p - 1.).abs() < 1e-12 && v.abs() < 1e-12);
        }
    }
}

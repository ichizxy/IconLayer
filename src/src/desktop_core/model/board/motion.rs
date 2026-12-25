//! Interruptible transitions. Elapsed wall time chooses the sample; there
//! is no frame-count or global animation loop. Only changing panels tween.
use super::*;
use geometry::{center, h, rect, shift, w};
mod spring;
use spring::Spring;

#[derive(Clone, Copy, PartialEq)]
enum Pace {
    Fold,
    Peek,
    Page,
    Lens,
    Standard,
}

#[derive(Clone)]
pub(super) struct Motion {
    // Start is indexed like the target, including items entering from a
    // previous page. Double-buffer only this visible viewport, not the listing.
    start: PanelFrame,
    target: PanelFrame,
    next: PanelFrame,
    pace: Pace,
    spring: Option<Spring>,
    coast: Option<(Point, Rect)>,
    elapsed: Duration,
    duration: Duration,
}

/// Map the destination layout back inside the starting capsule. New content
/// must not appear at the final screen position ahead of its moving panel.
fn rebase(r: Rect, from: Rect, to: Rect) -> Rect {
    let x = |v| {
        to.left + (i64::from(v - from.left) * i64::from(w(to)) / i64::from(w(from).max(1))) as i32
    };
    let y = |v| {
        to.top + (i64::from(v - from.top) * i64::from(h(to)) / i64::from(h(from).max(1))) as i32
    };
    Rect {
        left: x(r.left),
        top: y(r.top),
        right: x(r.right),
        bottom: y(r.bottom),
    }
}

fn strip(f: &PanelFrame) -> Rect {
    let mut r = f.grip;
    if let Some(button) = f.more.or(f.fold) {
        r.right = button.left;
    }
    r
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn visibility(closed: u8) -> f64 {
    smooth((0.82 - f64::from(closed) / 255.) / 0.74)
}

fn fold_slot(slot: &mut Slot, natural: &Slot, style: Style) {
    // Give captions their full baseline first. Only the square artwork and
    // the breathing room around it may shrink; never raster half a line.
    let mut zone = slot.bounds;
    if let (Some(label), Some(line)) = (&mut slot.label, natural.label) {
        let list = style.layout.list();
        let line_height = if list {
            geometry::px(slot.dpi, geometry::label_height(style))
        } else {
            h(line)
        };
        if h(zone) <= line_height {
            slot.alpha = 0;
            slot.label = None;
        } else if list {
            label.top = zone.top;
            label.bottom = zone.bottom;
        } else {
            label.bottom = zone.bottom;
            label.top = zone.bottom - line_height;
            // Below half visibility the label is not painted. Recover its
            // space gradually rather than crushing the artwork into a sliver.
            zone.bottom -= line_height * i32::from(slot.alpha.min(INTERACTIVE_ALPHA))
                / i32::from(INTERACTIVE_ALPHA);
        }
    }
    if !slot.interactive() {
        slot.label = None;
    }
    let size = w(slot.icon).min(h(slot.icon)).min(h(zone)).max(1);
    let x = center(slot.icon).x - size / 2;
    let y = (center(slot.icon).y - size / 2)
        .min(zone.bottom - size)
        .max(zone.top);
    slot.icon = rect(x, y, size, size);
}

fn origins(start: &mut PanelFrame, target: &PanelFrame, bindings: &Bindings, pace: Pace) {
    // Returning to the previous page promotes its current pixels. A third
    // page retains just the stronger outgoing layer, never a trail of pages.
    // The preview never enters PanelFrame::slots. Within a private starting
    // sample only, let those same IDs seed either a page turn or a full open.
    if !start.paint.peek.is_empty() {
        start.slots = std::mem::take(&mut start.paint.peek);
    }
    let incoming = if target.collapsed {
        &target.paint.peek
    } else {
        &target.slots
    };
    let folded = target.collapsed && incoming.is_empty();
    let old = &mut start.slots;
    let fading = &mut start.paint.slots;
    let returning = !folded && fading.first().is_some_and(|s| s.tab == target.active);
    let strength = |slots: &[Slot]| slots.first().map_or(0, |s| s.alpha);
    if returning || ((start.active != target.active || folded) && strength(old) >= strength(fading))
    {
        std::mem::swap(old, fading);
    }
    fading.retain(|s| bindings.owner(s.id) == Some(s.tab));
    if old.iter().map(|s| s.id).eq(incoming.iter().map(|s| s.id)) {
        return;
    }
    let previous: HashMap<_, _> = old.drain(..).map(|s| (s.id, s)).collect();
    for slot in incoming {
        if let Some(s) = previous.get(&slot.id) {
            old.push(*s);
            continue;
        }
        let dy = if pace == Pace::Standard {
            geometry::px(slot.dpi, 10).min(target.content.bottom - slot.bounds.bottom)
        } else {
            0
        };
        let enter = |r| rebase(shift(r, 0, dy), target.content, start.content);
        old.push(Slot {
            bounds: enter(slot.bounds),
            icon: enter(slot.icon),
            label: slot.label.map(enter),
            alpha: 0,
            ..*slot
        });
    }
}

fn sample(start: &PanelFrame, target: &PanelFrame, frame: &mut PanelFrame, pace: Pace, t: f64) {
    let blend = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
    let mix = |a: Rect, b: Rect| a.interpolate(b, t);
    let motion = start.design.panel_motion();
    let opt = |a: Option<Rect>, b: Option<Rect>| {
        b.map(|r| {
            mix(
                a.unwrap_or_else(|| rebase(r, target.bounds, start.bounds)),
                r,
            )
        })
    };
    frame.bounds = mix(start.bounds, target.bounds);
    frame.radius = blend(start.radius, target.radius);
    frame.grip = mix(start.grip, target.grip);
    let mut content = target.content;
    if pace == Pace::Peek && h(content) == 0 && start.content.bottom <= start.grip.top {
        content.top = target.grip.top;
        content.bottom = target.grip.top;
    }
    frame.content = mix(start.content, content);
    // A bottom-anchored strip and the full body are on opposite sides of
    // the header. Reveal the incoming art from behind the moving rail.
    if frame.content.overlaps(frame.grip) {
        if frame.grip.top - frame.content.top > frame.content.bottom - frame.grip.bottom {
            frame.content.bottom = frame.grip.top.max(frame.content.top);
        } else {
            frame.content.top = frame.grip.bottom.min(frame.content.bottom);
        }
    }
    let control = |old: Option<Rect>, new: Option<Rect>| {
        new.map(|v| mix(old.unwrap_or_else(|| rebase(v, target.grip, start.grip)), v))
    };
    frame.fold = control(start.fold, target.fold);
    frame.more = control(start.more, target.more);
    frame.scroll = opt(start.scroll, target.scroll);
    frame.heat = blend(start.heat.into(), target.heat.into()).clamp(0, 255) as u8;
    frame.paint.closed =
        blend(start.paint.closed.into(), target.paint.closed.into()).clamp(0, 255) as u8;
    frame.paint.lens = match (start.paint.lens, target.paint.lens) {
        (None, None) => None,
        (Some((from, a)), Some((to, b))) => {
            let mut r = mix(from, to);
            // Elongate along the actual travel axis. The previous footprint
            // already includes any residual stretch at reversal.
            let travel = if target.horizontal() {
                (center(to).x - center(from).x).abs()
            } else {
                (center(to).y - center(from).y).abs()
            };
            let reach = (travel / 5).min(geometry::px(frame.dpi, 10));
            let extra = (f64::from(reach) * 4. * t.max(0.) * (1. - t)).round() as i32;
            if target.horizontal() {
                r.left -= extra;
                r.right += extra;
            } else {
                r.top -= extra;
                r.bottom += extra;
            }
            Some((r, blend(a.into(), b.into()).clamp(0, 255) as u8))
        }
        (Some((r, a)), None) => Some((r, blend(a.into(), 0).clamp(0, 255) as u8)),
        (None, Some((r, b))) => Some((r, blend(0, b.into()).clamp(0, 255) as u8)),
    };
    frame.paint.bud = start.paint.bud && frame.paint.bud_alpha() > 0;
    if frame.paint.bud {
        frame.fold = None;
        frame.more = None;
    }
    frame.paint.empty =
        blend(start.paint.empty.into(), target.paint.empty.into()).clamp(0, 255) as u8;

    // A missing title or indicator originates on the rail, never at a
    // fraction of the body height. Keep the controls' width out of the strip.
    let (a, b, r) = (strip(start), strip(target), strip(frame));
    let header = |old: Option<Rect>, new: Option<Rect>| {
        new.map(|v| mix(old.unwrap_or_else(|| rebase(v, b, a)), v))
    };
    frame.title = header(start.title, target.title);
    frame.paint.title = start
        .title
        .filter(|_| target.title.is_none() && pace == Pace::Fold)
        .map(|v| rebase(v, a, r));
    if frame.tabs.is_empty() && !target.tabs.is_empty() {
        std::mem::swap(&mut frame.tabs, &mut frame.paint.tabs);
    }
    frame.indicator = header(start.indicator, target.indicator);
    if pace == Pace::Page
        && motion.stretch_dip > 0
        && let (Some(old), Some(pill), Some(goal)) =
            (start.indicator, &mut frame.indicator, target.indicator)
    {
        // The leading edge travels a little faster than the trailing edge.
        // Both remain inside the rail, including a retarget during a stretch.
        let travel = (center(goal).x - center(old).x).abs();
        let reach = f64::from((travel / 8).min(geometry::px(frame.dpi, motion.stretch_dip)));
        let extra = (reach * 4. * t.max(0.) * (1. - t)).round() as i32;
        pill.left = (pill.left - extra).max(r.left);
        pill.right = (pill.right + extra).min(r.right);
    }
    frame.paint.indicator = None;
    for (tab, to) in frame.tabs.iter_mut().zip(&target.tabs) {
        let from = start.tabs.iter().find(|s| s.id == tab.id).map(|s| s.bounds);
        tab.bounds = header(from, Some(to.bounds)).unwrap();
    }
    if target.collapsed {
        for (tab, from) in frame.paint.tabs.iter_mut().zip(&start.tabs) {
            tab.bounds = rebase(from.bounds, a, r);
        }
        frame.paint.indicator = start.indicator.map(|v| rebase(v, a, r));
    } else if !frame.paint.strip_interactive() {
        // The strip isn't actionable until it has replaced the capsule.
        std::mem::swap(&mut frame.tabs, &mut frame.paint.tabs);
        frame.paint.indicator = frame.indicator.take();
    }

    let opacity = match pace {
        Pace::Fold => {
            let from = visibility(start.paint.closed);
            let to = visibility(target.paint.closed);
            if from == to {
                t
            } else {
                (visibility(frame.paint.closed) - from) / (to - from)
            }
        }
        _ => t,
    };
    let forward = start
        .indicator
        .zip(target.indicator)
        .is_none_or(|(x, y)| center(x).x <= center(y).x);
    let dissolve = |slot: &Slot| {
        if pace != Pace::Page {
            return opacity;
        }
        // The page turns in indicator order, rather than superimposing every
        // pair of icons and captions at the same instant.
        let vertical = motion.vertical(target.style.edge.vertical(), target.horizontal());
        let spread = motion.spread;
        let axis = if vertical {
            f64::from(center(slot.bounds).y - frame.content.top)
                / f64::from(h(frame.content).max(1))
        } else {
            f64::from(center(slot.bounds).x - frame.content.left)
                / f64::from(w(frame.content).max(1))
        };
        let rank = if forward { axis } else { 1. - axis }.clamp(0., 1.);
        smooth((t - rank * spread) / (1. - spread))
    };
    let (slots, incoming) = if target.collapsed {
        (&mut frame.paint.peek, &target.paint.peek)
    } else {
        (&mut frame.slots, &target.slots)
    };
    for ((slot, a), b) in slots.iter_mut().zip(&start.slots).zip(incoming) {
        slot.lens_rank = if t == 0. { a.lens_rank } else { b.lens_rank };
        slot.bounds = mix(a.bounds, b.bounds);
        slot.icon = mix(a.icon, b.icon);
        slot.label =
            if a.label.is_none() && a.interactive() && frame.paint.closed > INTERACTIVE_ALPHA {
                None
            } else {
                opt(a.label, b.label)
            };
        slot.alpha = (f64::from(a.alpha) + f64::from(255 - a.alpha) * dissolve(slot)).round() as u8;
        if matches!(pace, Pace::Fold | Pace::Peek) {
            fold_slot(slot, b, target.style);
            if !frame.content.contains(center(slot.icon)) {
                slot.alpha = 0;
            }
        } else {
            let size = w(slot.icon).min(h(slot.icon)).max(1);
            let c = center(slot.icon);
            slot.icon = rect(c.x - size / 2, c.y - size / 2, size, size);
        }
    }
    for (slot, from) in frame.paint.slots.iter_mut().zip(&start.paint.slots) {
        *slot = *from;
        slot.alpha = (f64::from(from.alpha) * (1. - dissolve(slot))).round() as u8;
        if matches!(pace, Pace::Fold | Pace::Peek) {
            let place = |v| rebase(v, start.content, frame.content);
            slot.bounds = place(from.bounds);
            slot.icon = place(from.icon);
            slot.label = from.label.map(place);
            fold_slot(slot, from, target.style);
        }
    }
}

impl Motion {
    fn begin(
        old: Option<PanelFrame>,
        target: PanelFrame,
        bindings: &Bindings,
        previous: Option<&Self>,
        coast: Option<(Point, Rect)>,
        hover_ms: Option<u64>,
    ) -> Self {
        let mut start = old.unwrap_or_else(|| {
            let mut seed = target.clone();
            let middle = center(target.bounds);
            let width = w(target.bounds) * 9 / 10;
            let height = h(target.bounds) * 9 / 10;
            seed.bounds = rect(middle.x - width / 2, middle.y - height / 2, width, height);
            seed.grip = rebase(seed.grip, target.bounds, seed.bounds);
            seed.content = rebase(seed.content, target.bounds, seed.bounds);
            seed.title = None;
            seed.more = None;
            seed.fold = None;
            seed.scroll = None;
            seed.indicator = None;
            seed.tabs.clear();
            seed.slots.clear();
            seed
        });
        let hover = start.active == target.active
            && start.style == target.style
            && start.collapsed == target.collapsed;
        // Leaving a moving panel changes its heat, not its destination.
        // Continue the same clock even if the last pixel has rounded home.
        let continuing = previous.filter(|m| {
            matches!(m.pace, Pace::Fold | Pace::Peek)
                && m.target.bounds == target.bounds
                && m.target.collapsed == target.collapsed
                && m.target.style == target.style
                && m.target.active == target.active
                // Once the body is open, a new icon zoom needs its own
                // hover clock, not whatever fraction of a fold remains.
                && (start.paint.closed != target.paint.closed
                    || (m.target.slots == target.slots && m.target.paint.lens == target.paint.lens))
                && m.coast.is_none()
                && coast.is_none()
                && start.paint.transfer.is_none()
        });
        let pace = if let Some(old) = continuing {
            old.pace
        } else if start.paint.closed == 255
            && target.collapsed
            && start.active == target.active
            && (h(start.content) != h(target.content)
                || start.paint.peek.is_empty() != target.paint.peek.is_empty())
        {
            // Two clicks before the next sample restore the semantic fold
            // state, but a visible preview still has its own distance to travel.
            if h(start.content) == 0 && target.content.bottom <= target.grip.top {
                start.content.top = start.grip.top;
                start.content.bottom = start.grip.top;
            }
            Pace::Peek
        } else if start.collapsed != target.collapsed || start.paint.closed != target.paint.closed {
            Pace::Fold
        } else if start.active != target.active || !start.paint.slots.is_empty() {
            Pace::Page
        } else if hover
            && target.style.layout == Layout::Dock
            && start
                .slots
                .iter()
                .map(|s| s.id)
                .eq(target.slots.iter().map(|s| s.id))
        {
            Pace::Lens
        } else {
            Pace::Standard
        };
        let ms = target.style.duration_ms as u64;
        // For a short return, keep the acceleration scale (distance/time²)
        // of a full stroke instead of squeezing the whole spring into a tick.
        let partial = |ms: u64, distance: i32, full: i32| {
            (ms as f64 * (f64::from(distance) / f64::from(full.max(1))).sqrt()).round() as u64
        };
        let duration = match pace {
            _ if coast.is_some() || start.paint.transfer.is_some() => ms,
            Pace::Lens => hover_ms.unwrap_or(ms / 3),
            Pace::Peek => {
                let (from, to) = (h(start.content), h(target.content));
                let full = previous
                    .filter(|m| m.pace == Pace::Peek)
                    .map_or(0, |m| h(m.target.content))
                    .max(from.max(to));
                partial(ms * 3 / 4, (from - to).abs(), full)
            }
            Pace::Fold => partial(
                ms,
                start.paint.closed.abs_diff(target.paint.closed).into(),
                255,
            ),
            Pace::Standard if hover => hover_ms.unwrap_or(ms / 2),
            _ => ms,
        };
        let duration = Duration::from_millis(duration.max(1));
        let (spring, elapsed, duration) = if let Some(m) = continuing {
            let phase = m.elapsed.as_secs_f64() / m.duration.as_secs_f64();
            (m.spring.map(|s| s.remaining(phase)), m.elapsed, m.duration)
        } else {
            let spring = if coast.is_some() {
                Some(Spring::new(6.4, 0.))
            } else {
                Spring::retarget(pace, previous, &start, &target, duration)
            };
            (spring, Duration::ZERO, duration)
        };
        if start.tabs.is_empty() {
            start.tabs = std::mem::take(&mut start.paint.tabs);
            start.indicator = start.paint.indicator.take();
        }
        start.title = start.title.or(start.paint.title.take());
        origins(&mut start, &target, bindings, pace);
        let mut next = target.clone();
        next.paint.slots.clone_from(&start.paint.slots);
        if pace == Pace::Page
            && target.design.panel_motion().rolling
            && target.style.layout != Layout::Dock
            && !target.collapsed
            && let Some(old) = next.paint.slots.first()
            && old.tab != target.active
        {
            // A cropped or stretched indicator can already be at its destination
            // when the user reverses. Keep each face on its original side.
            next.paint.turn_left = Some(match start.paint.turn_left {
                Some(id) if id == target.active || id == old.tab => id,
                _ if start
                    .indicator
                    .zip(target.indicator)
                    .is_some_and(|(a, b)| center(a).x > center(b).x) =>
                {
                    old.tab
                }
                _ => target.active,
            });
        }
        if target.collapsed {
            next.paint.tabs.clone_from(&start.tabs);
        }
        sample(&start, &target, &mut next, pace, 0.);
        next.paint.transfer = start.paint.transfer.and_then(|s| s.sample(&target, 0.));
        Self {
            start,
            target,
            next,
            pace,
            spring,
            coast,
            elapsed,
            duration,
        }
    }

    fn advance(&mut self, frame: &mut PanelFrame, dt: Duration) -> bool {
        self.elapsed = self.elapsed.saturating_add(dt);
        let next = if self.elapsed >= self.duration {
            &mut self.target
        } else {
            let phase = self.elapsed.as_secs_f64() / self.duration.as_secs_f64();
            let t = self.spring.as_ref().map_or_else(
                || 1. - (1. - phase).powi(3),
                |spring| spring.sample(phase).0,
            );
            sample(&self.start, &self.target, &mut self.next, self.pace, t);
            self.next.paint.transfer = self
                .start
                .paint
                .transfer
                .and_then(|s| s.sample(&self.target, phase));
            if let Some((kick, work)) = self.coast {
                // Under-damped impulse about the committed trajectory. No
                // integration drift, no overshoot through the work edge.
                let wave = 1.84 * (8. * phase).sin() * (-3.6 * phase).exp() * (1. - phase * phase);
                let r = self.next.bounds;
                let delta = |v, lo: i32, hi: i32| {
                    ((f64::from(v) * wave).round() as i32).clamp(lo.min(0), hi.max(0))
                };
                self.next.translate(
                    delta(kick.x, work.left - r.left, work.right - r.right),
                    delta(kick.y, work.top - r.top, work.bottom - r.bottom),
                );
            }
            &mut self.next
        };
        next.hot = frame.hot;
        let changed = *frame != *next;
        std::mem::swap(frame, next);
        changed
    }
}

#[derive(Clone, Default)]
pub(super) struct FoldTimer {
    elapsed: Duration,
    revealed: bool,
}

impl FoldTimer {
    fn remaining(&self, p: &Panel) -> Duration {
        // Even with immediate collapse on pointer exit, an explicit reveal
        // must last long enough to be seen. Hover discards this one-off grace.
        let ms = if self.revealed && p.style.delay_ms == 0 {
            Style::new(p.style.layout).delay_ms
        } else {
            p.style.delay_ms
        };
        Duration::from_millis(ms as u64).saturating_sub(self.elapsed)
    }

    fn expired(&self, p: &Panel) -> bool {
        self.remaining(p).is_zero()
    }
}

impl Board {
    /// Visual choice only. Keep the user's active drag, scroll offsets, timer
    /// and in-flight trajectory. Switching away can retract a transient peek.
    pub fn set_design(&mut self, design: Design) {
        if self.design == design {
            return;
        }
        self.design = design;
        for f in &mut self.frames {
            f.design = design;
        }
        for m in self.motion.values_mut() {
            // Keep the starting sample's trajectory until the next gesture.
            m.next.design = design;
            m.target.design = design;
        }
        if let Some(p) = &mut self.press {
            p.start.design = design;
        }
        self.refresh(false);
    }

    /// The caller has already activated and raised the destination. Only
    /// change the viewport and its auto-collapse timer, never the Workspace.
    pub fn reveal(&mut self, panel: PanelId, item: Option<usize>) {
        let Some(p) = self.workspace.panel(panel).filter(|p| !p.collapsed) else {
            return;
        };
        let mut changed = false;
        if let Some(timer) = self.away.get_mut(&panel) {
            timer.elapsed = Duration::ZERO;
            timer.revealed = true;
            changed = true;
        }
        if let Some(id) = item
            && !self.live_slot(id).is_some_and(|(frame, s, _)| {
                frame.viewport().and_then(|v| v.intersection(s.icon)) == Some(s.icon)
            })
            && let Some(first) = self
                .bindings
                .indices(p.active)
                .iter()
                .position(|&i| i == id)
        {
            self.glide = None;
            self.offsets.insert(
                p.active,
                Offset {
                    index: first,
                    ..Offset::default()
                },
            );
            changed = true;
        }
        if changed {
            self.refresh(false);
        }
    }

    /// Zero requests the next display sample, even on a subpixel tail.
    /// Otherwise sleep until the first pending fold, or indefinitely.
    pub fn frame_delay(&self) -> Option<Duration> {
        if !self.motion.is_empty() || self.edge_scroll().is_some() {
            return Some(Duration::ZERO);
        }
        self.away
            .iter()
            .filter_map(|(&id, timer)| self.workspace.panel(id).map(|p| timer.remaining(p)))
            .filter(|delay| !delay.is_zero())
            .chain(self.glide.as_ref().map(|g| g.delay()))
            .min()
    }

    pub fn animating(&self) -> bool {
        self.frame_delay().is_some()
    }

    /// Return actual projected changes, not merely the running state of a timer.
    pub fn tick(&mut self, dt: Duration) -> bool {
        if dt.is_zero() || !self.animating() {
            return false;
        }
        let mut changed = false;
        for frame in &mut self.frames {
            let Some(motion) = self.motion.get_mut(&frame.id) else {
                continue;
            };
            changed |= motion.advance(frame, dt);
            if motion.elapsed >= motion.duration {
                self.motion.remove(&frame.id);
            }
        }
        let mut expired = false;
        for (&id, timer) in &mut self.away {
            if let Some(panel) = self.workspace.panel(id)
                && !timer.expired(panel)
            {
                timer.elapsed = timer.elapsed.saturating_add(dt);
                expired |= timer.expired(panel);
            }
        }
        if self.scroll_tick(dt) || expired {
            self.refresh(false);
            return true;
        }
        if changed {
            self.feedback();
        }
        changed
    }

    fn transition(
        &mut self,
        mut old: Option<PanelFrame>,
        target: PanelFrame,
        immediate: bool,
        release: Option<Release>,
        work: Rect,
    ) -> PanelFrame {
        let id = target.id;
        // Hover can run without structural transitions and vice versa.
        // A reveal, page change or layout edit is not a hover retarget.
        let hover_ms = (target.style.hover_ms >= 0
            && release.is_none()
            && !self.dropping
            && old.as_ref().is_some_and(|f| {
                f.active == target.active
                    && f.style == target.style
                    && f.bounds == target.bounds
                    && f.content == target.content
                    && f.paint.closed == target.paint.closed
                    && f.paint.slots.is_empty()
                    && f.paint.transfer.is_none()
                    && f.slots
                        .iter()
                        .map(|s| (s.id, s.bounds))
                        .eq(target.slots.iter().map(|s| (s.id, s.bounds)))
            }))
        .then_some(target.style.hover_ms as u64);
        if immediate || !self.animate || hover_ms.unwrap_or(target.style.duration_ms as u64) == 0 {
            self.motion.remove(&id);
            return target;
        }
        let mut coast = None;
        let launch = match release {
            Some(Release::Join(to, shape)) if to == id => {
                if let Some(f) = &mut old {
                    f.paint.transfer = Some(shape);
                }
                true
            }
            Some(Release::Split(tab, pill)) if target.active == tab && old.is_none() => {
                old = Some(target.bud(pill));
                true
            }
            Some(Release::Coast(to, impulse)) if id == to => {
                coast = Some((impulse, work));
                true
            }
            _ => false,
        };
        let previous = self.motion.get(&id);
        if !launch && old.as_ref() == Some(&target) && previous.is_none_or(|m| m.coast.is_none()) {
            self.motion.remove(&id);
            return target;
        }
        if !launch && previous.is_some_and(|m| m.target == target) {
            return old.unwrap_or(target);
        }
        let m = Motion::begin(old, target, &self.bindings, previous, coast, hover_ms);
        // Two clicks can cancel before even one display sample. The live
        // viewport is back in place; don't wake up to repaint identical pixels.
        if !launch && matches!(m.pace, Pace::Fold | Pace::Peek) && m.next == m.target {
            self.motion.remove(&id);
            return m.target;
        }
        let frame = m.next.clone();
        self.motion.insert(id, m);
        frame
    }

    pub(super) fn refresh(&mut self, immediate: bool) {
        self.refresh_after(immediate, None);
    }

    pub(super) fn refresh_after(&mut self, immediate: bool, release: Option<Release>) {
        if !self.enabled {
            return;
        }
        if self.monitors.is_empty() {
            self.frames.clear();
            self.motion.clear();
            self.away.clear();
            self.hint = None;
            return;
        }
        let over = self.pointer.and_then(|p| self.hit(p)).map(|hit| hit.panel);
        let dragging = self
            .press
            .as_ref()
            .filter(|press| press.dragging)
            .map(|press| press.start.id);
        let mut previous: HashMap<_, _> = self
            .frames
            .drain(..)
            .map(|mut f| {
                f.hot = None;
                (f.id, f)
            })
            .collect();
        for i in 0..self.workspace.panels.len() {
            let panel = &self.workspace.panels[i];
            let id = panel.id;
            let monitor = self
                .monitors
                .iter()
                .find(|m| m.id == panel.placement.screen)
                .unwrap_or(&self.monitors[0]);
            let active = over == Some(id) || self.press.as_ref().is_some_and(|p| p.start.id == id);
            let auto = panel.style.auto_collapse && !active && !panel.collapsed;
            let collapsed = if auto {
                self.away.entry(id).or_default().expired(panel)
            } else {
                self.away.remove(&id);
                panel.collapsed
            };
            let mut first = self.offsets.get(&panel.active).copied().unwrap_or_default();
            let wheel_point = self
                .glide
                .as_ref()
                .filter(|g| g.tab == panel.active)
                .map(|g| g.point);
            let scrolling = wheel_point.is_some();
            let items = if panel.active_tab().browse.root.is_some()
                || self.visits.contains(&panel.active)
            {
                &[][..]
            } else {
                self.bindings.indices(panel.active)
            };
            let pointer = self
                .pointer
                .filter(|_| active && dragging.is_none() && !self.dropping && !scrolling);
            let old = previous.remove(&id);
            // On conversion a remainder in the old row height has no meaning.
            // Keep a real visible member in the first row of the new surface.
            if let Some(frame) = old
                .as_ref()
                .filter(|f| f.active == panel.active && f.style.layout != panel.style.layout)
                && let Some(slot) = frame
                    .slots
                    .iter()
                    .find(|s| frame.content.contains(center(s.icon)))
            {
                first = Offset {
                    index: slot.index,
                    ..Offset::default()
                };
            }
            let mut target = if let Some(press) = self
                .press
                .as_ref()
                .filter(|p| p.dragging && p.start.id == id)
                && let Some(p) = self.pointer
                && !matches!(press.part, Part::Tab(_))
            {
                press.preview(p, panel, monitor, items, first)
            } else {
                let bounds = self.projected.get(&id).map(|p| p.bounds(collapsed));
                let widths = self
                    .press
                    .as_ref()
                    .filter(|press| press.start.id == id && press.start.active == panel.active)
                    .and_then(|press| press.widths(self.pointer?))
                    .unwrap_or(panel.active_tab().widths);
                geometry::project(
                    panel, monitor, items, first, pointer, collapsed, bounds, widths,
                )
            };
            if let Some(&offset) = self.pans.get(&target.active)
                && let Some(table) = target.details()
            {
                target.pan = offset.min(table.limit);
                if self.column_drag().is_some_and(|(panel, _)| panel == id) {
                    target.pan = offset;
                } else {
                    self.pans.insert(target.active, target.pan);
                }
            }
            target.design = self.design();
            target.paint.scrolling = scrolling;
            target.track.wheel_point = wheel_point;
            if target.style.layout == Layout::Dock
                && let Some(point) = pointer
                && (target.content.contains(point)
                    || old.as_ref().is_some_and(|frame| {
                        frame.bounds == target.bounds
                            && frame
                                .slots
                                .iter()
                                .any(|s| frame.lifted(s) && s.icon.contains(point))
                    }))
            {
                target.magnify(point, monitor.work);
            }
            if self.dropping
                && over == Some(id)
                && let Some(p) = self.pointer
            {
                target.make_space(p);
            }
            if target.design.panel_motion().magnetic
                && target.style.layout == Layout::Dock
                && let Some(point) = pointer
                && target.content.contains(point)
            {
                target.paint.lens = target.lens(point).map(|r| (r, 255));
            }
            if target.design.panel_motion().preview
                && panel.collapsed
                && over == Some(id)
                && dragging.is_none()
                && old
                    .as_ref()
                    .is_some_and(|f| f.collapsed && f.paint.closed == 255)
            {
                target.peek(monitor, panel, items, first.index);
            }
            if dragging != Some(id)
                && !target.collapsed
                && !self.visits.contains(&target.active)
                && panel.active_tab().browse.root.is_none()
            {
                self.offsets
                    .insert(target.active, target.track.offset(target.track.position));
            }
            let tracking = old
                .as_ref()
                .is_some_and(|f| f.pan != target.pan || f.widths != target.widths)
                || scrolling
                || old.as_ref().is_some_and(|f| {
                    (f.paint.scrolling || self.dropping)
                        && f.active == target.active
                        && f.style == target.style
                        && f.bounds == target.bounds
                        && f.track.position != target.track.position
                });
            let next = self.transition(
                old,
                target,
                immediate || tracking || dragging == Some(id),
                release,
                monitor.work,
            );
            self.frames.push(next);
        }
        for id in previous.keys() {
            self.motion.remove(id);
            self.away.remove(id);
        }
        if let Some(id) = dragging
            && let Some(i) = self.frames.iter().position(|f| f.id == id)
        {
            self.frames[i..].rotate_left(1);
        }
        self.feedback();
    }
}

#[test]
fn frame_delay_tracks_motion_shortest_fold_and_reveal_grace() {
    let monitor = Monitor {
        id: "main".into(),
        work: rect(0, 0, 1440, 900),
        dpi: 96,
    };
    let mut ws = Workspace::default();
    let mut add = |x, delay_ms| {
        let at = Placement {
            screen: monitor.id.clone(),
            x,
            y: 80,
            width: 300,
            height: 240,
        };
        let id = ws.create(Layout::Grid, "页", at).unwrap();
        let style = &mut ws.panel_mut(id).unwrap().style;
        style.auto_collapse = true;
        style.delay_ms = delay_ms;
        id
    };
    add(10, 5000);
    add(330, 200);
    let instant = add(650, 0);
    let mut board = Board::new(ws, &[], &[monitor], true);
    let ms = Duration::from_millis;
    assert_eq!(board.frame_delay(), Some(ms(200)));
    assert!(!board.tick(ms(199)));
    assert_eq!(board.frame_delay(), Some(ms(1)));
    assert!(board.tick(ms(1)));
    assert_eq!(board.frame_delay(), Some(Duration::ZERO));
    board.set_motion(false);
    assert_eq!(board.frame_delay(), Some(ms(4800)));
    board.reveal(instant, None);
    let grace = ms(Style::new(Layout::Grid).delay_ms as u64);
    assert_eq!(board.frame_delay(), Some(grace));
    assert!(board.tick(grace));
    assert_eq!(board.frame_delay(), Some(ms(4800) - grace));
    assert!(board.tick(ms(4800) - grace));
    assert_eq!(board.frame_delay(), None);
}

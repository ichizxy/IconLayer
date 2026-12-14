//! Interruptible transitions. Elapsed wall time chooses the sample; there
//! is no frame-count or global animation loop. Only changing panels tween.
use super::*;
use geometry::{center, h, rect, shift, w};

#[derive(Clone)]
pub(super) struct Motion {
    start: PanelFrame,
    target: PanelFrame,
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

fn sample(start: &PanelFrame, target: &PanelFrame, t: f64) -> PanelFrame {
    let blend = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
    let mix = |a: Rect, b: Rect| Rect {
        left: blend(a.left, b.left),
        top: blend(a.top, b.top),
        right: blend(a.right, b.right),
        bottom: blend(a.bottom, b.bottom),
    };
    let opt = |a: Option<Rect>, b: Option<Rect>| {
        b.map(|r| {
            mix(
                a.unwrap_or_else(|| rebase(r, target.bounds, start.bounds)),
                r,
            )
        })
    };
    let mut frame = target.clone();
    frame.bounds = mix(start.bounds, target.bounds);
    frame.radius = blend(start.radius, target.radius);
    frame.grip = mix(start.grip, target.grip);
    frame.content = mix(start.content, target.content);
    frame.title = opt(start.title, target.title);
    frame.fold = opt(start.fold, target.fold);
    frame.more = opt(start.more, target.more);
    frame.scroll = opt(start.scroll, target.scroll);
    frame.indicator = opt(start.indicator, target.indicator);
    frame.heat = blend(start.heat.into(), target.heat.into()) as u8;
    for tab in &mut frame.tabs {
        if let Some(old) = start.tabs.iter().find(|s| s.id == tab.id) {
            tab.bounds = mix(old.bounds, tab.bounds);
        } else {
            tab.bounds = mix(rebase(tab.bounds, target.grip, start.grip), tab.bounds);
        }
    }

    // Only the destination page is actionable. Existing icons slide to
    // their new positions; newly exposed ones rise and fade into their row.
    let same_order = start
        .slots
        .iter()
        .map(|s| s.id)
        .eq(target.slots.iter().map(|s| s.id));
    let old: HashMap<_, _> = if same_order {
        HashMap::new()
    } else {
        start.slots.iter().map(|s| (s.id, s)).collect()
    };
    for (i, slot) in frame.slots.iter_mut().enumerate() {
        let previous = if same_order {
            start.slots.get(i)
        } else {
            old.get(&slot.id).copied()
        };
        if let Some(a) = previous {
            slot.bounds = mix(a.bounds, slot.bounds);
            slot.icon = mix(a.icon, slot.icon);
            slot.label = opt(a.label, slot.label);
            slot.alpha = blend(a.alpha.into(), 255) as u8;
        } else {
            let dy = geometry::px(slot.dpi, 10).min(target.content.bottom - slot.bounds.bottom);
            let enter = |r| mix(rebase(shift(r, 0, dy), target.content, start.content), r);
            slot.bounds = enter(slot.bounds);
            slot.icon = enter(slot.icon);
            slot.label = slot.label.map(enter);
            slot.alpha = blend(0, 255) as u8;
        }
        let size = w(slot.icon).min(h(slot.icon)).max(1);
        let c = center(slot.icon);
        slot.icon = rect(c.x - size / 2, c.y - size / 2, size, size);
    }
    frame
}

impl Motion {
    fn begin(start: Option<PanelFrame>, target: PanelFrame) -> Self {
        let start = start.unwrap_or_else(|| {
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
        let duration = Duration::from_millis(
            (target.style.duration_ms as u64 / if hover { 2 } else { 1 }).max(1),
        );
        Self {
            start,
            target,
            elapsed: Duration::ZERO,
            duration,
        }
    }

    fn advance(&mut self, frame: &mut PanelFrame, dt: Duration) -> bool {
        self.elapsed = self.elapsed.saturating_add(dt);
        if self.elapsed >= self.duration {
            frame.clone_from(&self.target);
            return false;
        }
        let t = self.elapsed.as_secs_f64() / self.duration.as_secs_f64();
        *frame = sample(&self.start, &self.target, 1. - (1. - t).powi(3));
        true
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
    /// The caller has already activated and raised the destination. Only
    /// change the viewport and its auto-collapse timer, never the Workspace.
    pub(crate) fn reveal(&mut self, panel: PanelId, item: Option<usize>) {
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
            && self.slot(id).is_none()
            && let Some(first) = self
                .bindings
                .indices(p.active)
                .iter()
                .position(|&i| i == id)
        {
            self.offsets.insert(p.active, first);
            changed = true;
        }
        if changed {
            self.refresh(false);
        }
    }

    /// Zero requests the next display sample, even on a subpixel tail.
    /// Otherwise sleep until the first pending fold, or indefinitely.
    pub(crate) fn frame_delay(&self) -> Option<Duration> {
        if !self.motion.is_empty() {
            return Some(Duration::ZERO);
        }
        self.away
            .iter()
            .filter_map(|(&id, timer)| self.workspace.panel(id).map(|p| timer.remaining(p)))
            .filter(|delay| !delay.is_zero())
            .min()
    }

    pub(crate) fn animating(&self) -> bool {
        self.frame_delay().is_some()
    }

    /// Return actual projected changes, not merely the running state of a timer.
    pub(crate) fn tick(&mut self, dt: Duration) -> bool {
        if dt.is_zero() || !self.animating() {
            return false;
        }
        let mut changed = false;
        for frame in &mut self.frames {
            let Some(motion) = self.motion.get_mut(&frame.id) else {
                continue;
            };
            let before = frame.clone();
            if !motion.advance(frame, dt) {
                self.motion.remove(&frame.id);
            }
            frame.hot = before.hot;
            changed |= *frame != before;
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
        if expired {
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
        old: Option<PanelFrame>,
        target: PanelFrame,
        immediate: bool,
    ) -> PanelFrame {
        let id = target.id;
        if immediate
            || !self.animate
            || target.style.duration_ms == 0
            || old.as_ref() == Some(&target)
        {
            self.motion.remove(&id);
            return target;
        }
        if self.motion.get(&id).is_some_and(|m| m.target == target)
            && let Some(current) = old.as_ref()
        {
            return current.clone();
        }
        let mut m = Motion::begin(old, target);
        let mut frame = m.start.clone();
        m.advance(&mut frame, Duration::ZERO);
        self.motion.insert(id, m);
        frame
    }

    pub(super) fn refresh(&mut self, immediate: bool) {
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
            let first = *self.offsets.get(&panel.active).unwrap_or(&0);
            let items = self.bindings.indices(panel.active);
            let pointer = self
                .pointer
                .filter(|_| active && dragging.is_none() && !self.dropping);
            let old = previous.remove(&id);
            let target = if let Some(press) = self
                .press
                .as_ref()
                .filter(|p| p.dragging && p.start.id == id)
                && let Some(p) = self.pointer
                && !matches!(press.part, Part::Tab(_))
            {
                press.preview(p, panel, monitor, items, first)
            } else {
                geometry::project(panel, monitor, items, first, pointer, collapsed, None)
            };
            if dragging != Some(id)
                && let Some(slot) = target.slots.first()
            {
                self.offsets.insert(target.active, slot.index);
            }
            let next = self.transition(old, target, immediate || dragging == Some(id));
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

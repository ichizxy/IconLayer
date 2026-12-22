//! A display change is repaint authority only. Both processes must still
//! recognize the exact cutover and independently bound any loss of coverage.
use super::*;
use crate::screens::Layout;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
mod connection;

// Guard ticks every 200 ms, owner observes every 250 ms. A burst of DPI,
// work area and resolution changes must not keep moving the deadline.
const GRACE: Duration = Duration::from_millis(800);
// RDP, docking and resume can change driver, DPI and Shell bounds in separate
// waves. This is a ceiling for loss of coverage, not a startup delay.
const HANDOFF: Duration = Duration::from_secs(5);
const SETTLE: Duration = Duration::from_millis(250);
// Allow two owner samples for a briefly missing interface. Leave time for
// the final reflow and upload even when the device never exposes a path.
const ID_RETRY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Budget {
    // Evidence grants time; loss by itself never does. Keep the lifetime
    // of this particular loss separate from evidence for a previous one.
    changed_at: Cell<Option<Instant>>,
    pending_since: Cell<Option<Instant>>,
    handoff: Cell<Option<Instant>>,
    connection: Option<connection::Watch>,
    asleep_ms: Cell<Option<u64>>,
}

impl Budget {
    pub(super) fn new(scope: Scope) -> Self {
        Self {
            connection: (scope == Scope::Desktop).then(connection::Watch::new),
            asleep_ms: Cell::new(
                (scope == Scope::Desktop)
                    .then(connection::asleep_ms)
                    .flatten(),
            ),
            ..Self::default()
        }
    }

    fn switching(&self, now: Instant) -> bool {
        self.handoff
            .get()
            .is_some_and(|start| now.duration_since(start) < HANDOFF)
    }

    pub(super) fn handoff(&self, now: Instant) {
        // An edge may arrive *after* geometry starts changing. Upgrade
        // the original budget, never renew it during uninterrupted loss.
        self.handoff
            .set(Some(self.pending_since.get().unwrap_or(now)));
    }

    fn waiting_for_id(&self, now: Instant) -> bool {
        self.pending_since
            .get()
            .is_some_and(|start| now.duration_since(start) < ID_RETRY)
    }

    fn retryable(&self, now: Instant) -> bool {
        self.changed_at
            .get()
            .is_some_and(|start| now.duration_since(start) < GRACE)
            || self.switching(now)
    }

    pub(super) fn observe_sleep(&self, now: Instant, asleep_ms: u64) {
        if let Some(previous) = self.asleep_ms.replace(Some(asleep_ms))
            && asleep_ms.saturating_sub(previous) >= 500
        {
            // The machine may have slept mid-transition. Do not charge
            // time spent suspended against the post-wake frame.
            if self.pending_since.get().is_some() {
                self.pending_since.set(Some(now));
            }
            self.handoff.set(Some(now));
        }
    }

    fn sample_connection(&self, now: Instant, waiting: bool) {
        if let Some(watch) = &self.connection {
            if let Some(ms) = connection::asleep_ms() {
                self.observe_sleep(now, ms);
            }
            if watch.changed(waiting && !self.switching(now)) {
                self.handoff(now);
            }
        }
    }

    pub(super) fn allows(
        &self,
        now: Instant,
        previous: Option<&Layout>,
        next: Option<&Layout>,
        waiting: bool,
    ) -> bool {
        let changed = next.is_none() || previous != next;
        if changed
            && let Some((a, b)) = previous.zip(next)
            && topology_changed(a, b)
        {
            self.handoff(now);
        }
        self.sample_connection(now, waiting);
        // Keep the timestamp after confirmation: Explorer may resize a
        // little later. Only a new change after confirmation starts afresh.
        let pending = self.pending_since.get();
        if changed && pending.is_none() {
            self.changed_at.set(Some(now));
        }
        if waiting && !self.retryable(now) {
            return false;
        }
        self.pending_since
            .set(waiting.then_some(pending.unwrap_or(now)));
        true
    }
}

// A single panel changing resolution or losing its interface path is
// still an ordinary change. The guard compares GDI names, the owner uses
// durable paths; neither may treat a missing path as a replacement.
fn topology_changed(a: &Layout, b: &Layout) -> bool {
    let (old, new) = (&a.monitors, &b.monitors);
    if old.len() != new.len() {
        return true;
    }
    let Some((primary, next)) = old.first().zip(new.first()) else {
        return false;
    };
    if primary.id != next.id
        && primary.id.starts_with("transient:") == next.id.starts_with("transient:")
    {
        return true;
    }
    // Compare which side of the primary each secondary occupies, not
    // enumeration order, taskbar offsets or absolute pixel dimensions.
    old.iter().skip(1).any(|panel| {
        let Some(after) = new.iter().find(|m| m.id == panel.id) else {
            let transient = panel.id.starts_with("transient:");
            return old
                .iter()
                .chain(new)
                .all(|m| m.id.starts_with("transient:") == transient);
        };
        let side = |r: crate::model::Rect, p: crate::model::Rect| {
            (
                r.right <= p.left,
                r.left >= p.right,
                r.bottom <= p.top,
                r.top >= p.bottom,
            )
        };
        side(panel.work, primary.work) != side(after.work, next.work)
    })
}

// A lost interface name is not proof that the monitor was replaced.
// Projecting free native positions on a temporary ID can make a perfectly
// usable desktop appear over capacity. Never guess an old ID for a new one.
fn lost_interface(current: &Layout, next: &Layout) -> bool {
    let contains = |layout: &Layout, id: &str| layout.monitors.iter().any(|m| m.id == id);
    next.monitors
        .iter()
        .any(|m| m.id.starts_with("transient:") && !contains(current, &m.id))
        && current
            .monitors
            .iter()
            .any(|m| !m.id.starts_with("transient:") && !contains(next, &m.id))
}

impl Binding {
    pub(super) fn present(self) -> bool {
        !matches!(self.host.scope, Scope::Probe(_))
            && self.host.usable_with(Some(self.layer))
            && self.armed()
            && !visible(self.host.native)
            && self.managed_layer()
            && unsafe {
                GetParent(self.layer).ok() == Some(self.host.view)
                    && IsWindowVisible(self.layer).as_bool()
            }
    }

    pub(super) fn aligned(self, layout: &Layout) -> bool {
        let mut actual = RECT::default();
        let r = layout.bounds;
        unsafe { GetWindowRect(self.layer, &mut actual) }.is_ok()
            && (actual.left, actual.top, actual.right, actual.bottom)
                == (r.left, r.top, r.right, r.bottom)
    }
}

#[derive(Default)]
pub(super) struct Transition {
    pub(super) budget: Budget,
    candidate: RefCell<Option<(Layout, Instant)>>,
}

pub(crate) enum Frame {
    Current,
    Wait,
    Submit(Layout),
}

impl Transition {
    pub(super) fn new(scope: Scope) -> Self {
        Self {
            budget: Budget::new(scope),
            ..Self::default()
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.budget.pending_since.get().is_some()
    }

    pub(super) fn observe(
        &self,
        binding: Binding,
        current: &Layout,
        display: Option<Layout>,
        submitted: bool,
        now: Instant,
    ) -> AppResult<Frame> {
        if !binding.present() {
            return Err("已请求恢复，或宿主/恢复进程发生变化".into());
        }
        let changed = display.as_ref() != Some(current);
        let covered = binding.intact() && binding.aligned(current);
        let waiting = changed || !covered || self.pending() && !submitted;
        if !self
            .budget
            .allows(now, Some(current), display.as_ref(), waiting)
        {
            return Err("未能在屏幕切换后确认图标层覆盖工作区".into());
        }
        if !waiting {
            self.candidate.take();
            return Ok(Frame::Current);
        }
        // During a handoff a valid-looking sample can be a temporary
        // resolution. Do not reflow or switch profiles on the first read.
        // Two synchronous broadcasts do not count as two service ticks.
        if self.budget.switching(now) {
            let mut candidate = self.candidate.borrow_mut();
            let Some(next) = &display else {
                *candidate = None;
                return Ok(Frame::Wait);
            };
            match &*candidate {
                Some((layout, since))
                    if layout == next && self.budget.handoff.get() <= Some(*since) =>
                {
                    if now.duration_since(*since) < SETTLE {
                        return Ok(Frame::Wait);
                    }
                }
                _ => {
                    *candidate = Some((next.clone(), now));
                    return Ok(Frame::Wait);
                }
            }
        }
        if self.budget.waiting_for_id(now)
            && display
                .as_ref()
                .is_some_and(|next| lost_interface(current, next))
        {
            return Ok(Frame::Wait);
        }
        // Never loop synchronously if the display changed again during
        // upload. The next observation must retry even for the same layout.
        Ok(match display {
            Some(layout) if !submitted && binding.host.available() => Frame::Submit(layout),
            _ => Frame::Wait,
        })
    }
}

impl Session {
    // Only a failed bitmap submission in a known transition can retry.
    // Reflow (including genuine capacity exhaustion) never enters here.
    pub(crate) fn can_retry_upload(&self) -> bool {
        if !self.display.pending() || self.stopping() || !self.binding.present() {
            return false;
        }
        let now = Instant::now();
        self.display.budget.sample_connection(now, true);
        self.display.budget.retryable(now)
    }

    pub(crate) fn display_frame(&self, current: &Layout, submitted: bool) -> AppResult<Frame> {
        if self.stopping() || !self.signals.settled.set() {
            // The caller always follows Current with exit_requested().
            return Ok(Frame::Current);
        }
        self.display.observe(
            self.binding,
            current,
            Layout::physical().ok(),
            submitted,
            Instant::now(),
        )
    }
}

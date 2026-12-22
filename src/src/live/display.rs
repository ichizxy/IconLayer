//! A display change is repaint authority only. Both processes must still
//! recognize the exact cutover and independently bound any loss of coverage.
use super::*;
use crate::screens::Layout;
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

// Guard ticks every 200 ms, owner observes every 250 ms. A burst of DPI,
// work area and resolution changes must not keep moving the deadline.
const GRACE: Duration = Duration::from_millis(800);
// Allow two owner samples for a briefly missing interface. Leave time for
// the final reflow and upload even when the device never exposes a path.
const ID_RETRY: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Budget {
    since: Cell<Option<Instant>>,
    unconfirmed: Cell<bool>,
}

impl Budget {
    fn within(&self, now: Instant, duration: Duration) -> bool {
        self.since
            .get()
            .is_some_and(|start| now.duration_since(start) < duration)
    }

    pub(super) fn allows(&self, now: Instant, changed: bool, waiting: bool) -> bool {
        // Keep the timestamp after confirmation: Explorer may resize a
        // little later. Only a new change after confirmation starts afresh.
        if changed && !self.unconfirmed.get() {
            self.since.set(Some(now));
        }
        if waiting && !self.within(now, GRACE) {
            return false;
        }
        self.unconfirmed.set(waiting);
        true
    }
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
    budget: Budget,
    pending: Cell<bool>,
}

pub(crate) enum Frame {
    Current,
    Wait,
    Submit(Layout),
}

impl Transition {
    pub(super) fn pending(&self) -> bool {
        self.pending.get()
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
        if !self.budget.allows(now, changed, waiting) {
            return Err("未能在屏幕切换后确认图标层覆盖工作区".into());
        }
        if !waiting {
            self.pending.set(false);
            return Ok(Frame::Current);
        }
        self.pending.set(true);
        if self.budget.within(now, ID_RETRY)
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
        self.display.pending()
            && !self.stopping()
            && self.binding.present()
            && self.display.budget.within(Instant::now(), GRACE)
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

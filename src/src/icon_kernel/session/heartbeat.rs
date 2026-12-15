//! Service admission on the host's slow timer, including nested modal loops.
use super::{Activity, Duration, Quiet};

const OBSERVATION_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Interactive,
    ObserveOnly,
    ObserveAndImages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Observe,
    ReviewImages,
    RetryFrames,
    FinishPending,
    Clipboard,
    PollSources,
}

impl Activity {
    /// Notifications can arrive from inside the clipboard callback itself.
    pub fn clipboard_changed(&self) {
        self.clipboard_dirty.set(true);
    }

    /// `now` is monotonic time since this session started. Dispatch in place:
    /// each callback may pump messages, close the session or post more work.
    pub fn heartbeat<E>(
        &self,
        scope: Scope,
        now: Duration,
        mut run: impl FnMut(Service) -> Result<(), E>,
    ) -> Result<(), E> {
        if scope == Scope::Interactive && self.displaying() {
            return Ok(());
        }
        if !self.closed() && now.saturating_sub(self.last_observation.get()) >= OBSERVATION_INTERVAL
        {
            self.last_observation.set(now);
            run(Service::Observe)?;
        }
        match scope {
            Scope::ObserveOnly => return Ok(()),
            Scope::ObserveAndImages if self.closed() => return Ok(()),
            Scope::ObserveAndImages => return run(Service::ReviewImages),
            Scope::Interactive => {}
        }

        run(Service::RetryFrames)?;
        if self.ready() {
            run(Service::FinishPending)?;
        }
        if self.clipboard_dirty.get() {
            self.quiet(Quiet::Clipboard, || {
                self.clipboard_dirty.set(false);
                run(Service::Clipboard)
            })
            .transpose()?;
        }
        // Keep draining notifications and completions even in modal loops.
        // Starting a scan still requires separate operation admission.
        run(Service::PollSources)
    }
}

#[cfg(test)]
mod tests;

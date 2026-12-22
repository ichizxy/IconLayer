//! Service admission on the host's slow timer, including nested modal loops.
use super::{Activity, Duration, Quiet};
use core::num::NonZeroU32;

/// The timer and the observation throttle belong to the same session.
/// Hosts supply elapsed time, never a count of delivered timer messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    pub period_ms: NonZeroU32,
    pub observation_ms: NonZeroU32,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            period_ms: NonZeroU32::new(60).unwrap(),
            observation_ms: NonZeroU32::new(250).unwrap(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Interactive,
    ObserveOnly,
    ObserveAndImages,
}

enum Admission {
    Observation,
    Open,
    Drain,
    Idle,
    DirtyClipboard,
}

// One ordered declaration supplies both the portable callback API and
// the strongly typed host adapter. No second dispatch table in the host.
macro_rules! services {
    ($($name:ident => $port:ident, $rule:ident, [$($scope:ident),+];)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Service { $($name,)+ }

        pub trait Ports {
            type Error;
            $(fn $port(&self) -> Result<(), Self::Error>;)+
        }

        impl Service {
            pub fn dispatch<H: Ports>(self, host: &H) -> Result<(), H::Error> {
                match self { $(Self::$name => host.$port(),)+ }
            }
        }

        const SCHEDULE: &[(Service, Admission, &[Scope])] = &[
            $((Service::$name, Admission::$rule, &[$(Scope::$scope),+]),)+
        ];
    };
}

services! {
    Observe       => observe,        Observation,    [Interactive, ObserveOnly, ObserveAndImages];
    ReviewImages  => review_images,  Open,           [ObserveAndImages];
    RetryFrames   => retry_frames,   Drain,          [Interactive];
    FinishPending => finish_pending, Idle,           [Interactive];
    Clipboard     => clipboard,      DirtyClipboard, [Interactive];
    PollSources   => poll_sources,   Drain,          [Interactive];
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
        run: impl FnMut(Service) -> Result<(), E>,
    ) -> Result<(), E> {
        self.heartbeat_with(Policy::default(), scope, now, run)
    }

    pub fn heartbeat_with<E>(
        &self,
        policy: Policy,
        scope: Scope,
        now: Duration,
        mut run: impl FnMut(Service) -> Result<(), E>,
    ) -> Result<(), E> {
        if scope == Scope::Interactive && self.displaying() {
            return Ok(());
        }
        for (service, rule, scopes) in SCHEDULE {
            if !self.accepts_heartbeat() {
                break;
            }
            if !scopes.contains(&scope) {
                continue;
            }
            // A geometry retry spans multiple timer ticks. Only the
            // observer may confirm it; retain queued work for the new
            // frame. Closing still owns its usual completion drains.
            if self.display_pending() && !self.closed() && !matches!(rule, Admission::Observation) {
                continue;
            }
            match rule {
                Admission::Observation => {
                    let interval = Duration::from_millis(policy.observation_ms.get().into());
                    if self.closed() || now.saturating_sub(self.last_observation.get()) < interval {
                        continue;
                    }
                    self.last_observation.set(now);
                }
                Admission::Open if self.closed() => continue,
                Admission::Idle if !self.ready() => continue,
                Admission::DirtyClipboard => {
                    if self.clipboard_dirty.get() {
                        self.quiet(Quiet::Clipboard, || {
                            self.clipboard_dirty.set(false);
                            run(*service)
                        })
                        .transpose()?;
                    }
                    continue;
                }
                // Keep draining notifications and completions even in modal
                // loops. Starting a scan still requires operation admission.
                Admission::Drain | Admission::Open | Admission::Idle => {}
            }
            run(*service)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

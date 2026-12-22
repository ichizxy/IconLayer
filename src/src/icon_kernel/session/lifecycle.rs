//! Window-owned services. A presentation pause does not revoke operations,
//! the observer or background drains. Destruction, unlike closing, stops
//! even drains and may run synchronously inside any host callback.
use super::{Activity, Cell};

#[cfg(test)]
mod tests;

pub trait Host {
    type Error;
    /// Publish registrations only while still open. Destroy also runs
    /// after a partial or failed initialization.
    fn initialize(&self) -> Result<(), Self::Error>;
    fn pause(&self);
    fn resume(&self);
    fn destroy(&self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pause {
    Hidden,
    /// Cleared by confirmation of the new frame, not by a show message.
    Display,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    New,
    Starting,
    // Standalone Activity users already own their resources.
    #[default]
    Running,
    // The operation gate can close before its host is notified. Only
    // sessions that reached Running may dispatch work during shutdown.
    Closing {
        committed: bool,
    },
    Draining {
        committed: bool,
    },
    Destroyed,
}

#[derive(Clone, Copy, Debug, Default)]
struct Pauses {
    hidden: bool,
    display: bool,
}

impl Pauses {
    fn any(self) -> bool {
        self.hidden || self.display
    }
}

#[derive(Debug, Default)]
pub(super) struct Services {
    stage: Cell<Stage>,
    pauses: Cell<Pauses>,
}

impl Activity {
    /// For hosts which must bind a stable window address before acquiring
    /// timers or listeners. No heartbeat until initialization commits.
    pub fn uninitialized() -> Self {
        let activity = Self::default();
        activity.services.stage.set(Stage::New);
        activity
    }

    /// True only for the caller that committed initialization. Never
    /// re-open a closed host, even if it closed during acquisition.
    pub fn initialize<H: Host>(&self, host: &H) -> Result<bool, H::Error> {
        let stage = &self.services.stage;
        if stage.get() != Stage::New {
            return Ok(false);
        }
        stage.set(Stage::Starting);
        if let Err(error) = host.initialize() {
            self.destroy(host);
            return Err(error);
        }
        if stage.get() != Stage::Starting {
            self.destroy(host);
            return Ok(false);
        }
        stage.set(Stage::Running);
        Ok(true)
    }

    pub fn pause(&self, host: &impl Host, reason: Pause) {
        self.set_pause(host, reason, true);
    }

    pub fn display_pending(&self) -> bool {
        self.services.pauses.get().display
    }

    pub fn resume(&self, host: &impl Host, reason: Pause) {
        self.set_pause(host, reason, false);
    }

    fn set_pause(&self, host: &impl Host, reason: Pause, paused: bool) {
        if !matches!(self.services.stage.get(), Stage::Running | Stage::Starting) {
            return;
        }
        let mut next = self.services.pauses.get();
        match reason {
            Pause::Hidden => next.hidden = paused,
            Pause::Display => next.display = paused,
        }
        // Commit before calling out. A nested close or hide always wins.
        let previous = self.services.pauses.replace(next);
        match (previous.any(), next.any()) {
            (false, true) => host.pause(),
            (true, false) => host.resume(),
            _ => {}
        }
    }

    pub fn closed(&self) -> bool {
        matches!(
            self.services.stage.get(),
            Stage::Closing { .. } | Stage::Draining { .. } | Stage::Destroyed
        )
    }

    /// Close a standalone gate. Managed hosts use drain to stop presentation too.
    pub fn close(&self) {
        if !self.closed() {
            self.services.stage.set(Stage::Closing {
                committed: self.accepts_heartbeat(),
            });
        }
    }

    pub fn drain(&self, host: &impl Host) {
        if !matches!(
            self.services.stage.get(),
            Stage::Draining { .. } | Stage::Destroyed
        ) {
            self.services.stage.set(Stage::Draining {
                committed: self.accepts_heartbeat(),
            });
            if !self.services.pauses.get().any() {
                host.pause();
            }
        }
    }

    pub fn destroy(&self, host: &impl Host) {
        self.drain(host);
        if self.services.stage.replace(Stage::Destroyed) != Stage::Destroyed {
            host.destroy();
        }
    }

    pub(super) fn accepts_heartbeat(&self) -> bool {
        matches!(
            self.services.stage.get(),
            Stage::Running
                | Stage::Closing { committed: true }
                | Stage::Draining { committed: true }
        )
    }
}

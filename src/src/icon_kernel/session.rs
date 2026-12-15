//! Single-threaded operation gate. Host callbacks may synchronously re-enter
//! the same gate, including while reporting a failed operation.
use crate::command::Action;
use core::{cell::Cell, time::Duration};

pub mod heartbeat;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Drag,
    Menu,
    Shelf,
    Settings,
    Open,
    File,
    Rescan,
}

impl Mode {
    /// Only for fresh commands. A popup or drag keeps its originating mode
    /// through dispatch, even when it invokes the very same action.
    pub fn direct(action: Action) -> Self {
        match action {
            Action::Open => Self::Open,
            Action::Refresh => Self::Rescan,
            Action::Settings | Action::CustomizeIcon => Self::Settings,
            Action::Shelf(_) => Self::Shelf,
            Action::Properties
            | Action::CancelCut
            | Action::ByName
            | Action::ByType
            | Action::Layout(_)
            | Action::New(_)
            | Action::File(_) => Self::File,
        }
    }
}

/// These scopes own neither an error slot nor any follow-up work.
#[derive(Clone, Copy)]
pub enum Quiet {
    Access,
    Panel,
    Clipboard,
    Editor,
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    None,
    Redraw,
    ScheduleAndRedraw,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Busy(Mode),
    Editor,
    Display,
}

#[derive(Debug, Default)]
pub struct Activity {
    phase: Cell<Phase>,
    last_observation: Cell<Duration>,
    clipboard_dirty: Cell<bool>,
    // Closing is irreversible, but cancellation still needs the active
    // phase (e.g. to dismiss a popup) until the current callback returns.
    closed: Cell<bool>,
}

impl Activity {
    pub fn close(&self) {
        self.closed.set(true);
    }

    pub fn closed(&self) -> bool {
        self.closed.get()
    }

    pub fn ready(&self) -> bool {
        !self.closed() && self.phase.get() == Phase::Idle
    }

    pub fn running(&self, mode: Mode) -> bool {
        match self.phase.get() {
            Phase::Busy(current) => current == mode,
            Phase::Editor => mode == Mode::Settings,
            Phase::Idle | Phase::Display => false,
        }
    }

    pub fn displaying(&self) -> bool {
        self.phase.get() == Phase::Display
    }

    pub fn tracks_popup(&self) -> bool {
        self.running(Mode::Menu) || self.running(Mode::Drag)
    }

    pub fn cancel_on_screen_change(&self) -> bool {
        self.running(Mode::Menu) || self.running(Mode::Settings) || self.running(Mode::Shelf)
    }

    pub fn allows_shelf_motion(&self) -> bool {
        !self.closed()
            && !matches!(
                self.phase.get(),
                Phase::Display | Phase::Busy(Mode::Menu | Mode::Open | Mode::File)
            )
    }

    /// Report inside the gate; apply the returned work only after it has
    /// reopened. A warning itself may cause the host to close.
    pub fn perform<E>(
        &self,
        mode: Mode,
        run: impl FnOnce() -> Result<(), E>,
        report: impl FnOnce(E, bool),
    ) -> Finish {
        if !self.ready() {
            return Finish::None;
        }
        self.scoped(Phase::Busy(mode), || {
            if let Err(error) = run() {
                report(error, mode != Mode::Rescan && !self.closed());
            }
        });
        if self.closed() {
            return Finish::None;
        }
        match mode {
            Mode::Menu | Mode::Drag | Mode::Open => Finish::ScheduleAndRedraw,
            Mode::File | Mode::Shelf | Mode::Settings => Finish::Redraw,
            // The reader invalidates only on a committed change.
            Mode::Rescan => Finish::None,
        }
    }

    /// Focus, panel automation and clipboard callbacks require idle. An
    /// editor may cover its initiating command. A display change can even
    /// interrupt the editor; no second operation may enter during submission.
    pub fn quiet<T>(&self, scope: Quiet, run: impl FnOnce() -> T) -> Option<T> {
        if self.closed() {
            return None;
        }
        let phase = match (self.phase.get(), scope) {
            (Phase::Idle, Quiet::Access) => Phase::Busy(Mode::Open),
            (Phase::Idle, Quiet::Panel) => Phase::Busy(Mode::Shelf),
            (Phase::Idle, Quiet::Clipboard) => Phase::Busy(Mode::File),
            (Phase::Idle | Phase::Busy(_), Quiet::Editor) => Phase::Editor,
            (Phase::Idle | Phase::Busy(_) | Phase::Editor, Quiet::Display) => Phase::Display,
            _ => return None,
        };
        Some(self.scoped(phase, run))
    }

    fn scoped<T>(&self, phase: Phase, run: impl FnOnce() -> T) -> T {
        // Keep the guard private so nested scopes always unwind in order.
        struct Restore<'a>(&'a Cell<Phase>, Phase);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(&self.phase, self.phase.replace(phase));
        run()
    }
}

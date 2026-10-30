//! Visibility transitions preserve the original icon preference and reject
//! late worker completions. Native windows and recovery processes stay outside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Visible,
    Hiding(u64),
    Hidden(bool),
    Showing {
        token: u64,
        original: bool,
    },
}
#[derive(Default)]
pub struct DesktopToggle {
    phase: Phase,
    revision: u64,
}
impl DesktopToggle {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn hidden(&self) -> bool {
        matches!(self.phase, Phase::Hidden(_) | Phase::Showing { .. })
    }
    pub fn original(&self) -> Option<bool> {
        match self.phase {
            Phase::Hidden(v) | Phase::Showing { original: v, .. } => Some(v),
            _ => None,
        }
    }
    pub fn begin_hide(&mut self) -> Option<u64> {
        if self.phase != Phase::Visible {
            return None;
        }
        self.revision = self.revision.wrapping_add(1);
        self.phase = Phase::Hiding(self.revision);
        Some(self.revision)
    }
    pub fn hide_finished(&mut self, token: u64, original: Result<bool, ()>) -> bool {
        if self.phase != Phase::Hiding(token) {
            return false;
        }
        self.phase = original.map_or(Phase::Visible, Phase::Hidden);
        true
    }
    pub fn begin_show(&mut self) -> Option<(u64, bool)> {
        let Phase::Hidden(original) = self.phase else {
            return None;
        };
        self.revision = self.revision.wrapping_add(1);
        self.phase = Phase::Showing {
            token: self.revision,
            original,
        };
        Some((self.revision, original))
    }
    pub fn show_finished(&mut self, token: u64, success: bool) -> bool {
        let Phase::Showing {
            token: current,
            original,
        } = self.phase
        else {
            return false;
        };
        if token != current {
            return false;
        }
        self.phase = if success {
            Phase::Visible
        } else {
            Phase::Hidden(original)
        };
        true
    }
    /// Cancelling a pending hide leaves its native worker responsible for its
    /// own recovery obligation, even if it completes after this state is reset.
    pub fn cancel_hide(&mut self) {
        if matches!(self.phase, Phase::Hiding(_)) {
            self.revision = self.revision.wrapping_add(1);
            self.phase = Phase::Visible;
        }
    }
}

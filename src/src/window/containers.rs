//! The HWND owns one optional logical shelf. Explorer and layout history
//! never see a shelf command. Candidates reach disk only on a real commit.
use super::*;
use crate::{
    animation::motion_enabled,
    menu::containers::{Command, History, Scope},
    model::board::{Board, Intent, Part, WheelSteps},
    shelf::{Journal, Layout as Shape, PanelId, Store, Workspace, placement},
};

mod actions;
mod input;
mod organize;
mod pulse;
pub(super) use pulse::Pulse;
#[cfg(test)]
mod tests;

pub(super) const FRAME_TIMER: usize = 0x5348;

#[derive(Clone, Copy)]
pub(super) struct Context {
    pub(super) revision: u64,
    generation: u64,
    board: u64,
    mode: menu::Mode,
}

pub(super) struct Session {
    store: Store,
    journal: Journal,
    pending: std::collections::BTreeSet<crate::model::ObjectKey>,
    wheel: WheelSteps,
}

pub(super) fn session(value: &mut Option<AppResult<Session>>) -> AppResult<&mut Session> {
    value
        .as_mut()
        .ok_or("当前桌面未启用收纳")?
        .as_mut()
        .map_err(|e| e.clone())
}

impl Session {
    pub(super) fn replace_archive(&mut self, workspace: &Workspace) -> AppResult<()> {
        self.store.save(workspace)
    }

    pub(super) fn commit_archive(
        &mut self,
        live: &Workspace,
        next: &Workspace,
        finish: impl FnOnce() -> Result<(), (String, bool)>,
    ) -> Result<(), (String, bool)> {
        // A display switch changes the live board without writing shelf.bin.
        // Compensate only a real write, using the disk base (on first run
        // preserve the previous board rather than deleting a new file).
        let prior = self.store.record();
        let undo = (!prior.is_some_and(|old| old.same_record(next)))
            .then(|| prior.unwrap_or(live).clone());
        if undo.is_some() {
            self.replace_archive(next).map_err(|e| (e, false))?;
        }
        if let Err((error, incomplete)) = finish() {
            let failed = undo.is_some_and(|old| self.replace_archive(&old).is_err());
            return Err((error, incomplete || failed));
        }
        Ok(())
    }

    pub(super) fn reset_arrivals(&mut self) {
        self.pending.clear();
    }

    pub(super) fn reset_history(&mut self) {
        self.journal = Journal::default();
        self.wheel = WheelSteps::default();
    }

    fn history(&self) -> History {
        self.journal.history()
    }

    pub(super) fn commit(&mut self, before: &Workspace, next: &Workspace) -> AppResult<()> {
        self.journal
            .commit(before, next, |ws| self.store.save(ws))
            .map(|_| ())
    }
}

impl State {
    pub(super) fn start_shelf(&mut self) {
        if !crate::session::personal() {
            return;
        }
        if let Err(e) = Store::daily().and_then(|store| {
            let initial = match store.record() {
                Some(record) => record.clone(),
                None => placement::first_run(&self.desktop, &self.layout.monitors)?,
            };
            self.install_shelf(store, initial, motion_enabled());
            Ok(())
        }) {
            // Keep the imported desktop usable. Report the storage error
            // only when the user actually asks for a shelf command.
            self.shelf = Some(Err(e));
        }
    }

    fn install_shelf(&mut self, store: Store, initial: Workspace, animate: bool) {
        self.desktop
            .install_board(initial, &self.layout.monitors, animate);
        self.shelf = Some(Ok(Session {
            store,
            journal: Journal::default(),
            pending: Default::default(),
            wheel: WheelSteps::default(),
        }));
    }

    #[cfg(test)]
    pub(crate) fn install_test_shelf(
        &mut self,
        root: &std::path::Path,
        workspace: Workspace,
        animate: bool,
    ) -> AppResult<()> {
        use windows::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
        if !crate::session::isolated()
            || self.source().layer
            || self.files.live()
            || self.shelf.is_some()
        {
            return Err("需要未启用收纳的隔离预览".into());
        }
        let mut active = 1u32;
        unsafe {
            let desktop = GetThreadDesktop(GetCurrentThreadId()).map_err(error)?;
            GetUserObjectInformationW(
                HANDLE(desktop.0),
                UOI_IO,
                Some((&raw mut active).cast()),
                size_of_val(&active) as u32,
                None,
            )
            .map_err(error)?;
        }
        if active != 0 {
            return Err("收纳检查仅允许私有非输入桌面".into());
        }
        let store = Store::isolated(root)?;
        let initial = store.record().cloned().unwrap_or(workspace);
        self.install_shelf(store, initial, animate);
        Ok(())
    }

    // A failed write must leave the gesture's original cells, selection and
    // both undo stacks intact, including a manual drag back to the desktop.
    pub(super) fn commit_shelf_drop(&mut self, p: Point) -> AppResult<()> {
        let mut next = self.desktop.clone();
        let result = next.drop_shelf(p).and_then(|()| {
            session(&mut self.shelf)?.commit(self.desktop.board.workspace(), next.board.workspace())
        });
        if result.is_ok() {
            // A manual release outside the shelf may also have made a real
            // layout move. Only that move has layout_up's history semantics.
            if next.revision() != self.desktop.revision() {
                self.files.clear_history();
            }
            self.desktop = next;
        } else {
            self.desktop.cancel();
            self.desktop.sync_board();
        }
        result
    }

    // No Desktop clone for wheel/keyboard or panel capture. In particular,
    // viewport scrolling changes the projection but not the saved workspace.
    fn board_action<T>(&mut self, action: impl FnOnce(&mut Board) -> AppResult<T>) -> AppResult<T> {
        let mut candidate = self.desktop.board.clone();
        let answer = action(&mut candidate)?;
        let before = &self.desktop.board;
        if before.revision() != candidate.revision() {
            session(&mut self.shelf)?.commit(before.workspace(), candidate.workspace())?;
        }
        self.desktop.board = candidate;
        self.desktop.sync_board();
        Ok(answer)
    }
}

impl Surface {
    pub(super) fn update_shelf_motion(&self) {
        if self.state.borrow().desktop.board.enabled()
            || self.state.borrow().canvas.grid_motion.is_some()
        {
            let enabled = motion_enabled();
            let mut state = self.state.borrow_mut();
            if !enabled {
                state.canvas.grid_motion = None;
            }
            state.desktop.board.set_motion(enabled);
            state.desktop.sync_board();
            drop(state);
            self.redraw();
        }
    }

    pub(super) fn stop_shelf(&self) {
        if self.shelf_frame.take().is_some() {
            self.shelf_pulse.stop();
            self.resume_wallpaper();
        }
    }

    fn shelf_delay(&self, state: &State) -> Option<Duration> {
        if !self.activity.allows_shelf_motion() || state.suspended || !state.desktop.view().visible
        {
            return None;
        }
        if state.canvas.grid_motion.is_some() {
            Some(Duration::ZERO)
        } else {
            state.desktop.board.frame_delay()
        }
    }

    // Charge time already spent waiting to the old fold timers, not to a
    // transition (or a second countdown) about to be started by this input.
    // Never advance visible motion or fire a deadline in the input handler.
    pub(super) fn account_shelf_wait(&self) {
        let delay = self.shelf_pulse.delay.get();
        if delay.is_zero() {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.shelf_frame.get()
            && now - last < delay
            && let Ok(mut state) = self.state.try_borrow_mut()
            && self.shelf_delay(&state) == Some(delay)
        {
            let elapsed = now - last;
            state.desktop.board.tick(elapsed);
            self.shelf_pulse.delay.set(delay - elapsed);
            self.shelf_frame.set(Some(now));
        }
    }

    pub(super) fn schedule_shelf(&self) {
        // Some legacy redraws invalidate while State is borrowed. WM_PAINT
        // will see the final model; never take out a second borrow here.
        let Ok(state) = self.state.try_borrow() else {
            return;
        };
        let Some(delay) = self.shelf_delay(&state) else {
            drop(state);
            self.stop_shelf();
            return;
        };
        drop(state);
        if self.shelf_pulse.delay.get() != delay {
            self.stop_shelf();
        }
        if self.shelf_frame.get().is_none() {
            self.shelf_frame.set(Some(Instant::now()));
        } else if !self.shelf_pulse.missed() {
            // Repainting an unchanged model must not reset its deadline.
            return;
        }
        if !self.shelf_pulse.arm(delay) {
            self.stop_shelf();
            let mut state = self.state.borrow_mut();
            state.canvas.grid_motion = None;
            state.desktop.board.set_motion(false);
            state.desktop.sync_board();
        }
    }

    pub(super) fn advance_shelf(&self) {
        let Some(last) = self.shelf_frame.get() else {
            return;
        };
        let Ok(mut state) = self.state.try_borrow_mut() else {
            // A nested pump consumed the wake, not the model's deadline.
            // A repaint before retry must see the same delay and timestamp.
            if !self.shelf_pulse.retry() {
                self.stop_shelf();
            }
            return;
        };
        if self.shelf_delay(&state).is_none() {
            drop(state);
            self.stop_shelf();
            return;
        }
        let now = Instant::now();
        self.shelf_frame.set(Some(now));
        // Grid shifts and panel animations share this HWND's one-shot pulse.
        // Even the final tick needs a redraw at the exact logical positions.
        let grid_changed = state.canvas.grid_motion.is_some();
        if let Some(motion) = &mut state.canvas.grid_motion
            && !motion.advance(now)
        {
            state.canvas.grid_motion = None;
        }
        let mut changed = state.desktop.board.tick(now - last);
        let delay = self.shelf_delay(&state);
        let armed = delay.is_some_and(|d| self.shelf_pulse.arm(d));
        if !armed && delay.is_some() {
            state.canvas.grid_motion = None;
            state.desktop.board.set_motion(false);
            changed = true;
        }
        if changed {
            state.desktop.sync_board();
            let State {
                desktop,
                grid_preview,
                ..
            } = &mut *state;
            if let Some(preview) = grid_preview {
                preview.board.clone_from(&desktop.board);
                preview.sync_board();
            }
        }
        drop(state);
        if !armed {
            self.stop_shelf();
        }
        if changed || grid_changed {
            self.redraw();
        } else {
            // Rounding can leave the pose unchanged, with no WM_PAINT.
            self.resume_wallpaper();
        }
    }
}

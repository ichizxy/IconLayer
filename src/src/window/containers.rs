//! The HWND owns one optional logical shelf. Explorer and layout history
//! never see a shelf command. Candidates reach disk only on a real commit.
use super::*;
use crate::{
    menu::containers::{Command, History, Scope},
    model::board::{Board, Intent, Part},
    shelf::{Layout as Shape, PanelId, Store, Workspace},
};

mod actions;
mod input;
mod placement;
mod pulse;
pub(super) use pulse::Pulse;
#[cfg(test)]
mod tests;

const LIMIT: usize = 16;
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
    undo: Vec<Workspace>,
    redo: Vec<Workspace>,
    wheel: Option<(PanelId, i32)>,
}

fn session(value: &mut Option<AppResult<Session>>) -> AppResult<&mut Session> {
    value
        .as_mut()
        .ok_or("当前桌面未启用收纳")?
        .as_mut()
        .map_err(|e| e.clone())
}

impl Session {
    fn history(&self) -> History {
        History {
            undo: !self.undo.is_empty(),
            redo: !self.redo.is_empty(),
        }
    }

    fn commit(
        &mut self,
        before: &Workspace,
        next: &Workspace,
        history: Option<Command>,
    ) -> AppResult<()> {
        if before == next && history.is_none() {
            return Ok(());
        }
        self.store.save(next)?;
        match history {
            Some(Command::Undo) => {
                self.redo.push(before.clone());
                self.undo.pop();
            }
            Some(Command::Redo) => {
                self.undo.push(before.clone());
                self.redo.pop();
            }
            _ => {
                if self.undo.len() == LIMIT {
                    self.undo.remove(0);
                }
                self.undo.push(before.clone());
                self.redo.clear();
            }
        }
        Ok(())
    }
}

fn motion_enabled() -> bool {
    let mut enabled = 0i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut enabled).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && enabled != 0
    }
}

impl State {
    pub(super) fn start_shelf(&mut self) {
        if cfg!(test)
            || crate::check::isolated()
            || std::env::var_os("ICON_LAYER_TEST_ROOT").is_some()
        {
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
            undo: Vec::new(),
            redo: Vec::new(),
            wheel: None,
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
        if !crate::check::isolated()
            || self.source.layer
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
            session(&mut self.shelf)?.commit(
                self.desktop.board.workspace(),
                next.board.workspace(),
                None,
            )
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
            session(&mut self.shelf)?.commit(before.workspace(), candidate.workspace(), None)?;
        }
        self.desktop.board = candidate;
        self.desktop.sync_board();
        Ok(answer)
    }
}

impl Surface {
    pub(super) fn update_shelf_motion(&self) {
        if self.state.borrow().desktop.board.enabled() {
            let enabled = motion_enabled();
            let mut state = self.state.borrow_mut();
            state.desktop.board.set_motion(enabled);
            state.desktop.sync_board();
            drop(state);
            self.redraw();
        }
    }

    pub(super) fn stop_shelf(&self) {
        if self.shelf_frame.take().is_some() {
            self.shelf_pulse.stop();
        }
    }

    fn shelf_delay(&self, state: &State) -> Option<Duration> {
        if self.closed.get()
            || state.suspended
            || !state.desktop.view().visible
            || matches!(
                self.mode.get(),
                Mode::Menu | Mode::Open | Mode::File | Mode::Display
            )
        {
            return None;
        }
        state.desktop.board.frame_delay()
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
            self.stop_shelf();
            return;
        }
        let now = Instant::now();
        self.shelf_frame.set(Some(now));
        let mut changed = state.desktop.board.tick(now - last);
        if let Some(delay) = state.desktop.board.frame_delay() {
            if !self.shelf_pulse.arm(delay) {
                self.stop_shelf();
                state.desktop.board.set_motion(false);
                changed = true;
            }
        } else {
            self.stop_shelf();
        }
        if changed {
            state.desktop.sync_board();
        }
        drop(state);
        if changed {
            self.redraw();
        }
    }
}

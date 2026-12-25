//! Pointer capture is shared with desktop presses, but the gesture owner is
//! fixed at DOWN. In particular a panel gesture must never become a band.
use super::*;

impl State {
    pub(in crate::window) fn panel_at(&self, p: Point) -> Option<PanelId> {
        if !self.desktop.view().visible {
            return None;
        }
        let hit = self.desktop.board.hit(p)?;
        (!matches!(hit.part, Part::Item(_))).then_some(hit.panel)
    }

    fn cycle_target(&self) -> Option<PanelId> {
        let d = &self.desktop;
        if !d.view().visible {
            return None;
        }
        let frames = d.board.frames();
        let focus = d.focus().and_then(|i| d.board.slot(i)).map(|s| s.panel);
        // The strip may fit only one visible tab at the current width.
        let eligible = || {
            frames.iter().rev().filter(|f| {
                d.board
                    .workspace()
                    .panel(f.id)
                    .is_some_and(|p| p.tabs.len() > 1)
            })
        };
        eligible()
            .find(|f| f.hot.is_some())
            .or_else(|| eligible().find(|f| Some(f.id) == focus))
            .or_else(|| eligible().next())
            .map(|f| f.id)
    }
}

impl Surface {
    pub(in crate::window) fn workspace_point(&self, mut at: POINT) -> AppResult<Point> {
        unsafe { ScreenToClient(self.hwnd, &mut at) }
            .ok()
            .map_err(error)?;
        Ok(self.state.borrow().point(Point { x: at.x, y: at.y }))
    }

    pub(in crate::window) fn shelf_cursor(&self) -> bool {
        if !self.state.borrow().desktop.board.enabled() {
            return false;
        }
        let pos = unsafe { GetMessagePos() };
        let Ok(at) = self.workspace_point(POINT {
            x: pos as i16 as i32,
            y: (pos >> 16) as i16 as i32,
        }) else {
            return false;
        };
        let s = self.state.borrow();
        let d = &s.desktop;
        if !d.view().visible {
            return false;
        }
        let Some(hit) = d.board.hit(at) else {
            return false;
        };
        let cursor = if let Some(cursor) = s.directory_cursor(at) {
            cursor
        } else {
            match hit.part {
                Part::Resize { x: 0, .. } => IDC_SIZENS,
                Part::Resize { y: 0, .. } | Part::Divider(_) => IDC_SIZEWE,
                Part::Resize { x, y } if x == y => IDC_SIZENWSE,
                Part::Resize { .. } => IDC_SIZENESW,
                Part::Fold | Part::More | Part::Tab(_) | Part::Column(_) | Part::Pan => IDC_HAND,
                Part::Grip | Part::Body
                    if d.board
                        .workspace()
                        .panel(hit.panel)
                        .is_some_and(|p| !p.locked) =>
                {
                    IDC_SIZEALL
                }
                _ => return false,
            }
        };
        drop(s);
        unsafe {
            let Ok(cursor) = LoadCursorW(None, cursor) else {
                return false;
            };
            SetCursor(Some(cursor));
        }
        true
    }

    pub(in crate::window) fn panel_up(
        &self,
        id: PanelId,
        point: Point,
        client: Point,
        right: bool,
    ) {
        // Validation and cloning the candidate aren't part of the user's pause.
        let released = Instant::now();
        let ctx = self.shelf_context();
        let mut menu = None;
        self.perform(Mode::Shelf, || {
            let result = self.check_shelf(ctx).and_then(|()| {
                let mut s = self.state.borrow_mut();
                if s.mouse().owner(right) != Some(state::mouse::Owner::Panel(id)) {
                    return Ok(None);
                }
                if right {
                    return Ok((s.panel_at(point) == Some(id)).then_some(Intent::More(id)));
                }
                let clear = s.blank_click(point);
                let intent = s.board_action(|board| board.up_at(point, released))?;
                if clear {
                    s.desktop.key(crate::model::Key::Escape, Mods::default());
                }
                Ok(intent)
            });
            // Also clears the original capture if saving the candidate failed.
            self.cancel();
            let intent = result?;
            if let Some(Intent::Sort(tab, sort)) = intent {
                self.state.borrow_mut().apply_shelf_command(
                    Command::SortPage(tab, Some(sort)),
                    &[],
                    point,
                )?;
                self.redraw();
                self.sync_access();
            }
            if let Some(Intent::More(id)) = intent {
                let mut at = POINT {
                    x: client.x,
                    y: client.y,
                };
                unsafe { ClientToScreen(self.hwnd, &mut at) }
                    .ok()
                    .map_err(error)?;
                menu = Some((id, at));
            }
            Ok(())
        });
        if let Some((id, at)) = menu {
            self.panel_menu(id, at);
        }
    }

    pub(in crate::window) fn local_shelf_up(&self, p: Point) {
        let ctx = self.shelf_context();
        self.perform(Mode::Shelf, || {
            let result = self
                .check_shelf(ctx)
                .map_err(HostError::from)
                .and_then(|()| {
                    let mut s = self.state.borrow_mut();
                    if !s.mouse().held() || !s.desktop.shelf_drag(p) {
                        return Ok(());
                    }
                    if s.desktop.selection().any(|id| s.placeholder(id)) {
                        return Err(HostError::StaleItem("项目已改变，请重新选择"));
                    }
                    s.commit_shelf_drop(p).map_err(Into::into)
                });
            self.cancel();
            result
        });
    }

    pub(in crate::window) fn cycle_shelf(&self, backwards: bool) -> bool {
        let Some(panel) = self.state.borrow().cycle_target() else {
            return false;
        };
        let ctx = self.shelf_context();
        self.perform(Mode::Shelf, || {
            self.check_shelf(ctx)?;
            self.state
                .borrow_mut()
                .board_action(|board| {
                    board.cycle(panel, if backwards { -1 } else { 1 });
                    Ok(())
                })
                .map_err(Into::into)
        });
        true
    }

    pub(in crate::window) fn shelf_wheel(
        &self,
        screen: Point,
        delta: i32,
        horizontal: bool,
        zoom: bool,
    ) -> bool {
        if !self.state.borrow().desktop.board.enabled() {
            return false;
        }
        let Ok(point) = self.workspace_point(POINT {
            x: screen.x,
            y: screen.y,
        }) else {
            return false;
        };
        let delta = {
            let mut s = self.state.borrow_mut();
            if !s.desktop.view().visible {
                return false;
            }
            let State { desktop, shelf, .. } = &mut *s;
            let Ok(session) = session(shelf) else {
                return desktop.board.hit(point).is_some();
            };
            let Some(delta) = session.wheel.filter(&desktop.board, point, zoom, delta) else {
                return false;
            };
            self.wheel.set(0);
            if s.mouse().held() {
                return true;
            }
            delta
        };
        if delta != 0 {
            let ctx = self.shelf_context();
            self.perform(Mode::Shelf, || {
                self.check_shelf(ctx)?;
                self.state
                    .borrow_mut()
                    .board_action(|board| {
                        if zoom {
                            board.step_view(point, delta / 120);
                        } else if !horizontal || !board.pan_details(point, delta) {
                            board.wheel_delta(point, delta);
                        }
                        Ok(())
                    })
                    .map_err(Into::into)
            });
        }
        true
    }
}

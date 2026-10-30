use super::*;

pub(super) unsafe fn show(window: HWND, cell: &RefCell<State>, x: i32, y: i32) -> LRESULT {
    unsafe { show_at(window, cell, x, y, None) }
}

pub(super) unsafe fn keyboard(window: HWND, cell: &RefCell<State>) -> LRESULT {
    let point = {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return 0;
        };
        state.stop_scroll();
        let index = state.app.focused.as_ref().and_then(|target| {
            state
                .app
                .items
                .iter()
                .position(|item| &item.target == target)
        });
        let bounds = if let Some(index) = index {
            let view = BoxView {
                scale: state.view.scale,
            };
            view.reveal_item(&mut state.app, index);
            state.redraw();
            view.item_bounds(&state.app, index)
                .intersection(view.viewport(&state.app))
        } else {
            state.view.viewport(&state.app)
        };
        POINT {
            x: bounds.x,
            y: bounds
                .y
                .saturating_add(bounds.height.min(state.view.px(30))),
        }
    };
    let mut screen = point;
    if unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(window, &mut screen) } == 0 {
        return 0;
    }
    // A keyboard menu preserves selection, including selection in other boxes.
    unsafe { show_at(window, cell, point.x, point.y, Some(screen)) }
}

unsafe fn show_at(
    window: HWND,
    cell: &RefCell<State>,
    x: i32,
    y: i32,
    anchor: Option<POINT>,
) -> LRESULT {
    let folder = cell
        .try_borrow()
        .ok()
        .filter(|_| anchor.is_none())
        .and_then(|state| match state.view.hit(&state.app, x, y) {
            Hit::Folder(id) => Some(id),
            _ => None,
        });
    if let Some(id) = folder {
        return unsafe { super::folders::menu(window, cell, id) };
    }
    unsafe {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return 0;
        };
        state.stop_scroll();
        if let Hit::Item(index) = state.view.hit(&state.app, x, y) {
            if anchor.is_none() && !state.app.selected.contains(&index) {
                state.app.select(index, false);
                state.redraw();
            }
        }
        if let Some(tip) = &mut state.tooltip {
            tip.clear();
        }
        // Drop the state borrow before TrackPopupMenu's nested message loop.
        let pass = state.app.layout.pass_blank;
        let port = state.workspace.clone();
        let group = state.group_id;
        let rate = state.config.preferences.animation_fps;
        let targets = port.as_ref().map(|p| p.targets()).unwrap_or_default();
        let selection = match super::input::selection(&state) {
            Ok(selection) => selection,
            Err(error) => {
                state.app.status = error;
                state.redraw();
                return 0;
            }
        };
        let paths = selection.targets;
        let local: Vec<_> = state
            .app
            .selected
            .iter()
            .filter_map(|i| state.app.items.get(*i))
            .map(|i| i.target.clone())
            .collect();
        let extension = local.iter().find_map(|t| {
            t.file_path()
                .and_then(|p| p.extension())
                .and_then(|s| s.to_str())
                .map(str::to_lowercase)
        });
        let context = menu::Context {
            folder_parent: state.app.folder_parent.is_some(),
            folder_allowed: matches!(
                state.group_kind,
                Some(crate::domain::organizer::GroupKind::Classification)
            ) && state.app.presentation.desktop.is_none(),
            pass,
            display: state.app.presentation.clone(),
            filenames: state.app.filenames.clone(),
            extension: extension.clone(),
            selected: !paths.is_empty(),
            local_selected: !local.is_empty(),
            classification_only: selection.classification_only,
            rate,
        };
        let shell_item = !state.app.synthetic
            && !paths.is_empty()
            && (anchor.is_some() || matches!(state.view.hit(&state.app, x, y), Hit::Item(_)));
        drop(state);
        if shell_item {
            match shell::context_menu::show(window, &paths, anchor) {
                Ok(shell::context_menu::Outcome::Cancelled) => return 0,
                Ok(shell::context_menu::Outcome::Invoked) => {
                    if let Some(port) = &port {
                        port.send(workspace::Action::Refresh);
                    } else if let Ok(state) = cell.try_borrow() {
                        if let Some(feed) = &state.feed {
                            feed.refresh();
                        }
                    }
                    return 0;
                }
                Ok(shell::context_menu::Outcome::Manage) => {}
                Err(error) => {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.app.status = format!("Shell 菜单：{error}");
                        state.redraw();
                    }
                }
            }
        }
        let choice = menu::show(window, &targets, &context, anchor);
        if let Some(port) = &port {
            use crate::application::workspace::DisplayEdit;
            use crate::domain::presentation::{FilenameVisibility, SortKey, ViewMode};
            let action = match choice {
                86 => Some(workspace::Action::Display(
                    group,
                    DisplayEdit::FreeLayout(!context.display.free.enabled),
                )),
                85 => Some(workspace::Action::EditAppearance(group)),
                80 => Some(workspace::Action::EditDock(group)),
                81 => Some(workspace::Action::NewDock),
                75..=78 => {
                    use crate::domain::layers::LayerChange;
                    Some(workspace::Action::Layer(
                        group,
                        [
                            LayerChange::Forward,
                            LayerChange::Backward,
                            LayerChange::Front,
                            LayerChange::Back,
                        ][(choice - 75) as usize],
                    ))
                }
                79 => Some(workspace::Action::ResetLayers),
                70..=74 => {
                    let mut options = context.display.snapping;
                    if choice == 70 {
                        options.edges = !options.edges;
                    } else {
                        options.grid =
                            crate::domain::layout_snap::GridStep::ALL[(choice - 71) as usize];
                    }
                    Some(workspace::Action::Display(
                        group,
                        DisplayEdit::Snapping(options),
                    ))
                }
                60 => Some(workspace::Action::BackupSave),
                61 => Some(workspace::Action::BackupLoad),
                62 => Some(workspace::Action::CleanMissing),
                17 => Some(workspace::Action::Settings),
                40..=43 => Some(workspace::Action::Display(
                    group,
                    DisplayEdit::Sort(SortKey::ALL[(choice - 40) as usize]),
                )),
                44 => Some(workspace::Action::Display(group, DisplayEdit::Reverse)),
                45 => Some(workspace::Action::Display(group, DisplayEdit::Lock)),
                46 => Some(workspace::Action::Display(group, DisplayEdit::Hide(local))),
                47 => Some(workspace::Action::Display(group, DisplayEdit::ShowHidden)),
                48 => Some(workspace::Action::Display(group, DisplayEdit::UnhideAll)),
                49 => Some(workspace::Action::ResetDisplay(group)),
                50..=55 => Some(workspace::Action::Display(
                    group,
                    DisplayEdit::View(ViewMode::ALL[(choice - 50) as usize]),
                )),
                56 | 57 | 59 => {
                    let mut names = context.filenames;
                    if choice == 56 {
                        names.hide_shortcut_extension = !names.hide_shortcut_extension;
                    }
                    if choice == 57 {
                        if let Some(ext) = extension {
                            let show = names.extensions.get(&ext).copied().unwrap_or(
                                !(names.hide_shortcut_extension
                                    && matches!(ext.as_str(), "lnk" | "url")),
                            );
                            names.extensions.insert(ext, !show);
                        }
                    }
                    if choice == 59 {
                        names = FilenameVisibility::default();
                    }
                    Some(workspace::Action::Filenames(names))
                }
                6 => Some(workspace::Action::Refresh),
                82 => Some(workspace::Action::NewFolder(group)),
                83 => Some(workspace::Action::CloseFolder(group)),
                84 => Some(workspace::Action::ReparentFolder(group, None, None)),
                10 => Some(workspace::Action::NewClassification),
                11 => Some(workspace::Action::NewDirectory),
                12 => Some(workspace::Action::Rename(group)),
                13 => Some(workspace::Action::Remove(group)),
                14 => Some(workspace::Action::RemoveMappings(group, paths.clone())),
                15 => Some(workspace::Action::EditRules),
                16 => Some(workspace::Action::Undo),
                30..=33 => Some(workspace::Action::AnimationFps(
                    crate::domain::preferences::FrameRate::ALL[(choice - 30) as usize],
                )),
                id if id >= 100 => targets
                    .get(id as usize - 100)
                    .map(|(id, _)| workspace::Action::Assign(paths, *id)),
                _ => None,
            };
            if let Some(action) = action {
                port.send(action);
                return 0;
            }
        }
        if let Ok(mut state) = cell.try_borrow_mut() {
            match choice {
                70 => {
                    state.app.presentation.snapping.edges = !state.app.presentation.snapping.edges
                }
                71..=74 => {
                    state.app.presentation.snapping.grid =
                        crate::domain::layout_snap::GridStep::ALL[(choice - 71) as usize]
                }
                1 => state.app.layout.pass_blank = !state.app.layout.pass_blank,
                2 => state.app.layout.opacity = 0,
                3 => state.app.layout.opacity = 130,
                4 => state.app.layout.opacity = 220,
                45 => state.app.presentation.locked = !state.app.presentation.locked,
                86 => {
                    state.app.presentation.free.enabled = !state.app.presentation.free.enabled;
                    if state.app.presentation.free.enabled && !state.app.presentation.view.grid() {
                        state.app.presentation.view =
                            crate::domain::presentation::ViewMode::MediumIcons;
                    }
                    state.app.set_scroll_position(0.0);
                }
                49 => {
                    state.app.presentation = Default::default();
                    state.app.set_scroll_position(0.0);
                }
                50..=55 => {
                    state.stop_scroll();
                    state.app.presentation.view =
                        crate::domain::presentation::ViewMode::ALL[(choice - 50) as usize];
                    state.app.set_scroll_position(0.0);
                }
                30..=33 => state.set_animation_fps(
                    crate::domain::preferences::FrameRate::ALL[(choice - 30) as usize],
                ),
                5 => {
                    PostQuitMessage(0);
                }
                6 => {
                    if let Some(feed) = &state.feed {
                        feed.refresh();
                    }
                }
                _ => return 0,
            }
            state.schedule_save();
            state.update_display(false);
            state.redraw();
        }
        0
    }
}

//! Commands for the loose desktop. Containers keep their own keyboard and wheel routes.
use super::*;
use windows::core::{PCSTR, s};

pub(super) const ZOOM_SETTLE: usize = 910;
pub(super) const ZOOM: u32 = WM_APP + 0x65;

#[derive(Default)]
pub(super) struct NameSearch {
    units: Vec<u16>,
    last: u32,
}
impl NameSearch {
    pub(super) fn clear(&mut self) {
        self.units.clear();
    }
    fn update(&mut self, unit: u16, now: u32, interval: u32) -> Option<(String, bool)> {
        if now.wrapping_sub(self.last) > interval {
            self.clear();
        }
        self.last = now;
        let cycle = self.units.is_empty() || self.units.as_slice() == [unit];
        if cycle {
            self.clear();
        }
        self.units.push(unit);
        String::from_utf16(&self.units)
            .ok()
            .map(|s| (s.to_lowercase(), cycle))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortcut {
    SelectAll,
    Home,
    End,
    Space,
    Copy,
    Cut,
    Paste,
    Delete,
    NewFolder,
    Properties,
    Refresh,
}

impl Shortcut {
    fn from_key(key: u16, m: Modifiers) -> Option<Self> {
        Some(match (key, m.ctrl, m.shift, m.alt) {
            (keys::VK_HOME, _, _, false) => Self::Home,
            (keys::VK_END, _, _, false) => Self::End,
            (keys::VK_SPACE, _, _, false) => Self::Space,
            (0x41, true, false, false) => Self::SelectAll,
            (0x43, true, false, false) => Self::Copy,
            (0x58, true, false, false) => Self::Cut,
            (0x56, true, false, false) => Self::Paste,
            (keys::VK_DELETE, false, _, false) => Self::Delete,
            (0x4e, true, true, false) => Self::NewFolder,
            (keys::VK_RETURN, false, false, true) => Self::Properties,
            (keys::VK_F5, false, false, false) => Self::Refresh,
            _ => return None,
        })
    }
    fn verb(self) -> PCSTR {
        match self {
            Self::Copy => s!("copy"),
            Self::Cut => s!("cut"),
            Self::Paste => s!("paste"),
            Self::Delete => s!("delete"),
            Self::NewFolder => s!("NewFolder"),
            Self::Properties => s!("properties"),
            _ => unreachable!(),
        }
    }
}

impl Model {
    fn loose_rows(&self) -> Vec<usize> {
        let layout = self.hit_layout();
        let visible: BTreeSet<_> = self
            .hits
            .iter()
            .filter(|i| {
                !self.geometry.boxed(i.id)
                    && !self.geometry.references.contains_key(&i.id)
                    && layout.exposed(i, self.input.raised())
            })
            .map(|i| i.id)
            .collect();
        let mut rows: Vec<_> = self
            .entries
            .iter()
            .filter(|e| visible.contains(&e.id))
            .collect();
        rows.sort_by_key(|e| e.native_order.unwrap_or(usize::MAX));
        rows.into_iter().map(|e| e.id).collect()
    }
}
impl Window {
    fn loose_keys_enabled(&self) -> bool {
        if self.busy.get()
            || self
                .transfer
                .borrow()
                .as_ref()
                .is_none_or(|r| r.wallpaper.is_none())
        {
            return false;
        }
        self.model.try_borrow().is_ok_and(|m| {
            m.content_visible()
                && !m.tracking()
                && !m.keyboard_on_container
                && m.editing_label.is_none()
                && m.loose_selection()
                && m.input.focus().is_none_or(|id| {
                    !m.geometry.boxed(id) && !m.geometry.references.contains_key(&id)
                })
        })
    }

    fn cancel_label_timer(&self, window: HWND) {
        if self.model.borrow_mut().pending_label_edit.take().is_some() {
            unsafe {
                let _ = KillTimer(Some(window), LABEL_EDIT_TIMER);
            }
        }
    }

    pub(super) fn name_key(&self, window: HWND, unit: u16, mods: Modifiers) -> bool {
        if unit < 32
            || (unit == 32 && self.model.borrow().search.units.is_empty())
            || mods.ctrl
            || mods.alt
            || !self.loose_keys_enabled()
        {
            return false;
        }
        self.cancel_label_timer(window);
        let mut m = self.model.borrow_mut();
        let interval = m.profile.limits.double_ms;
        let Some((prefix, cycle)) =
            m.search
                .update(unit, unsafe { GetMessageTime() as u32 }, interval)
        else {
            return true;
        };
        let mut ids = m.loose_rows();
        if let Some(index) = ids.iter().position(|id| Some(*id) == m.input.focus()) {
            let len = ids.len();
            ids.rotate_left((index + usize::from(cycle)) % len);
        }
        if let Some(id) = ids.into_iter().find(|id| {
            m.entries
                .iter()
                .any(|e| e.id == *id && e.name.to_lowercase().starts_with(&prefix))
        }) {
            m.input.select_loose([id].into(), Some(id));
            drop(m);
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
        }
        true
    }

    pub(super) fn loose_key(&self, window: HWND, key: u16, mods: Modifiers, repeat: bool) -> bool {
        let Some(command) = Shortcut::from_key(key, mods) else {
            return false;
        };
        if !self.loose_keys_enabled() {
            return false;
        }
        if command == Shortcut::Space && mods.plain() {
            let m = self.model.borrow();
            if !m.search.units.is_empty()
                && (unsafe { GetMessageTime() } as u32).wrapping_sub(m.search.last)
                    <= m.profile.limits.double_ms
            {
                return false; // let WM_CHAR extend a name containing a space
            }
        }
        if repeat {
            return true;
        }
        self.cancel_label_timer(window);
        self.model.borrow_mut().search.clear();
        if matches!(
            command,
            Shortcut::SelectAll | Shortcut::Home | Shortcut::End | Shortcut::Space
        ) {
            let mut m = self.model.borrow_mut();
            let rows = m.loose_rows();
            if command == Shortcut::SelectAll {
                m.input
                    .select_loose(rows.iter().copied().collect(), rows.first().copied());
            } else {
                let target = match command {
                    Shortcut::Home => rows.first().copied(),
                    Shortcut::End => rows.last().copied(),
                    _ => m.input.focus().or(rows.first().copied()),
                };
                if let Some(id) = target {
                    let toggle = command == Shortcut::Space && (mods.ctrl || m.profile.checkboxes);
                    m.input.select_loose_target(&rows, id, mods, toggle);
                }
            }
            drop(m);
            unsafe {
                let _ = InvalidateRect(Some(window), None, false);
            }
            self.report();
            return true;
        }
        let ids: Vec<_> = self
            .model
            .borrow()
            .input
            .selected()
            .iter()
            .copied()
            .collect();
        self.busy.set(true);
        let result = self.shell_shortcut(window, command, &ids, mods.shift);
        self.busy.set(false);
        if let Err(e) = result
            && !shell::operation_cancelled(&*e)
        {
            let message: Vec<_> = e.to_string().encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    Some(window),
                    PCWSTR(message.as_ptr()),
                    w!("桌面"),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        true
    }

    pub(super) fn shell_shortcut(
        &self,
        window: HWND,
        command: Shortcut,
        ids: &[usize],
        shift: bool,
    ) -> Result<()> {
        if command == Shortcut::Refresh {
            return self.host.refresh_background();
        }
        if matches!(command, Shortcut::Paste | Shortcut::NewFolder) {
            let dir = self
                .transfer
                .borrow()
                .as_ref()
                .and_then(|r| r.wallpaper.as_ref())
                .map(|(path, _)| path.clone())
                .ok_or("当前桌面没有文件投放目录")?;
            let creation = (command == Shortcut::NewFolder)
                .then(|| self.keyboard_creation(window)).flatten();
            let menu = shell::folder_background(window, &dir)?;
            shell::shortcut_verb(window, &menu, command.verb(), false)?;
            if let Some(watch) = creation { watch.folder_created(); }
            return Ok(());
        }
        if ids.is_empty() {
            return Ok(());
        }
        let paths = {
            let m = self.model.borrow();
            if matches!(command, Shortcut::Delete | Shortcut::Cut)
                && ids
                    .iter()
                    .filter_map(|id| m.entries.iter().find(|e| e.id == *id))
                    .any(|e| {
                        m.ids.displayed_file_key(e).is_some_and(|key| {
                            crate::host::observe_file(&e.path)
                                .as_ref()
                                .map(|file| &file.key)
                                != Some(key)
                        })
                    })
            {
                return Err("选定文件已经变化，请刷新后重新选择".into());
            }
            m.paths(ids)?
        };
        match self.host.menu(window, Some(&paths))? {
            shell::MenuContext::Native(context) => {
                shell::shortcut_verb(window, &context, command.verb(), shift)
            }
            shell::MenuContext::AcrossFolders(mut context) => match command {
                Shortcut::Properties => context.properties(),
                Shortcut::Copy | Shortcut::Cut => context.clipboard(command == Shortcut::Cut),
                Shortcut::Delete => {
                    let m = self.model.borrow();
                    context.set_delete_sources(ids.iter().map(|id| {
                        let entry = m.entries.iter().find(|e| e.id == *id)?;
                        Some((entry.path.as_path(), m.ids.displayed_file_key(entry)?))
                    }));
                    drop(m);
                    if shift {
                        return Err("跨目录选区不支持永久删除".into());
                    }
                    context.delete(window).map(|_| ())
                }
                _ => unreachable!(),
            },
        }
    }

    pub(super) fn loose_zoom(&self, _: HWND, point: Point, keys: WPARAM, position: LPARAM) -> bool {
        if self.busy.get()
            || self
                .transfer
                .borrow()
                .as_ref()
                .is_none_or(|r| r.wallpaper.is_none())
        {
            return false;
        }
        let m = self.model.borrow();
        if m.tracking() || m.dock_furniture_at(point) || m.geometry.panel_at(point).is_some() {
            return false;
        }
        drop(m);
        self.host
            .desktop_controller()
            .is_some_and(|controller| unsafe {
                PostMessageW(Some(controller), ZOOM, keys, position).is_ok()
            })
    }

    pub(super) fn refresh_zoom(&self, window: HWND) -> Result<()> {
        let (area, dpi) = {
            let m = self.model.borrow();
            (m.area, m.profile.dpi)
        };
        self.apply_zoom_profile(window, self.host.profile(area, dpi)?)
    }

    pub(super) fn apply_zoom_profile(&self, window: HWND, profile: Profile) -> Result<()> {
        let (sources, mut ids) = {
            let m = self.model.borrow();
            if m.profile.icon == profile.icon && m.profile.grid.step == profile.grid.step {
                return Ok(());
            }
            (
                m.organizer
                    .as_ref()
                    .map(|ws| ws.model.layout().external().clone()),
                m.ids.clone(),
            )
        };
        let text = Text::new(&profile)?;
        // A Shell extension loading an icon may dispatch a window message.
        // Do not retain a model borrow while reading the new bitmaps.
        let entries = self.host.entries(profile.icon, &mut ids)?;
        let external = sources
            .map(|sources| transfer::restore(&*self.host, &sources, profile.icon, &mut ids))
            .unwrap_or_default();
        let mut m = self.model.borrow_mut();
        m.profile = profile;
        m.text = text;
        m.external_cache = external;
        let prepared = m.prepare_reload(|_, next| {
            *next = ids;
            Ok(entries)
        })?;
        m.persist_reload(&prepared)?;
        m.commit_reload(prepared);
        self.host.install_external(&m.entries);
        drop(m);
        unsafe {
            let _ = InvalidateRect(Some(window), None, false);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loose_shortcuts_preserve_modifiers_and_skip_reordered_chords() {
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        assert_eq!(Shortcut::from_key(0x43, ctrl), Some(Shortcut::Copy));
        assert_eq!(
            Shortcut::from_key(
                0x4e,
                Modifiers {
                    shift: true,
                    ..ctrl
                }
            ),
            Some(Shortcut::NewFolder)
        );
        assert_eq!(
            Shortcut::from_key(
                0x42,
                Modifiers {
                    shift: true,
                    ..ctrl
                }
            ),
            None
        );
        assert_eq!(Shortcut::from_key(keys::VK_DELETE, ctrl), None);
    }
    #[test]
    fn typing_advances_a_repeated_initial_and_extends_a_prefix() {
        let mut s = NameSearch::default();
        for (ch, now, expected) in [
            ('A', 0, ("a", true)),
            ('A', 100, ("a", true)),
            ('b', 110, ("ab", false)),
            ('C', 900, ("c", true)),
        ] {
            assert_eq!(
                s.update(ch as u16, now, 500),
                Some((expected.0.into(), expected.1))
            );
        }
    }
}

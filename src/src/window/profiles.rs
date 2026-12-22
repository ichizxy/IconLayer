//! Display-specific positions for the personal layer only. The display
//! handoff uses memory; disk writes belong to the idle service and shutdown.
use super::*;
use crate::{model::Rect, screens::Monitor};
mod store;
use store::Store;
#[cfg(test)]
pub(super) mod tests;

const STABLE: Duration = Duration::from_millis(800);

fn temporary() {
    eprintln!(r#"{{"display_layout":"memory_only"}}"#);
}

// Do not use enumeration order, the taskbar, a compressed icon grid DPI or
// a GDI display number as a stable identity. A path can contain delimiters.
fn key(monitors: &[Monitor], bounds: Vec<Rect>) -> Option<Vec<u8>> {
    if monitors.is_empty() || monitors.len() != bounds.len() {
        return None;
    }
    let mut panels: Vec<_> = monitors.iter().zip(bounds).collect();
    panels.sort_unstable_by_key(|(monitor, _)| &monitor.id);
    let mut bytes = Vec::new();
    for (monitor, rect) in panels {
        let id = &monitor.id;
        if id.starts_with("transient:") || id.is_empty() {
            return None;
        }
        bytes.extend(u16::try_from(id.len()).ok()?.to_le_bytes());
        bytes.extend(id.as_bytes());
        bytes.extend(monitor.dpi.to_le_bytes());
        for n in [rect.left, rect.top, rect.right, rect.bottom] {
            bytes.extend(n.to_le_bytes());
        }
    }
    Some(bytes)
}

#[derive(Default)]
pub(super) struct Profiles {
    store: Store,
    active: Option<Vec<u8>>,
    confirmed: Option<Instant>,
    captured: Option<(u64, u64, u64)>,
}

impl State {
    pub(super) fn start_profiles(&mut self) {
        if !crate::session::personal() || !self.source().layer || !matches!(self.shelf, Some(Ok(_)))
        {
            return;
        }
        let store = crate::fixture::local_data()
            .and_then(Store::open)
            .unwrap_or_else(|_| {
                temporary();
                Store::default()
            });
        self.profiles = Some(Profiles {
            store,
            ..Profiles::default()
        });
        self.switch_profile();
    }

    pub(super) fn switch_profile(&mut self) {
        let Some(p) = &mut self.profiles else { return };
        let next = self
            .layout
            .matched_display_bounds()
            .and_then(|bounds| key(&self.layout.monitors, bounds));
        p.confirmed = None;
        if next != p.active {
            p.active = next;
            p.captured = None;
            self.restore_profile();
        }
    }

    pub(super) fn restore_profile(&mut self) {
        let Some(p) = &self.profiles else { return };
        self.desktop.board.reserve_display_ids(p.store.last_id());
        let Some((positions, shelf)) = p.active.as_deref().and_then(|k| p.store.find(k)) else {
            return;
        };
        let mut next = self.desktop.clone();
        if next
            .restore_display(positions, shelf)
            .and_then(|_| next.align_grid())
            .is_ok()
        {
            self.desktop = next;
            if let Some(Ok(session)) = &mut self.shelf {
                session.reset_history();
            }
        }
    }

    pub(super) fn confirm_profile(&mut self) {
        if let Some(p) = &mut self.profiles {
            p.confirmed.get_or_insert_with(Instant::now);
        }
    }

    pub(super) fn stable_display(&self) -> bool {
        self.profiles.as_ref().is_some_and(|p| {
            p.active.is_some() && p.confirmed.is_some_and(|t| t.elapsed() >= STABLE)
        })
    }

    // A manual load may install an entirely different board whose revision
    // counters happen to be the same as those of the previous model.
    pub(super) fn invalidate_profile(&mut self) {
        if let Some(p) = &mut self.profiles {
            p.captured = None;
            self.desktop.board.reserve_display_ids(p.store.last_id());
        }
    }

    pub(super) fn remember_profile(&mut self) {
        if self.profiles.is_none() || self.settings_open || self.mouse().held() {
            return;
        }
        let revision = (
            self.generation(),
            self.desktop.revision(),
            self.desktop.board.revision(),
        );
        let p = self.profiles.as_mut().unwrap();
        if p.captured == Some(revision) || !p.confirmed.is_some_and(|t| t.elapsed() >= STABLE) {
            return;
        }
        p.captured = Some(revision);
        if let Some(key) = &p.active
            && p.store.remember(key, &self.desktop).is_err()
        {
            eprintln!(r#"{{"display_layout":"capture_skipped"}}"#);
        }
    }

    pub(super) fn save_profile(&mut self) {
        self.remember_profile();
        if let Some(p) = &mut self.profiles {
            p.store.flush();
        }
    }
}

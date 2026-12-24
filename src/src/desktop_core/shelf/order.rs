//! A display can own a permutation of the live workspace, never its contents.
use super::*;
use crate::model::LayoutItem;
use std::{collections::HashMap, hash::Hash};

// Sort the intersection in place. New entries keep even their insertion
// slot; moving a member to another tab makes it new there, not a tombstone.
fn reorder<T: Clone, K: Hash + Eq>(current: &mut [T], saved: &[T], key: impl Fn(&T) -> &K) {
    let rank: HashMap<_, _> = saved.iter().enumerate().map(|(i, v)| (key(v), i)).collect();
    let mut known: Vec<_> = current
        .iter()
        .filter_map(|v| rank.get(key(v)).map(|&r| (r, v.clone())))
        .collect();
    known.sort_unstable_by_key(|(r, _)| *r);
    for (slot, (_, value)) in current
        .iter_mut()
        .filter(|v| rank.contains_key(key(v)))
        .zip(known)
    {
        *slot = value;
    }
}

impl Workspace {
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    pub(crate) fn reserve_ids(&mut self, last: u64) {
        self.display.reserved = self.display.reserved.max(last);
    }

    /// Use the shelf codec's existing identity, length and area checks. The
    /// actual titles, styling, lock and fold choices belong only to shelf.bin.
    pub fn display_layout(&self) -> Self {
        let mut layout = self.clone();
        layout.exempt.clear();
        for panel in &mut layout.panels {
            panel.alternate = None;
            panel.locked = false;
            panel.collapsed = false;
            panel.style = Style {
                edge: panel.style.edge,
                ..Style::new(panel.style.layout)
            };
            for tab in &mut panel.tabs {
                tab.name = "-".into();
                tab.sort = None;
                tab.binding = 0;
            }
        }
        layout
    }

    pub(crate) fn restore_display(&mut self, mut saved: Self, items: &[LayoutItem]) {
        // Reuse the shelf's exact-name / unambiguous-rename rules, including
        // peer evidence for hard links. Never import its old membership.
        saved.refresh(items);
        reorder(&mut self.panels, &saved.panels, |p| &p.id);
        for panel in &mut self.panels {
            let Some(old) = saved.panel(panel.id) else {
                continue;
            };
            let dock = panel.style.layout == Layout::Dock;
            if dock == (old.style.layout == Layout::Dock) {
                panel.placement.clone_from(&old.placement);
                // The current shelf may have learned a different initial
                // work area since this display combination was last seen.
                panel.anchor = placement::Anchor {
                    basis: saved
                        .basis(old)
                        .filter(|a| Some(a) != self.display.initial.get(&panel.placement.screen)),
                    ..placement::Anchor::default()
                };
                if dock {
                    panel.style.edge = old.style.edge;
                }
            }
            reorder(&mut panel.tabs, &old.tabs, |t| &t.id);
            if panel.tabs.iter().any(|t| t.id == old.active) {
                panel.active = old.active;
            }
            for tab in &mut panel.tabs {
                if let Some(page) = old.tabs.iter().find(|t| t.id == tab.id) {
                    reorder(&mut tab.members, &page.members, |k| k);
                }
            }
        }
    }
}

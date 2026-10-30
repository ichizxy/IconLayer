//! Session-only undo of presentation and organization, with no filesystem or
//! native handles. Serialized snapshots bound retained memory independently of
//! path/count growth; nothing in this module can undo physical file operations.
use crate::domain::{
    catalog::ItemTarget,
    organizer::{Config, GroupId},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedItems {
    pub targets: Vec<ItemTarget>,
    pub anchor: Option<ItemTarget>,
}
pub type SelectionSnapshot = BTreeMap<GroupId, SelectedItems>;
pub fn retarget_selection(
    snapshot: &mut SelectionSnapshot,
    changes: &crate::domain::path_changes::PathChanges,
) {
    for selected in snapshot.values_mut() {
        selected.targets = selected.targets.iter().map(|t| changes.target(t)).collect();
        selected.anchor = selected.anchor.as_ref().map(|t| changes.target(t));
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum UndoStep {
    Selection(SelectionSnapshot),
    Organization {
        config: Box<Config>,
        selection: SelectionSnapshot,
    },
}

pub struct UndoHistory {
    steps: VecDeque<Box<[u8]>>,
    bytes: usize,
    max_steps: usize,
    max_bytes: usize,
}

impl Default for UndoHistory {
    fn default() -> Self {
        Self::with_limits(64, 2 * 1024 * 1024)
    }
}
impl UndoHistory {
    pub fn with_limits(max_steps: usize, max_bytes: usize) -> Self {
        Self {
            steps: VecDeque::new(),
            bytes: 0,
            max_steps,
            max_bytes,
        }
    }
    pub fn len(&self) -> usize {
        self.steps.len()
    }
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
    pub fn allocated_bytes(&self) -> usize {
        self.bytes
    }
    pub fn clear(&mut self) {
        self.steps.clear();
        self.bytes = 0;
    }
    /// External renames are not undoable file operations. Rewrite retained
    /// display snapshots so Ctrl+Z cannot resurrect their obsolete paths.
    pub fn retarget_files(
        &mut self,
        changes: &crate::domain::path_changes::PathChanges,
    ) -> Result<(), String> {
        let mut next = Self::with_limits(self.max_steps, self.max_bytes);
        for bytes in &self.steps {
            let mut step: UndoStep = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            match &mut step {
                UndoStep::Selection(selection) => retarget_selection(selection, changes),
                UndoStep::Organization { config, selection } => {
                    changes.config(config)?;
                    retarget_selection(selection, changes);
                }
            }
            next.push(step)?;
        }
        *self = next;
        Ok(())
    }
    pub fn record_selection(
        &mut self,
        before: SelectionSnapshot,
        after: &SelectionSnapshot,
    ) -> Result<bool, String> {
        if &before == after {
            return Ok(false);
        }
        self.push(UndoStep::Selection(before))
    }
    pub fn record_organization(
        &mut self,
        mut before: Config,
        selection: SelectionSnapshot,
        after: &Config,
    ) -> Result<bool, String> {
        // Startup/hotkey/frame-rate settings are separate from organization.
        // Undo must not roll back a later runtime preference or write the registry.
        before.preferences.hotkey_enabled = true;
        before.preferences.shortcuts = Default::default();
        before.preferences.animation_fps = Default::default();
        let mut current = after.clone();
        current.preferences.hotkey_enabled = true;
        current.preferences.shortcuts = Default::default();
        current.preferences.animation_fps = Default::default();
        if serde_json::to_vec(&before).map_err(|e| e.to_string())?
            == serde_json::to_vec(&current).map_err(|e| e.to_string())?
        {
            return Ok(false);
        }
        self.push(UndoStep::Organization {
            config: Box::new(before),
            selection,
        })
    }
    fn push(&mut self, step: UndoStep) -> Result<bool, String> {
        let data = serde_json::to_vec(&step)
            .map_err(|e| e.to_string())?
            .into_boxed_slice();
        if self.max_steps == 0 || data.len() > self.max_bytes {
            // Do not let Ctrl+Z silently skip an operation that could not fit.
            self.clear();
            return Err("此次操作超出撤销历史容量，已清空更早历史".into());
        }
        while self.steps.len() >= self.max_steps || self.bytes + data.len() > self.max_bytes {
            if let Some(old) = self.steps.pop_front() {
                self.bytes -= old.len();
            }
        }
        self.bytes += data.len();
        self.steps.push_back(data);
        Ok(true)
    }
    pub fn latest(&self) -> Result<Option<UndoStep>, String> {
        self.steps
            .back()
            .map(|data| serde_json::from_slice(data).map_err(|e| e.to_string()))
            .transpose()
    }
    /// Remove only after the caller successfully restored the snapshot.
    pub fn accept_undo(&mut self) {
        if let Some(step) = self.steps.pop_back() {
            self.bytes -= step.len();
        }
    }
}

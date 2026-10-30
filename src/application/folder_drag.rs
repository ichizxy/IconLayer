//! Bounded hierarchy stamps reject stale view gestures, including A→B→A.
//! The native adapter separately owns the active source/object lifetime.
use crate::domain::{
    folders::FolderNode,
    organizer::{Config, GroupId},
};
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderTicket {
    pub group: GroupId,
    pub serial: u64,
    pub revision: u64,
}
#[derive(Default)]
pub struct FolderDragTracker {
    graph: Graph,
    revision: u64,
    serial: u64,
    issued: Option<FolderTicket>,
}
#[derive(Default)]
struct Graph {
    nodes: Vec<FolderNode>,
    names: Vec<(GroupId, String)>,
    visibility: Vec<(GroupId, bool)>,
}
impl Graph {
    fn capture(config: &Config) -> Self {
        let ids: BTreeSet<_> = config
            .folders
            .iter()
            .flat_map(|n| [n.group, n.parent])
            .collect();
        Self {
            nodes: config.folders.clone(),
            visibility: config
                .folders
                .iter()
                .map(|n| n.parent)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|id| {
                    (
                        id,
                        config.presentation.get(&id).is_some_and(|p| p.show_hidden),
                    )
                })
                .collect(),
            names: config
                .groups
                .iter()
                .filter(|g| ids.contains(&g.id))
                .map(|g| (g.id, g.name.clone()))
                .collect(),
        }
    }
    fn matches(&self, config: &Config) -> bool {
        self.nodes == config.folders
            && self.visibility.iter().all(|(id, shown)| {
                *shown == config.presentation.get(id).is_some_and(|p| p.show_hidden)
            })
            && self
                .names
                .iter()
                .all(|(id, name)| config.groups.iter().any(|g| g.id == *id && g.name == *name))
    }
}
impl FolderDragTracker {
    pub fn observe(&mut self, config: &Config) -> Result<(), String> {
        if !self.graph.matches(config) {
            self.revision = self
                .revision
                .checked_add(1)
                .ok_or("文件夹修订已耗尽，请重启")?;
            self.graph = Graph::capture(config);
        }
        Ok(())
    }
    pub fn issue(&mut self, config: &Config, group: GroupId) -> Result<FolderTicket, String> {
        if config.folder_parent(group).is_none() {
            return Err("虚拟文件夹已失效".into());
        }
        self.observe(config)?;
        self.serial = self
            .serial
            .checked_add(1)
            .ok_or("文件夹拖动编号已耗尽，请重启")?;
        let ticket = FolderTicket {
            group,
            serial: self.serial,
            revision: self.revision,
        };
        self.issued = Some(ticket);
        Ok(ticket)
    }
    pub fn valid(&self, config: &Config, ticket: FolderTicket) -> bool {
        self.issued == Some(ticket)
            && ticket.revision == self.revision
            && self.graph.matches(config)
            && config.folder_parent(ticket.group).is_some()
    }
}

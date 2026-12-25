//! Only a unique, unowned object may be appended. No simulated drag,
//! activation, focus transfer, placement change or filesystem operation.
use super::{AppResult, Journal, PanelId, TabId, Workspace, binding};
use crate::model::{LayoutItem, ObjectKey};
use std::collections::{BTreeSet, HashSet};

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Group {
    pub tab: TabId,
    pub indices: Vec<usize>,
}

#[derive(Debug, Default, PartialEq, Eq, Clone)]
pub struct Plan {
    pub groups: Vec<Group>,
    pub skipped: Vec<(usize, &'static str)>,
}

impl Plan {
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.groups.iter().flat_map(|g| g.indices.iter().copied())
    }
}

impl Workspace {
    pub fn clear_exemptions(&mut self) {
        self.exempt.clear();
    }
    pub fn exemptions(&self) -> usize {
        self.exempt.len()
    }

    /// Match once in snapshot order. An invalid first target is terminal:
    /// never fall through to a more general rule.
    pub fn plan_collection(
        &self,
        items: &[LayoutItem],
        only: Option<&BTreeSet<ObjectKey>>,
        choose: impl Fn(&LayoutItem) -> Option<(PanelId, TabId, u128)>,
    ) -> Plan {
        let mut plan = Plan::default();
        let owned = self.bind(items);
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        for k in items.iter().filter_map(|i| i.key.as_ref()) {
            if !seen.insert(&k.identity) {
                ambiguous.insert(&k.identity);
            }
        }
        let reserved: HashSet<_> = self.members().map(|k| &k.identity).collect();
        for (id, item) in items.iter().enumerate() {
            if only.is_some_and(|set| item.key.as_ref().is_none_or(|k| !set.contains(k))) {
                continue;
            }
            let skip = match &item.key {
                Some(k) if binding::valid(k) && !k.leaf.is_empty() => {
                    if owned.owner(id).is_some() {
                        "已有归属"
                    } else if ambiguous.contains(&k.identity) || reserved.contains(&k.identity) {
                        "身份不唯一"
                    } else if self.exempt.contains(&k.identity) {
                        "已手动调整"
                    } else if let Some((panel, tab, token)) = choose(item) {
                        if token != 0
                            && self.panel(panel).is_some_and(|p| {
                                p.tabs.iter().any(|t| {
                                    t.id == tab && t.binding == token && t.browse.root.is_none()
                                })
                            })
                        {
                            if let Some(g) = plan.groups.iter_mut().find(|g| g.tab == tab) {
                                g.indices.push(id);
                            } else {
                                plan.groups.push(Group {
                                    tab,
                                    indices: vec![id],
                                });
                            }
                            continue;
                        }
                        "目标失效"
                    } else {
                        "未匹配"
                    }
                }
                _ => "无稳定文件身份",
            };
            plan.skipped.push((id, skip));
        }
        plan
    }

    /// Call only on a fresh workspace copy, after rechecking the plan.
    pub fn collected(&self, items: &[LayoutItem], plan: &Plan) -> AppResult<Self> {
        let mut next = self.clone();
        for g in &plan.groups {
            next.append_batch(items, &g.indices, g.tab)?;
        }
        Ok(next)
    }
}

impl Journal {
    /// Undo of an automatic arrival also vetoes future automatic collection.
    /// The redo checkpoint still records the exact committed workspace.
    pub fn commit_arrivals(
        &mut self,
        before: &Workspace,
        next: &Workspace,
        items: &[LayoutItem],
        plan: &Plan,
        save: impl FnOnce(&Workspace) -> AppResult<()>,
    ) -> AppResult<bool> {
        if plan.groups.is_empty() {
            return Ok(false);
        }
        let mut undo = before.clone();
        for i in plan.indices() {
            let id = &items
                .get(i)
                .and_then(|item| item.key.as_ref())
                .ok_or("项目已改变")?
                .identity;
            undo.exempt.insert(id.clone());
        }
        super::codec::encode(&undo)?;
        self.commit(&undo, next, save)
    }
}

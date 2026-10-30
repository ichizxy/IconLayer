use super::*;
use crate::domain::native_reference::NativeReferenceRecovery;

#[derive(Default, Debug)]
pub struct NativeReferenceChanges {
    pub rescued: usize,
    pub returned: usize,
}
impl NativeReferenceChanges {
    pub fn changed(&self) -> bool {
        self.rescued != 0 || self.returned != 0
    }
}
impl Workspace {
    /// Pure reconciliation: unsupported native references and confirmed missing
    /// items stay visible; a pending/inaccessible scan never proves absence.
    pub fn reconcile_native_references(
        &mut self,
        monitors: &[Monitor],
    ) -> Result<NativeReferenceChanges, String> {
        if !self
            .config
            .presentation
            .values()
            .any(|p| p.desktop.is_some())
        {
            return Ok(Default::default());
        }
        let catalog = self.classified_items();
        let available: BTreeSet<_> = if self.config.native_recoveries.is_empty() {
            BTreeSet::new()
        } else {
            catalog
                .values()
                .flatten()
                .filter(|item| {
                    item.availability == Availability::Available
                        && self.belongs_to_native_desktop(&item.target)
                })
                .map(|item| item.target.clone())
                .collect()
        };
        let returning: Vec<_> = self
            .config
            .native_recoveries
            .iter()
            .filter(|record| available.contains(&record.target))
            .cloned()
            .collect();
        let stranded: Vec<_> = catalog.into_iter()
            .filter(|(id, _)| self.config.presentation.get(id).is_some_and(|p| p.desktop.is_some()))
            .flat_map(|(group, items)| items.into_iter().map(move |item| (group, item)))
            .filter(|(_, item)| item.availability == Availability::Missing
                || matches!(&item.target, ItemTarget::FileSystem(_) if !self.belongs_to_native_desktop(&item.target)))
            .collect();
        if stranded.is_empty() && returning.is_empty() {
            return Ok(Default::default());
        }
        // Clone a candidate only when an actual repair is needed. Unchanged
        // UI refreshes never duplicate the filesystem snapshots.
        let mut next = self.clone();
        let mut changes = NativeReferenceChanges::default();
        for record in returning {
            next.config
                .assign_target(record.target.clone(), record.previous_group)?;
            if let Some(group) = next.config.native_recovery_group {
                if let Some(display) = next.config.presentation.get_mut(&group) {
                    display.hidden.remove(&record.target);
                    display.order.retain(|target| target != &record.target);
                }
            }
            changes.returned += 1;
        }
        if !stranded.is_empty() {
            let group = next.reference_recovery_group(monitors)?;
            for (previous_group, item) in stranded {
                let was_hidden = next
                    .config
                    .presentation
                    .get(&previous_group)
                    .is_some_and(|display| display.hidden.contains(&item.target));
                next.config.assign_target(item.target.clone(), group)?;
                next.config.native_recoveries.push(NativeReferenceRecovery {
                    target: item.target.clone(),
                    previous_group,
                });
                if was_hidden {
                    next.config
                        .presentation
                        .entry(group)
                        .or_default()
                        .hidden
                        .insert(item.target);
                }
                changes.rescued += 1;
            }
        }
        next.config.validate()?;
        self.config = next.config;
        Ok(changes)
    }
    fn reference_recovery_group(&mut self, monitors: &[Monitor]) -> Result<GroupId, String> {
        if let Some(group) = self.config.native_recovery_group {
            return Ok(group);
        }
        let group = if self.config.groups.len() < 128 {
            let mut layout = BoxLayout::default();
            layout.recover(monitors);
            self.create_group("待处理引用".into(), GroupKind::Classification, layout)?
        } else {
            self.config
                .groups
                .iter()
                .find(|g| {
                    matches!(g.kind, GroupKind::Classification)
                        && self
                            .config
                            .presentation
                            .get(&g.id)
                            .is_none_or(|p| p.desktop.is_none())
                })
                .map(|g| g.id)
                .ok_or("盒子已满且没有可见分类盒，请先解散一个盒子以显示待处理引用")?
        };
        self.config.native_recovery_group = Some(group);
        Ok(group)
    }
}

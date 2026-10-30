use super::*;

impl Workspace {
    /// Remember every classified desktop/reference identity, including explicitly
    /// hidden ones. Directory contents are deliberately excluded from the backup
    /// manifest; restore must rescan them rather than manufacture stale entries.
    pub fn backup_snapshot(&self) -> Result<Config, String> {
        let mut snapshot = self.config.clone();
        snapshot.remembered = self.classified_items().into_values().flatten().collect();
        for item in &snapshot.remembered {
            if let Some(path) = item.target.file_path() {
                snapshot.references.insert(path.to_owned());
            }
        }
        snapshot.validate()?;
        Ok(snapshot)
    }
    pub fn restore_backup(
        &mut self,
        mut config: Config,
        monitors: &[Monitor],
    ) -> Result<(), String> {
        config.validate()?;
        for group in &mut config.groups {
            group.layout.recover(monitors);
        }
        self.config = config;
        // Existing directory snapshots are live evidence; unknown roots remain
        // pending until the background catalog supplies their first real scan.
        let roots = self.scan_roots();
        self.snapshots.retain(|root, _| roots.contains(root));
        Ok(())
    }
    pub fn missing_references(&self) -> Vec<ItemTarget> {
        self.classified_items()
            .into_values()
            .flatten()
            .filter(|item| {
                item.availability == Availability::Missing
                    && match &item.target {
                        ItemTarget::FileSystem(path) => {
                            self.config.references.contains(path)
                                && path
                                    .parent()
                                    .and_then(|root| self.snapshots.get(root))
                                    .is_some_and(|s| {
                                        matches!(
                                            s.state,
                                            DirectoryState::Ready | DirectoryState::Missing
                                        )
                                    })
                        }
                        ItemTarget::Shell(_) => self.shell_snapshot_ready,
                    }
            })
            .map(|item| item.target)
            .collect()
    }
    /// Explicit maintenance only, based on completed scans. Inaccessible/partial
    /// roots and namespace enumeration still in progress are never cleaned up.
    pub fn clean_missing_references(&mut self) -> Result<usize, String> {
        let mut missing: BTreeSet<_> = self.missing_references().into_iter().collect();
        let broken = self.broken_shortcuts();
        missing.extend(broken.keys().cloned());
        self.edit(|config| {
            for target in &missing {
                config.remove_target(target);
            }
            for display in config.presentation.values_mut() {
                display.hidden.retain(|target| !missing.contains(target));
                display.order.retain(|target| !missing.contains(target));
                if let Some(desktop) = &mut display.desktop {
                    desktop
                        .positions
                        .retain(|position| !missing.contains(&position.target));
                }
            }
            for (target, (item, native, directories)) in &broken {
                // Existing desktop/directory files are filtered from boxes;
                // clearing a mapping must never delete the .lnk itself.
                if *native {
                    let id = config.classify(item);
                    config
                        .presentation
                        .entry(id)
                        .or_default()
                        .hidden
                        .insert(target.clone());
                }
                for id in directories {
                    config
                        .presentation
                        .entry(*id)
                        .or_default()
                        .hidden
                        .insert(target.clone());
                }
            }
            Ok(())
        })?;
        Ok(missing.len())
    }
    fn broken_shortcuts(&self) -> BTreeMap<ItemTarget, (Item, bool, Vec<GroupId>)> {
        let mut result = BTreeMap::new();
        for item in self.classified_items().into_values().flatten() {
            let ready = item
                .target
                .file_path()
                .and_then(Path::parent)
                .and_then(|p| self.snapshots.get(p))
                .is_some_and(|s| s.state == DirectoryState::Ready);
            if !ready || !item.target_missing() {
                continue;
            }
            let native = self.belongs_to_native_desktop(&item.target);
            let hidden = self
                .config
                .presentation
                .get(&self.config.classify(&item))
                .is_some_and(|p| p.hidden.contains(&item.target));
            if item
                .target
                .file_path()
                .is_some_and(|p| self.config.references.contains(p))
                || (native && !hidden)
            {
                result.insert(item.target.clone(), (item, native, Vec::new()));
            }
        }
        for group in &self.config.groups {
            let GroupKind::Directory { root } = &group.kind else {
                continue;
            };
            let Some(snapshot) = self
                .snapshots
                .get(root)
                .filter(|s| s.state == DirectoryState::Ready)
            else {
                continue;
            };
            for item in &snapshot.items {
                if !item.target_missing()
                    || self
                        .config
                        .presentation
                        .get(&group.id)
                        .is_some_and(|p| p.hidden.contains(&item.target))
                {
                    continue;
                }
                result
                    .entry(item.target.clone())
                    .or_insert_with(|| {
                        (
                            item.clone(),
                            self.belongs_to_native_desktop(&item.target),
                            Vec::new(),
                        )
                    })
                    .2
                    .push(group.id);
            }
        }
        result
    }
}

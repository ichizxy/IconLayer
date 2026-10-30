use super::*;
use crate::domain::appearance::Appearance;
impl Workspace {
    pub fn apply_appearances(
        &mut self,
        global: Appearance,
        overrides: BTreeMap<GroupId, Option<Appearance>>,
    ) -> Result<(), String> {
        self.edit(|config| {
            config.preferences.appearance = global;
            for (id, value) in overrides {
                if !config.groups.iter().any(|g| g.id == id)
                    || config
                        .presentation
                        .get(&id)
                        .is_some_and(|p| p.desktop.is_some())
                {
                    return Err("外观指向不存在的盒子或原生桌面归属".into());
                }
                if value.is_some() || config.presentation.contains_key(&id) {
                    config.presentation.entry(id).or_default().appearance = value;
                }
            }
            let expanded: Vec<_> = config
                .groups
                .iter()
                .filter(|g| !config.effective_appearance(g.id).title_visible)
                .map(|g| g.id)
                .collect();
            for group in &mut config.groups {
                if expanded.contains(&group.id) {
                    group.layout.collapsed = false;
                }
            }
            Ok(())
        })
    }
}

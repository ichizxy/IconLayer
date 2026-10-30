use super::organizer::{Config, GroupId};
use std::collections::BTreeSet;

/// Ordinary box order is bottom to top; Explorer's native groups have no surface.
#[derive(Clone, Copy, Debug)]
pub enum LayerChange {
    Forward,
    Backward,
    Front,
    Back,
}
impl Config {
    pub fn default_box_stack(&self) -> Vec<GroupId> {
        self.groups
            .iter()
            .filter(|group| {
                self.presentation
                    .get(&group.id)
                    .is_none_or(|p| p.desktop.is_none())
            })
            .map(|g| g.id)
            .collect()
    }
    pub fn box_stack(&self) -> Vec<GroupId> {
        let visible: BTreeSet<_> = self.default_box_stack().into_iter().collect();
        let mut added = BTreeSet::new();
        self.layer_order
            .iter()
            .copied()
            .chain(self.groups.iter().map(|g| g.id))
            .filter(|id| visible.contains(id) && added.insert(*id))
            .collect()
    }
}
pub fn move_layer(
    order: &mut Vec<GroupId>,
    id: GroupId,
    change: LayerChange,
) -> Result<(), String> {
    let index = order
        .iter()
        .position(|value| *value == id)
        .ok_or("该分组没有可调整的盒子窗口")?;
    let destination = match change {
        LayerChange::Forward => (index + 1).min(order.len() - 1),
        LayerChange::Backward => index.saturating_sub(1),
        LayerChange::Front => order.len() - 1,
        LayerChange::Back => 0,
    };
    order.remove(index);
    order.insert(destination, id);
    Ok(())
}

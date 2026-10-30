use super::*;
use crate::domain::layers::{LayerChange, move_layer};
impl Workspace {
    pub fn set_layer_order(&mut self, order: Vec<GroupId>) -> Result<(), String> {
        self.edit(|config| {
            config.layer_order = order;
            config.validate()?;
            if config.box_stack() == config.default_box_stack() {
                config.layer_order.clear();
            }
            Ok(())
        })
    }
    pub fn change_layer(&mut self, id: GroupId, change: LayerChange) -> Result<(), String> {
        let mut order = self.config.box_stack();
        move_layer(&mut order, id, change)?;
        self.set_layer_order(order)
    }
}

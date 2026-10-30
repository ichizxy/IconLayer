use super::catalog::ItemTarget;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopSurface {
    pub positions: Vec<DesktopPosition>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopPosition {
    pub target: ItemTarget,
    pub x: i32,
    pub y: i32,
}

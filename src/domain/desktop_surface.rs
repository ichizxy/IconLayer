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
impl DesktopSurface {
    /// Resolve saved positions onto this surface's own logical grid. Preserve
    /// valid saved cells first; new/colliding entries take the next vacant cell.
    /// Only metadata is inspected. Build the complete result before committing.
    pub fn reflow(
        &mut self,
        targets: &[ItemTarget],
        columns: i32,
        cell: (i32, i32),
    ) -> Result<(), String> {
        use std::collections::{BTreeMap, BTreeSet};
        if columns <= 0
            || cell.0 <= 0
            || cell.1 <= 0
            || targets.len() > 32768
            || targets.iter().collect::<BTreeSet<_>>().len() != targets.len()
        {
            return Err("散放网格参数或项目无效".into());
        }
        let saved: BTreeMap<_, _> = self
            .positions
            .iter()
            .map(|p| (&p.target, (p.x, p.y)))
            .collect();
        let mut occupied = BTreeSet::new();
        let mut cells = BTreeMap::new();
        let mut preferred = BTreeMap::new();
        for target in targets {
            if let Some(&(x, y)) = saved.get(target) {
                let column = ((i64::from(x.max(0)) + i64::from(cell.0) / 2) / i64::from(cell.0))
                    .min(i64::from(columns - 1));
                let row = (i64::from(y.max(0)) + i64::from(cell.1) / 2) / i64::from(cell.1);
                let slot = row * i64::from(columns) + column;
                preferred.insert(target, slot);
                if occupied.insert(slot) {
                    cells.insert(target, slot);
                }
            }
        }
        let mut next = 0i64;
        let mut positions = Vec::with_capacity(targets.len());
        for target in targets {
            let slot = if let Some(slot) = cells.get(target) {
                *slot
            } else {
                if let Some(slot) = preferred.get(target) {
                    next = *slot;
                }
                while occupied.contains(&next) {
                    next += 1;
                }
                occupied.insert(next);
                next
            };
            let x = slot % i64::from(columns) * i64::from(cell.0);
            let y = slot / i64::from(columns) * i64::from(cell.1);
            if x > 65536 || y > 65536 {
                return Err("散放网格超过当前坐标范围".into());
            }
            positions.push(DesktopPosition {
                target: target.clone(),
                x: x as i32,
                y: y as i32,
            });
        }
        self.positions = positions;
        Ok(())
    }
}

/// One read-only Explorer observation in physical screen coordinates.
#[derive(Clone, Debug)]
pub struct NativeDesktopPosition {
    pub target: ItemTarget,
    pub x: i32,
    pub y: i32,
}

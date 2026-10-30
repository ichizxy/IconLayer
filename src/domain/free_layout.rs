//! Box-local logical positions, independent of desktop grid and box snapping.
use super::{catalog::ItemTarget, desktop_surface::DesktopPosition};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FreeLayout {
    pub enabled: bool,
    pub positions: Vec<DesktopPosition>,
}
impl FreeLayout {
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        if self.positions.len() > 32768 {
            return Err("自由布局项目过多".into());
        }
        for p in &self.positions {
            if !(0..=65536).contains(&p.x) || !(0..=65536).contains(&p.y) || !seen.insert(&p.target)
            {
                return Err("自由布局坐标无效或项目重复".into());
            }
            match &p.target {
                ItemTarget::FileSystem(path) if !path.is_absolute() => {
                    return Err("自由布局需要绝对路径".into());
                }
                ItemTarget::Shell(id) if id.is_empty() || id.contains('\0') || id.len() > 32768 => {
                    return Err("自由布局系统标识无效".into());
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub fn place(&mut self, positions: Vec<DesktopPosition>) -> Result<(), String> {
        let updates = Self {
            enabled: true,
            positions,
        };
        updates.validate()?;
        let mut next = self.clone();
        for p in updates.positions {
            if let Some(old) = next.positions.iter_mut().find(|old| old.target == p.target) {
                *old = p;
            } else {
                next.positions.push(p);
            }
        }
        next.validate()?;
        *self = next;
        Ok(())
    }
}

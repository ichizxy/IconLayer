use super::{
    catalog::ItemTarget,
    organizer::{Config, GroupId},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The intended native membership survives a temporary missing-reference view.
/// An explicit new assignment cancels this hint; filesystem state never lives here.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NativeReferenceRecovery {
    pub target: ItemTarget,
    pub previous_group: GroupId,
}

pub(crate) fn validate(config: &Config) -> Result<(), String> {
    if let Some(group) = config.native_recovery_group {
        if !config.is_classification(group)
            || config
                .presentation
                .get(&group)
                .is_some_and(|p| p.desktop.is_some())
        {
            return Err("引用维护盒子必须是可见分类盒子".into());
        }
    }
    if config.native_recoveries.len() > 32768 {
        return Err("原生引用恢复记录超过限制".into());
    }
    let mut targets = BTreeSet::new();
    for record in &config.native_recoveries {
        if !targets.insert(&record.target)
            || !config.is_classification(record.previous_group)
            || config
                .presentation
                .get(&record.previous_group)
                .is_none_or(|p| p.desktop.is_none())
        {
            return Err("原生引用恢复归属无效或重复".into());
        }
        let assigned = match &record.target {
            ItemTarget::FileSystem(path) => {
                if !path.is_absolute() || !config.references.contains(path) {
                    return Err("原生恢复文件引用无效".into());
                }
                config.manual.get(path).copied()
            }
            ItemTarget::Shell(id) => config.shell_manual.get(id).copied(),
        };
        if config.native_recovery_group.is_none() || assigned != config.native_recovery_group {
            return Err("原生恢复记录不属于当前维护盒子".into());
        }
    }
    Ok(())
}

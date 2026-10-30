use super::data::{effect_feedback, set_effect};
use super::items::item_data;
use crate::domain::catalog::ItemTarget;
#[cfg(test)]
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Ole::*, SystemServices::*},
        UI::Shell::*,
    },
    core::{BOOL, HRESULT, implement},
};

#[implement(IDropSource)]
struct Source {
    alive: Box<dyn Fn() -> bool>,
}
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || !(self.alive)() {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub(in crate::platform::windows) fn drag(
    targets: &[ItemTarget],
    alive: impl Fn() -> bool + 'static,
) -> Result<String, String> {
    let (data, allowed) = source_data(targets)?;
    drag_object(data, allowed, alive)
}
pub(in crate::platform::windows) fn drag_folder(
    data: IDataObject,
    alive: impl Fn() -> bool + 'static,
) -> Result<String, String> {
    drag_object(data, DROPEFFECT_LINK, alive)
}
fn drag_object(
    data: IDataObject,
    allowed: DROPEFFECT,
    alive: impl Fn() -> bool + 'static,
) -> Result<String, String> {
    let source: IDropSource = Source {
        alive: Box::new(alive),
    }
    .into();
    let mut effect = DROPEFFECT_NONE;
    let result = unsafe { DoDragDrop(&data, &source, allowed, &mut effect) };
    result.ok().map_err(|e| e.to_string())?;
    if result == DRAGDROP_S_CANCEL {
        return Ok("已取消拖放".into());
    }
    let logical = effect_feedback(&data, CFSTR_LOGICALPERFORMEDDROPEFFECT);
    // A receiver cannot expand the source's permission by returning MOVE for
    // a virtual/mixed selection that offered only links.
    effect &= allowed;
    Ok(
        if allowed.contains(DROPEFFECT_MOVE) && logical == Some(DROPEFFECT_MOVE) {
            "目标已处理移动"
        } else if effect == DROPEFFECT_LINK {
            "已交给目标：映射／链接"
        } else if effect == DROPEFFECT_COPY {
            "目标已接收项目"
        } else if effect == DROPEFFECT_MOVE {
            "目标已处理移动；源端不额外删除"
        } else {
            "拖放结束，目标未报告效果"
        }
        .into(),
    )
}
pub(in crate::platform::windows) fn source_data(
    targets: &[ItemTarget],
) -> Result<(IDataObject, DROPEFFECT), String> {
    let data = if targets.iter().all(|target| target.file_path().is_some()) {
        super::native_source::create(targets)?
    } else {
        item_data(targets)?
    };
    let allowed = allowed_effects(targets);
    if allowed.contains(DROPEFFECT_MOVE) {
        set_effect(&data, CFSTR_PREFERREDDROPEFFECT, DROPEFFECT_MOVE)?;
    }
    Ok((data, allowed))
}

fn allowed_effects(targets: &[ItemTarget]) -> DROPEFFECT {
    if targets
        .iter()
        .any(|target| matches!(target, ItemTarget::Shell(_)))
    {
        DROPEFFECT_LINK
    } else {
        DROPEFFECT_MOVE | DROPEFFECT_LINK
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_drag_defaults_to_move_and_never_offers_copy_for_external_directories() {
        let _sta = super::super::Apartment::new().unwrap();
        let target = ItemTarget::FileSystem(
            std::path::absolute("test/fixtures/sample-desktop/计划.txt").unwrap(),
        );
        let (data, effects) = source_data(&[target]).unwrap();
        assert!(effects.contains(DROPEFFECT_MOVE));
        assert!(effects.contains(DROPEFFECT_LINK));
        assert!(!effects.contains(DROPEFFECT_COPY));
        assert_eq!(
            effect_feedback(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_MOVE)
        );
    }
    #[test]
    fn virtual_and_mixed_sources_offer_only_links() {
        let file = ItemTarget::FileSystem(PathBuf::from(r"C:\fixture\item.txt"));
        let shell = ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into());
        assert_eq!(
            allowed_effects(std::slice::from_ref(&file)),
            DROPEFFECT_MOVE | DROPEFFECT_LINK
        );
        assert_eq!(
            allowed_effects(std::slice::from_ref(&shell)),
            DROPEFFECT_LINK
        );
        assert_eq!(allowed_effects(&[file, shell]), DROPEFFECT_LINK);
    }
    #[test]
    fn cancelled_or_destroyed_source_cannot_finish_a_drag() {
        let source: IDropSource = Source {
            alive: Box::new(|| true),
        }
        .into();
        unsafe {
            assert_eq!(
                source.QueryContinueDrag(true, MK_LBUTTON),
                DRAGDROP_S_CANCEL
            );
            assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
            assert_eq!(
                source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
                DRAGDROP_S_DROP
            );
            let gone: IDropSource = Source {
                alive: Box::new(|| false),
            }
            .into();
            assert_eq!(
                gone.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
                DRAGDROP_S_CANCEL
            );
        }
    }
}

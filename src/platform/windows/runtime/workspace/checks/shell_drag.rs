use super::*;
use crate::domain::catalog::{Availability, Item, ItemKind};
use windows::Win32::{
    Foundation::POINTL,
    System::{Ole::*, SystemServices::*},
};

fn target(cell: &RefCell<Manager>, id: u64) -> AppResult<(IDropTarget, POINTL)> {
    let manager = cell.borrow();
    let state = manager.boxes.get(&id).ok_or("测试盒子不存在")?.borrow();
    Ok((
        state
            .drop_registration
            .as_ref()
            .ok_or("拖放目标未注册")?
            .target
            .clone(),
        POINTL {
            x: state.app.layout.rect.x + state.view.px(55),
            y: state.app.layout.rect.y + state.view.px(20),
        },
    ))
}
pub(super) fn run(cell: &RefCell<Manager>) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test/fixtures/sample-desktop/计划.txt");
    let contents = std::fs::read(&path)?;
    let computer = ItemTarget::Shell("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into());
    let items = vec![ItemTarget::FileSystem(path.clone()), computer.clone()];
    let result = (|| -> AppResult<()> {
        let id = {
            let mut manager = cell.borrow_mut();
            // Local test snapshot only; the OS desktop and its icon settings stay unchanged.
            manager.model.refresh_shell(vec![Item {
                target: computer.clone(),
                name: "此电脑".into(),
                kind: ItemKind::Shell,
                availability: Availability::Available,
                metadata: Default::default(),
            }]);
            let id = manager.model.create_group(
                "混合拖放检查".into(),
                GroupKind::Classification,
                BoxLayout::default(),
            )?;
            manager.sync_boxes(false)?;
            id
        };
        let (drop_target, title) = target(cell, id)?;
        let data = ole::item_data(&items)?;
        unsafe {
            let mut effect = DROPEFFECT_LINK;
            drop_target.DragEnter(&data, MK_LBUTTON | MK_SHIFT, title, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("混合选择未被分类目标接收".into());
            }
            drop_target.Drop(&data, MK_SHIFT, title, &mut effect)?;
            if effect != DROPEFFECT_LINK {
                return Err("混合放下未报告映射完成".into());
            }
            let manager = cell.borrow();
            let projection = manager
                .model
                .project()
                .into_iter()
                .find(|g| g.group.id == id)
                .unwrap();
            if !items
                .iter()
                .all(|target| projection.items.iter().any(|item| &item.target == target))
            {
                return Err("混合放下丢失了部分选择".into());
            }
            drop(manager);
            let before = serde_json::to_value(cell.borrow().model.config())?;
            effect = DROPEFFECT_LINK;
            drop_target.DragEnter(&data, MK_LBUTTON, title, &mut effect)?;
            drop_target.DragLeave()?;
            if serde_json::to_value(cell.borrow().model.config())? != before {
                return Err("取消拖放仍提交了修改".into());
            }
            // This valid namespace is deliberately absent from the test snapshot.
            let foreign = ole::item_data(&[
                items[0].clone(),
                ItemTarget::Shell("::{26EE0668-A00A-44D7-9371-BEB064C98683}".into()),
            ])?;
            effect = DROPEFFECT_LINK;
            drop_target.DragEnter(&foreign, MK_LBUTTON, title, &mut effect)?;
            drop_target.Drop(&foreign, MODIFIERKEYS_FLAGS(0), title, &mut effect)?;
            if effect != DROPEFFECT_NONE
                || serde_json::to_value(cell.borrow().model.config())? != before
            {
                return Err("不可展示的系统项目造成了部分归属提交".into());
            }
        }
        let directory = {
            let mut manager = cell.borrow_mut();
            let id = manager.model.create_group(
                "真实目录拒绝系统映射".into(),
                GroupKind::Directory {
                    root: path.parent().unwrap().to_owned(),
                },
                BoxLayout::default(),
            )?;
            manager.sync_boxes(false)?;
            id
        };
        let (drop_target, title) = target(cell, directory)?;
        for keys in [MODIFIERKEYS_FLAGS(0), MK_CONTROL, MK_SHIFT] {
            unsafe {
                let mut effect = DROPEFFECT_LINK;
                drop_target.DragEnter(&data, MK_LBUTTON | keys, title, &mut effect)?;
                drop_target.Drop(&data, keys, title, &mut effect)?;
                if effect != DROPEFFECT_NONE {
                    return Err("目录盒子把系统映射当作目录内容".into());
                }
            }
        }
        if std::fs::read(&path)? != contents {
            return Err("分类拖放改变了工程夹具".into());
        }
        Ok(())
    })();
    cell.borrow_mut().model = saved;
    cell.borrow_mut().sync_boxes(true)?;
    result?;
    println!(
        "{}",
        serde_json::json!({"mixed_shell_mapping":"passed", "complete_selection":true,"cancel_unchanged":true,"unavailable_namespace_atomic_rejection":true,"directory_rejected":true,"fixture_bytes_unchanged":true,"real_desktop_changed":false,"mouse_gesture":"not tested"})
    );
    Ok(())
}

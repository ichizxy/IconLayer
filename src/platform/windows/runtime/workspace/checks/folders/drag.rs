use super::*;
use std::sync::atomic::Ordering;
use windows::Win32::System::Com::IDataObject;
mod opaque;
fn at(m: &Manager, id: GroupId, node: Option<(u64, bool)>) -> AppResult<(IDropTarget, POINTL)> {
    let state = m.boxes.get(&id).ok_or("缺少文件夹测试窗口")?.borrow();
    let (x, y) = if let Some((node, before)) = node {
        let index = state.app.folder_index(node).ok_or("缺少测试节点")?;
        let rect = state
            .view
            .item_rect(&state.app, index - state.view.first_index(&state.app));
        (rect.y..rect.y + rect.height)
            .find_map(|y| {
                (rect.x..rect.x + rect.width).find_map(|x| {
                    state
                        .view
                        .folder_drop_spot(&state.app, x, y)
                        .filter(|s| s.id == node && s.before == before)
                        .map(|_| (x, y))
                })
            })
            .ok_or("没有可达的插入/移入区域")?
    } else {
        (state.view.px(18), state.view.px(16))
    };
    let mut point = POINT { x, y };
    if unsafe { ClientToScreen(state.front, &mut point) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok((
        state
            .drop_registration
            .as_ref()
            .ok_or("OLE 未注册")?
            .target
            .clone(),
        POINTL {
            x: point.x,
            y: point.y,
        },
    ))
}
fn enter(target: &IDropTarget, data: &IDataObject, point: POINTL) -> AppResult<DROPEFFECT> {
    let mut effect = DROPEFFECT_LINK | DROPEFFECT_MOVE | DROPEFFECT_COPY;
    unsafe {
        target.DragEnter(data, MK_LBUTTON, point, &mut effect)?;
    }
    Ok(effect)
}
fn drop_at(target: &IDropTarget, data: &IDataObject, point: POINTL) -> AppResult<DROPEFFECT> {
    let mut effect = DROPEFFECT_LINK | DROPEFFECT_MOVE | DROPEFFECT_COPY;
    unsafe {
        target.Drop(data, MK_LBUTTON, point, &mut effect)?;
    }
    Ok(effect)
}
fn require(ok: bool, message: &str) -> AppResult<()> {
    if !ok {
        return Err(message.into());
    }
    Ok(())
}
pub(super) fn run(
    cell: &RefCell<Manager>,
    root: GroupId,
    child: GroupId,
    grand: GroupId,
) -> AppResult<()> {
    let saved = cell.borrow().model.clone();
    let saved_open = cell.borrow().folder_open.clone();
    let history = std::mem::take(&mut cell.borrow_mut().history);
    let result = (|| -> AppResult<()> {
        let sibling =
            cell.borrow_mut()
                .model
                .create_folder(root, "拖动节点".into(), BoxLayout::default())?;
        cell.borrow_mut().sync_boxes(false)?;
        let port = cell.borrow().port.clone();
        let (target, before) = at(&cell.borrow(), root, Some((child, true)))?;
        let (_, inside) = at(&cell.borrow(), root, Some((child, false)))?;
        let (old_data, old_ticket) = {
            let (scope, data, ticket) = port.begin_folder_drag(sibling)?;
            require(
                port.active_drag().is_none() && !port.native_desktop_drag(),
                "节点拖动泄露为文件/桌面移动",
            )?;
            require(port.begin_folder_drag(child).is_err(), "重复源覆盖活动拖动")?;
            let (foreign, reads) = opaque::create(data.clone());
            require(
                enter(&target, &foreign, before)? == DROPEFFECT_NONE
                    && drop_at(&target, &foreign, before)? == DROPEFFECT_NONE,
                "非活动对象被接受",
            )?;
            require(
                reads.load(Ordering::Acquire) == 0,
                "私有格式读取了未知延迟对象",
            )?;
            require(
                enter(&target, &data, before)? == DROPEFFECT_LINK,
                "插入未选择 LINK",
            )?;
            require(
                cell.borrow().boxes[&root]
                    .borrow()
                    .app
                    .folder_drop_marker
                    .is_some(),
                "没有显示插入标记",
            )?;
            let mut effect = DROPEFFECT_LINK;
            unsafe {
                target.DragOver(MK_LBUTTON, inside, &mut effect)?;
            }
            require(effect == DROPEFFECT_LINK, "移入预览失败")?;
            unsafe {
                target.DragLeave()?;
            }
            require(
                cell.borrow().boxes[&root]
                    .borrow()
                    .app
                    .folder_drop_marker
                    .is_none(),
                "离开留下标记",
            )?;
            require(
                enter(&target, &data, before)? == DROPEFFECT_LINK
                    && drop_at(&target, &data, before)? == DROPEFFECT_LINK,
                "节点插入失败",
            )?;
            require(
                cell.borrow()
                    .model
                    .config()
                    .folder_children(root)
                    .collect::<Vec<_>>()
                    == [sibling, child],
                "节点顺序未提交",
            )?;
            require(port.folder_source_alive(ticket), "成功提交错误取消源")?;
            require(
                drop_at(&target, &data, before)? == DROPEFFECT_NONE,
                "重复 Drop 再次提交",
            )?;
            drop(scope);
            (data, ticket)
        };
        cell.borrow_mut().undo()?;
        require(
            cell.borrow()
                .model
                .config()
                .folder_children(root)
                .collect::<Vec<_>>()
                == [child, sibling],
            "撤销没有恢复节点顺序",
        )?;
        {
            let (scope, data, ticket) = port.begin_folder_drag(sibling)?;
            require(ticket.serial > old_ticket.serial, "重用拖动编号")?;
            require(
                enter(&target, &old_data, before)? == DROPEFFECT_NONE,
                "迟到对象进入新会话",
            )?;
            require(
                enter(&target, &data, inside)? == DROPEFFECT_LINK
                    && drop_at(&target, &data, inside)? == DROPEFFECT_LINK,
                "移入子级失败",
            )?;
            require(
                cell.borrow().model.config().folder_parent(sibling) == Some(child),
                "新父级未提交",
            )?;
            drop(scope);
        }
        cell.borrow_mut().undo()?;
        cell.borrow_mut().open_folder(child)?;
        {
            let (scope, data, _) = port.begin_folder_drag(child)?;
            let (sub, point) = at(&cell.borrow(), child, Some((grand, false)))?;
            require(
                enter(&sub, &data, point)? == DROPEFFECT_NONE
                    && drop_at(&sub, &data, point)? == DROPEFFECT_NONE,
                "接受自身后代形成循环",
            )?;
            let directory = cell.borrow_mut().model.create_group(
                "目录隔离".into(),
                GroupKind::Directory {
                    root: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                        .join("test/fixtures/sample-desktop"),
                },
                BoxLayout::default(),
            )?;
            cell.borrow_mut().sync_boxes(false)?;
            let (dir, point) = at(&cell.borrow(), directory, None)?;
            require(
                enter(&dir, &data, point)? == DROPEFFECT_NONE
                    && drop_at(&dir, &data, point)? == DROPEFFECT_NONE,
                "虚拟节点变成目录文件操作",
            )?;
            drop(scope);
        }
        {
            let (scope, data, ticket) = port.begin_folder_drag(sibling)?;
            cell.borrow_mut()
                .model
                .rename_group(child, "changed".into())?;
            cell.borrow_mut().sync_boxes(false)?;
            cell.borrow_mut().model.rename_group(child, "工作".into())?;
            cell.borrow_mut().sync_boxes(false)?;
            require(!port.folder_source_alive(ticket), "A→B→A 重新激活旧票据")?;
            require(
                enter(&target, &data, before)? == DROPEFFECT_NONE,
                "过期层级仍可投放",
            )?;
            drop(scope);
        }
        {
            let (scope, data, _) = port.begin_folder_drag(sibling)?;
            let state = cell.borrow().boxes[&root].clone();
            let lease = state.borrow().drop_registration.as_ref().unwrap().lease();
            state.borrow_mut().destroy_surfaces();
            host::recover(&state);
            require(
                !lease.valid()
                    && state
                        .borrow()
                        .drop_registration
                        .as_ref()
                        .unwrap()
                        .lease()
                        .valid(),
                "重建复用了旧注册身份",
            )?;
            let (fresh, point) = at(&cell.borrow(), root, Some((child, true)))?;
            require(
                enter(&target, &data, point)? == DROPEFFECT_NONE,
                "旧接收器接受新窗口投放",
            )?;
            require(
                enter(&fresh, &data, point)? == DROPEFFECT_LINK,
                "新接收器拒绝有效会话",
            )?;
            let marker = state.borrow().app.folder_drop_marker;
            let status = state.borrow().app.status.clone();
            unsafe {
                target.DragLeave()?;
            }
            require(
                state.borrow().app.folder_drop_marker == marker
                    && state.borrow().app.status == status,
                "旧回调修改新窗口",
            )?;
            unsafe {
                fresh.DragLeave()?;
            }
            drop(scope);
        }
        Ok(())
    })();
    let mut m = cell.borrow_mut();
    m.model = saved;
    m.folder_open = saved_open;
    m.history = history;
    m.port.queue.borrow_mut().clear();
    m.sync_boxes(true)?;
    result?;
    println!(
        "{}",
        serde_json::json!({"virtual_folder_private_drag_protocol":true,"unknown_data_materializations":0,"stale_session_and_receiver_isolation":true,"physical_file_operations":false})
    );
    Ok(())
}

//! OLE message protocol; object and UI borrows never span native delegation.
use super::*;
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        if output.is_null() {
            return Err(E_POINTER.into());
        }
        let offered = unsafe { *output };
        unsafe {
            *output = DROPEFFECT_NONE;
        }
        self.leave();
        let Some(data) = data.as_ref() else {
            return Ok(());
        };
        let Some(cell) = self.state.upgrade() else {
            return Ok(());
        };
        let (kind, saved_status) = {
            let Ok(state) = cell.try_borrow() else {
                return Ok(());
            };
            (state.group_kind.clone(), state.app.status.clone())
        };
        // Query format only: extracting a delayed-rendering data object is deferred to Drop.
        let accepts_paths = ole::supports_paths(data);
        let accepts_items = ole::supports_items(data);
        let folder = ole::folders::supports(data);
        let folder_ticket = folder
            .then(|| {
                self.context(point)
                    .and_then(|c| c.port.folder_ticket_for(data))
            })
            .flatten();
        let internal = self.context(point).is_some_and(|context| {
            context.desktop.is_some() || context.port.internal_drag(context.id).is_some()
        });
        let directory = if accepts_paths && !internal && !folder {
            match kind {
                Some(GroupKind::Directory { root }) => directory_target(&root).ok(),
                _ => None,
            }
        } else {
            None
        };
        *self.session.borrow_mut() = Some(Session {
            folder,
            folder_ticket,
            offered,
            accepts_items,
            accepts_paths,
            directory: directory.clone(),
            saved_status,
            feedback: String::new(),
        });
        let intent = self.choose(keys, point);
        let mut negotiated = effect(intent);
        if let Some(target) = directory {
            negotiated = offered & (DROPEFFECT_COPY | DROPEFFECT_MOVE);
            // Shell owns collisions, progress, cancellation and move-completion feedback.
            if unsafe { target.DragEnter(data, self.keys(keys, point), *point, &mut negotiated) }
                .is_err()
            {
                negotiated = DROPEFFECT_NONE;
            }
        } else if matches!(intent, DropIntent::Copy | DropIntent::Move) {
            negotiated = DROPEFFECT_NONE;
        }
        unsafe {
            *output = negotiated & effect(intent);
        }
        self.feedback(
            if negotiated == DROPEFFECT_NONE {
                DropIntent::Reject
            } else {
                intent
            },
            point,
        );
        Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        if output.is_null() {
            return Err(E_POINTER.into());
        }
        let intent = self.choose(keys, point);
        let directory = self
            .session
            .borrow()
            .as_ref()
            .and_then(|session| session.directory.clone());
        let mut negotiated = effect(intent);
        if let Some(target) = directory {
            negotiated = self.session.borrow().as_ref().map_or(DROPEFFECT_NONE, |s| {
                s.offered & (DROPEFFECT_COPY | DROPEFFECT_MOVE)
            });
            if unsafe { target.DragOver(self.keys(keys, point), *point, &mut negotiated) }.is_err()
            {
                negotiated = DROPEFFECT_NONE;
            }
        } else if matches!(intent, DropIntent::Copy | DropIntent::Move) {
            negotiated = DROPEFFECT_NONE;
        }
        unsafe {
            *output = negotiated & effect(intent);
        }
        self.feedback(
            if negotiated == DROPEFFECT_NONE {
                DropIntent::Reject
            } else {
                intent
            },
            point,
        );
        Ok(())
    }
    fn DragLeave(&self) -> WinResult<()> {
        self.leave();
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        output: *mut DROPEFFECT,
    ) -> WinResult<()> {
        if output.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *output = DROPEFFECT_NONE;
        }
        let intent = self.choose(keys, point);
        let context = self.context(point);
        let Some(mut session) = self.session.borrow_mut().take() else {
            return Ok(());
        };
        let mut error = None;
        if let (Some(data), Some(context)) = (data.as_ref(), context) {
            let DropContext {
                kind,
                port,
                id,
                before,
                folder_before,
                desktop,
            } = context;
            match intent {
                DropIntent::Map => {
                    if session.folder {
                        let result = session
                            .folder_ticket
                            .ok_or("文件夹会话已结束".into())
                            .and_then(|ticket| {
                                if port.folder_ticket_for(data) != Some(ticket)
                                    || ole::folders::read(data)? != ticket
                                {
                                    return Err("文件夹数据和活动会话不一致".into());
                                }
                                port.folder_drop(ticket, id, folder_before)
                            });
                        match result {
                            Ok(()) => unsafe {
                                *output = DROPEFFECT_LINK;
                            },
                            Err(message) => error = Some(message),
                        }
                    } else {
                        let reorder_only = matches!(kind, GroupKind::Directory { .. })
                            && port.internal_drag(id).is_some();
                        match ole::read_items(data).and_then(|items| match desktop {
                            Some(point) => port.release_drop(&items, point),
                            None => port.map_drop_at(&items, id, before, reorder_only),
                        }) {
                            Ok(()) => unsafe {
                                *output = DROPEFFECT_LINK;
                            },
                            Err(message) => error = Some(message),
                        }
                    }
                }
                DropIntent::Copy | DropIntent::Move => {
                    let all_files = ole::read_items(data).and_then(|items| {
                        if items.iter().all(|item| item.file_path().is_some()) { Ok(()) }
                        else { Err("目录盒子只接收明确的文件复制或移动；含系统项目的选择请放到分类盒子".into()) }
                    });
                    if let Err(message) = all_files {
                        error = Some(message);
                    } else if let Some(target) = session.directory.take() {
                        // Never report MOVE merely because a task was queued. The native
                        // target performs the OLE transfer and its own source feedback.
                        let mut negotiated = effect(intent);
                        match unsafe {
                            target.Drop(data, self.keys(keys, point), *point, &mut negotiated)
                        } {
                            Ok(()) => unsafe {
                                *output = negotiated;
                            },
                            Err(e) => error = Some(e.to_string()),
                        }
                    }
                }
                DropIntent::Reject => {}
            }
            self.status(error.as_deref().unwrap_or(if intent == DropIntent::Reject {
                "未接收拖放"
            } else {
                intent.label()
            }));
        }
        if let Some(target) = session.directory {
            unsafe {
                let _ = target.DragLeave();
            }
        }
        self.clear_folder_marker();
        Ok(())
    }
}

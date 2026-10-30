use super::*;
use crate::application::folder_drag::FolderTicket;
use windows::{
    Win32::System::Com::IDataObject,
    core::{IUnknown, Interface},
};
impl Port {
    pub fn has_folder_source(&self) -> bool {
        matches!(
            self.drag_source.borrow().as_ref(),
            Some(DragSource::Folder {
                committed: false,
                ..
            })
        )
    }
    pub fn begin_folder_drag(
        &self,
        id: GroupId,
    ) -> Result<
        (
            super::super::drop_session::DragScope,
            IDataObject,
            FolderTicket,
        ),
        String,
    > {
        if self.drag_source.borrow().is_some() {
            return Err("已有拖动会话".into());
        }
        let cell = self.manager.upgrade().ok_or("工作区已关闭")?;
        let mut m = cell.try_borrow_mut().map_err(|_| "工作区正在更新")?;
        let Manager {
            folder_tracker,
            model,
            ..
        } = &mut *m;
        if !model.config().folder_path_visible(id) {
            return Err("文件夹已隐藏，不能开始拖动".into());
        }
        let ticket = folder_tracker.issue(model.config(), id)?;
        let object = ole::folders::create(ticket)?;
        *self.drag_source.borrow_mut() = Some(DragSource::Folder {
            ticket,
            committed: false,
            object: object.clone(),
        });
        Ok((
            super::super::drop_session::DragScope(self.clone(), Some(ticket)),
            object,
            ticket,
        ))
    }
    pub fn folder_ticket_for(&self, data: &IDataObject) -> Option<FolderTicket> {
        let (ticket, object) = {
            let source = self.drag_source.try_borrow().ok()?;
            match source.as_ref()? {
                DragSource::Folder {
                    ticket,
                    committed: false,
                    object,
                } => Some((*ticket, object.clone())),
                _ => None,
            }
        }?;
        let a: IUnknown = data.cast().ok()?;
        let b: IUnknown = object.cast().ok()?;
        (a.as_raw() == b.as_raw()).then_some(ticket)
    }
    pub fn folder_source_alive(&self, ticket: FolderTicket) -> bool {
        let source = self.drag_source.borrow();
        let Some(DragSource::Folder {
            ticket: current,
            committed,
            ..
        }) = source.as_ref()
        else {
            return false;
        };
        *current == ticket
            && (*committed
                || self.manager.upgrade().is_some_and(|cell| {
                    cell.try_borrow().is_ok_and(|m| {
                        m.model.config().folder_path_visible(ticket.group)
                            && m.folder_tracker.valid(m.model.config(), ticket)
                    })
                }))
    }
    pub fn folder_can_drop(
        &self,
        ticket: FolderTicket,
        parent: GroupId,
        before: Option<GroupId>,
    ) -> bool {
        if !matches!(self.drag_source.borrow().as_ref(),Some(DragSource::Folder {ticket:current,committed:false,..}) if *current==ticket)
        {
            return false;
        }
        self.manager.upgrade().is_some_and(|cell| {
            cell.try_borrow().is_ok_and(|m| {
                !m.dialog_active
                    && m.model.config().folder_path_visible(ticket.group)
                    && m.model.config().folder_path_visible(parent)
                    && before.is_none_or(|id| {
                        m.model
                            .config()
                            .visible_folder_children(parent)
                            .any(|node| node == id)
                    })
                    && m.folder_tracker.valid(m.model.config(), ticket)
                    && m.model
                        .config()
                        .folder_drop_allowed(ticket.group, parent, before)
                        .is_ok()
            })
        })
    }
    pub fn folder_drop(
        &self,
        ticket: FolderTicket,
        parent: GroupId,
        before_node: Option<GroupId>,
    ) -> Result<(), String> {
        if !self.folder_can_drop(ticket, parent, before_node) {
            return Err("文件夹拖动或目标已改变，未调整层级".into());
        }
        let cell = self.manager.upgrade().ok_or("工作区已关闭")?;
        let mut m = cell.try_borrow_mut().map_err(|_| "工作区正在更新")?;
        m.finish_selection()?;
        m.capture_layouts()?;
        let before = m.model.config().clone();
        let selection = m.selection_snapshot()?;
        m.model
            .reparent_folder(ticket.group, Some(parent), before_node)?;
        if let Some(DragSource::Folder { committed, .. }) = self.drag_source.borrow_mut().as_mut() {
            *committed = true;
        }
        m.record_organization(before, selection);
        if let Err(error) = m.sync_boxes(false) {
            m.report(&error.to_string());
        }
        m.save();
        Ok(())
    }
}

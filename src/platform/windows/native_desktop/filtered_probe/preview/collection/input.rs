use super::*;
use crate::platform::windows::native_desktop::input_site::{Binding, Events};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub(super) struct Session {
    _receiver: window::Receiver,
    binding: Rc<Binding>,
    output: Rc<RefCell<Events>>,
    notifications: Rc<Cell<u32>>,
}
impl Session {
    pub fn new(window: HWND, binding: Binding) -> AppResult<Self> {
        let binding = Rc::new(binding);
        let output = Rc::new(RefCell::new(Events::default()));
        let notifications = Rc::new(Cell::new(0u32));
        let weak = Rc::downgrade(&binding);
        let sink = Rc::downgrade(&output);
        let count = notifications.clone();
        let receiver = window::Receiver::new(
            window,
            Rc::new(move || {
                let (Some(binding), Some(output)) = (weak.upgrade(), sink.upgrade()) else {
                    return;
                };
                count.set(count.get().saturating_add(1));
                let next = binding.drain_current();
                let mut output = output.borrow_mut();
                match next {
                    Ok(next) => {
                        if next.selection.is_some() {
                            output.selection = next.selection;
                        }
                        if next.focused.is_some() {
                            output.focused = next.focused;
                        }
                        if next.error.is_some() {
                            output.error = next.error;
                        }
                        let remaining = 8usize.saturating_sub(output.opens.len());
                        if next.opens.len() > remaining {
                            output.error = Some("预览接收队列已满".into());
                        }
                        output.opens.extend(next.opens.into_iter().take(remaining));
                    }
                    Err(error) => output.error = Some(error.to_string()),
                }
            }),
        )?;
        Ok(Self {
            _receiver: receiver,
            binding,
            output,
            notifications,
        })
    }
    pub fn check(&self, view: &IFolderView) -> AppResult<serde_json::Value> {
        let shell: IShellView = view.cast()?;
        let callback = self.binding.callback()?;
        let choose = |index| -> AppResult<Vec<crate::domain::catalog::ItemTarget>> {
            unsafe {
                view.SelectItem(index, (SVSI_SELECT.0 | SVSI_DESELECTOTHERS.0) as u32)?;
            }
            let data: IDataObject = unsafe { shell.GetItemObject(SVGIO_SELECTION)? };
            Ok(crate::platform::windows::ole::read_items(&data)?)
        };
        let selected = choose(0)?;
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            pump();
            if self.binding.stats().selection_changes > 0
                && self.output.borrow().selection.as_ref() == Some(&selected)
            {
                break;
            }
            if Instant::now() > until {
                return Err("系统视图未向输入桥发送实际选择通知".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if self.binding.stats().service_queries == 0 {
            return Err("ExplorerBrowser 未查询输入宿主服务".into());
        }
        *self.output.borrow_mut() = Events::default();
        let first = choose(0)?;
        unsafe {
            callback.OnDefaultCommand(&shell)?;
        }
        let second = choose(1)?;
        unsafe {
            callback.OnDefaultCommand(&shell)?;
        }
        pump();
        let events = std::mem::take(&mut *self.output.borrow_mut());
        if events.opens != [first, second.clone()]
            || events.selection != Some(second)
            || events.error.is_some()
        {
            return Err("默认命令快照在选择改变后漂移或丢失".into());
        }
        let count = self.notifications.get();
        for _ in 0..100 {
            unsafe {
                callback.OnStateChange(&shell, CDBOSC_SELCHANGE)?;
            }
        }
        pump();
        if self.notifications.get() - count != 1 {
            return Err("原生选择通知未合并为一个消息".into());
        }
        *self.output.borrow_mut() = Events::default();
        for _ in 0..12 {
            unsafe {
                callback.OnDefaultCommand(&shell)?;
            }
        }
        pump();
        let events = std::mem::take(&mut *self.output.borrow_mut());
        if events.opens.len() != 8 || events.error.is_none() {
            return Err("默认命令队列未保持八项上限或缺少错误".into());
        }
        unsafe {
            callback.OnDefaultCommand(&shell)?;
        }
        self.binding.invalidate_pending()?;
        pump();
        if !self.output.borrow().opens.is_empty() {
            return Err("修订后仍交付旧打开请求".into());
        }
        *self.output.borrow_mut() = Events::default();
        let foreign = crate::platform::windows::native_desktop::view()?;
        let rejected = self.binding.stats().rejected_callbacks;
        unsafe {
            callback.OnStateChange(&foreign, CDBOSC_SELCHANGE)?;
            callback.OnDefaultCommand(&foreign)?;
        }
        pump();
        if self.binding.stats().rejected_callbacks - rejected != 2
            || self.output.borrow().selection.is_some()
            || !self.output.borrow().opens.is_empty()
        {
            return Err("输入桥接受了原 Explorer 的外部视图回调".into());
        }
        unsafe {
            callback.OnDefaultCommand(&shell)?;
        }
        self.binding.retire();
        unsafe {
            callback.OnDefaultCommand(&shell)?;
            callback.OnStateChange(&shell, CDBOSC_SELCHANGE)?;
        }
        pump();
        if !self.output.borrow().opens.is_empty()
            || self.output.borrow().selection.is_some()
            || self.output.borrow().error.is_some()
        {
            return Err("关闭输入桥后仍交付回调".into());
        }
        Ok(
            serde_json::json!({"native_selection_callback":true,"service_queries":self.binding.stats().service_queries,"immutable_default_selection_snapshots":true,"coalesced_notifications":true,"bounded_open_queue":8,"revision_and_retirement_cancel_pending":true,"foreign_view_rejected_before_selection_read":true,"native_default_callback_called_directly":true,"physical_key_or_mouse_tested":false,"file_operations":false,"opens_executed":false}),
        )
    }
}

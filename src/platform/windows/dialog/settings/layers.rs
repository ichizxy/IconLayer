//! Only rearranges an owned dialog draft; HWND reordering happens after Save.
use super::*;
use crate::{domain::organizer::GroupId, ui::settings::LayerItem};
pub(super) const FIRST: usize = 1300;
pub(super) struct Layers {
    pub(super) list: HWND,
    items: RefCell<Vec<LayerItem>>,
    defaults: Vec<GroupId>,
    pub(super) buttons: Vec<HWND>,
}
impl Layers {
    pub fn create(
        window: &Window<'_>,
        draft: &SettingsDraft,
        handles: &mut Vec<HWND>,
    ) -> AppResult<Self> {
        handles.push(window.control(
            "STATIC",
            "列表上方的盒子显示在前面。",
            0,
            0,
            [194, 62, 498, 28],
        )?);
        let list = window.control(
            "LISTBOX",
            "",
            LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32 | WS_BORDER | WS_VSCROLL | WS_TABSTOP,
            100,
            [194, 96, 348, 238],
        )?;
        handles.push(list);
        let mut buttons = Vec::new();
        for (index, label) in ["前移一层", "后移一层", "移到最前", "移到最后", "恢复默认"]
            .into_iter()
            .enumerate()
        {
            let button = window.control(
                "BUTTON",
                label,
                BS_PUSHBUTTON as u32 | WS_TABSTOP,
                FIRST + index,
                [556, 96 + index as i32 * 46, 136, 32],
            )?;
            handles.push(button);
            buttons.push(button);
        }
        let result = Self {
            list,
            items: RefCell::new(draft.layers.clone()),
            defaults: draft.layer_defaults.clone(),
            buttons,
        };
        result.refresh(0);
        Ok(result)
    }
    fn refresh(&self, selection: usize) {
        let items = self.items.borrow();
        unsafe {
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
            for item in items.iter() {
                SendMessageW(
                    self.list,
                    LB_ADDSTRING,
                    0,
                    wide(&item.name).as_ptr() as isize,
                );
            }
            if !items.is_empty() {
                SendMessageW(self.list, LB_SETCURSEL, selection.min(items.len() - 1), 0);
            }
            for button in &self.buttons {
                EnableWindow(*button, (!items.is_empty()) as i32);
            }
        }
    }
    pub fn command(&self, id: usize) {
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        if index < 0 {
            return;
        }
        let mut items = self.items.borrow_mut();
        let index = index as usize;
        if index >= items.len() {
            return;
        }
        let mut destination = index;
        match id - FIRST {
            0 => destination = index.saturating_sub(1),
            1 => destination = (index + 1).min(items.len() - 1),
            2 => destination = 0,
            3 => destination = items.len() - 1,
            4 => items.sort_by_key(|item| {
                self.defaults
                    .iter()
                    .position(|id| *id == item.id)
                    .unwrap_or(usize::MAX)
            }),
            _ => return,
        }
        if id - FIRST != 4 {
            let item = items.remove(index);
            items.insert(destination, item);
        }
        drop(items);
        self.refresh(destination);
    }
    pub fn read(&self) -> Vec<LayerItem> {
        self.items.borrow().clone()
    }
}

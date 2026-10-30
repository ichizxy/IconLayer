use super::super::dock::controls::Controls;
use super::*;
use crate::ui::dock::DockItem;
pub(super) const CHOOSE: usize = 1500;
pub(super) const RESET: usize = 1501;
pub(super) struct Docks {
    choose: HWND,
    controls: Controls,
    items: RefCell<Vec<DockItem>>,
    selected: Cell<Option<usize>>,
}
impl Docks {
    pub fn create(
        window: &Window<'_>,
        draft: &SettingsDraft,
        handles: &mut Vec<HWND>,
    ) -> AppResult<Self> {
        let choose = window.control(
            "COMBOBOX",
            "",
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
            CHOOSE,
            [194, 62, 498, 220],
        )?;
        handles.push(choose);
        for item in &draft.docks {
            unsafe {
                SendMessageW(choose, CB_ADDSTRING, 0, wide(&item.name).as_ptr() as isize);
            }
        }
        let controls = Controls::create(window, 194, 102, 498, handles)?;
        handles.push(window.control(
            "BUTTON",
            "恢复 Dock 默认",
            WS_TABSTOP,
            RESET,
            [194, 402, 168, 28],
        )?);
        handles.push(window.control(
            "STATIC",
            "拖动手柄后切为自由位置。",
            0,
            0,
            [376, 406, 316, 24],
        )?);
        let result = Self {
            choose,
            controls,
            items: RefCell::new(draft.docks.clone()),
            selected: Cell::new(None),
        };
        if draft.docks.is_empty() {
            result.controls.write(&Default::default());
            for handle in handles.iter() {
                unsafe {
                    EnableWindow(*handle, 0);
                }
            }
        } else {
            unsafe {
                SendMessageW(choose, CB_SETCURSEL, 0, 0);
            }
            result.select()?;
        }
        Ok(result)
    }
    pub fn enable(&self) {
        self.controls.enable();
    }
    pub fn opacity_changed(&self) {
        self.controls.opacity_changed();
    }
    fn store(&self) -> Result<(), String> {
        if let Some(index) = self.selected.get() {
            self.items.borrow_mut()[index].draft = self.controls.read()?;
        }
        Ok(())
    }
    pub fn select(&self) -> Result<(), String> {
        if let Err(error) = self.store() {
            unsafe {
                if let Some(index) = self.selected.get() {
                    SendMessageW(self.choose, CB_SETCURSEL, index, 0);
                }
            }
            return Err(error);
        }
        let index = unsafe { SendMessageW(self.choose, CB_GETCURSEL, 0, 0) };
        if let Some(item) = self.items.borrow().get(index as usize) {
            self.selected.set(Some(index as usize));
            self.controls.write(&item.draft);
        }
        Ok(())
    }
    pub fn reset(&self) {
        if self.selected.get().is_some() {
            self.controls.write(&crate::ui::dock::DockDraft {
                options: Some(Default::default()),
                ..Default::default()
            });
        }
    }
    pub fn read(&self) -> Result<Vec<DockItem>, String> {
        self.store()?;
        Ok(self.items.borrow().clone())
    }
}

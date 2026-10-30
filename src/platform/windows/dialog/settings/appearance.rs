use super::*;
use crate::ui::appearance::AppearanceDraft;
pub(super) mod checks;
mod controls;
pub(super) const CHOOSE: usize = 1700;
pub(super) const IMPORT: usize = 1705;
pub(super) const EXPORT: usize = 1706;
pub(super) const IMAGE: usize = 1707;
pub(super) struct AppearanceEditor {
    choose: HWND,
    controls: controls::Controls,
    draft: RefCell<AppearanceDraft>,
    selected: Cell<usize>,
    revision: Cell<u64>,
}
impl AppearanceEditor {
    pub fn create(
        window: &Window<'_>,
        draft: &AppearanceDraft,
        handles: &mut Vec<HWND>,
        themes: bool,
    ) -> AppResult<Self> {
        let choose = window.control(
            "COMBOBOX",
            "",
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
            CHOOSE,
            [194, 62, 498, 220],
        )?;
        handles.push(choose);
        unsafe {
            SendMessageW(
                choose,
                CB_ADDSTRING,
                0,
                wide("统一外观（未单独设置的盒子）").as_ptr() as isize,
            );
        }
        for item in &draft.boxes {
            unsafe {
                SendMessageW(choose, CB_ADDSTRING, 0, wide(&item.name).as_ptr() as isize);
            }
        }
        let controls = controls::Controls::create(window, handles)?;
        for (id, label, x, width) in [
            (1701, "深色", 194, 98),
            (1702, "浅色", 302, 98),
            (1703, "继承统一", 410, 126),
            (1704, "统一应用全部", 548, 144),
        ] {
            handles.push(window.control("BUTTON", label, WS_TABSTOP, id, [x, 272, width, 28])?);
        }
        for (id, label, x) in [(IMPORT, "导入主题…", 194), (EXPORT, "导出主题…", 320)] {
            let button = window.control("BUTTON", label, WS_TABSTOP, id, [x, 310, 116, 28])?;
            handles.push(button);
            unsafe {
                EnableWindow(button, themes as i32);
            }
        }
        handles.push(window.control(
            "BUTTON",
            "背景图片…",
            WS_TABSTOP,
            IMAGE,
            [446, 310, 116, 28],
        )?);
        handles.push(window.control("STATIC", "保存后生效", 0, 0, [574, 314, 118, 24])?);
        let selected = draft
            .selected
            .and_then(|id| draft.boxes.iter().position(|b| b.id == id))
            .map_or(0, |i| i + 1);
        unsafe {
            SendMessageW(choose, CB_SETCURSEL, selected, 0);
        }
        let result = Self {
            choose,
            controls,
            draft: RefCell::new(draft.clone()),
            selected: Cell::new(selected),
            revision: Cell::new(0),
        };
        result.write();
        Ok(result)
    }
    fn write(&self) {
        let draft = self.draft.borrow();
        let value = self
            .selected
            .get()
            .checked_sub(1)
            .and_then(|i| draft.boxes.get(i))
            .and_then(|b| b.value.as_ref())
            .unwrap_or(&draft.global);
        self.controls.write(value);
    }
    fn store(&self) -> Result<(), String> {
        let value = self.controls.read()?;
        let mut draft = self.draft.borrow_mut();
        if let Some(index) = self.selected.get().checked_sub(1) {
            let inherited = value == draft.global;
            let item = draft.boxes.get_mut(index).ok_or("外观盒子已失效")?;
            if item.value.is_some() || !inherited {
                item.value = Some(value);
            }
        } else {
            draft.global = value;
        }
        Ok(())
    }
    pub fn select(&self) -> Result<(), String> {
        if let Err(error) = self.store() {
            unsafe {
                SendMessageW(self.choose, CB_SETCURSEL, self.selected.get(), 0);
            }
            return Err(error);
        }
        let index = unsafe { SendMessageW(self.choose, CB_GETCURSEL, 0, 0) };
        if index >= 0 && index as usize <= self.draft.borrow().boxes.len() {
            self.mark_changed();
            self.selected.set(index as usize);
            self.write();
        }
        Ok(())
    }
    pub fn command(&self, id: usize) -> Result<(), String> {
        self.mark_changed();
        match id {
            1701 => self.controls.write(&Default::default()),
            1702 => self
                .controls
                .write(&crate::domain::appearance::Appearance::light()),
            1703 => {
                if let Some(index) = self.selected.get().checked_sub(1) {
                    self.draft.borrow_mut().boxes[index].value = None;
                    self.write();
                }
            }
            1704 => {
                let value = self.controls.read()?;
                let mut draft = self.draft.borrow_mut();
                draft.global = value;
                for item in &mut draft.boxes {
                    item.value = None;
                }
                drop(draft);
                self.write();
            }
            1808 => self.controls.title_changed(),
            _ => {}
        }
        Ok(())
    }
    pub fn read(&self) -> Result<AppearanceDraft, String> {
        self.store()?;
        let mut draft = self.draft.borrow().clone();
        draft.selected = self
            .selected
            .get()
            .checked_sub(1)
            .map(|i| draft.boxes[i].id);
        Ok(draft)
    }
    pub fn current(&self) -> Result<crate::domain::appearance::Appearance, String> {
        self.controls.read()
    }
    pub fn revision(&self) -> u64 {
        self.revision.get()
    }
    pub fn mark_changed(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
    }
    pub fn field_changed(&self, id: usize) {
        self.controls.changed(id);
        self.mark_changed();
    }
    pub fn imported(
        &self,
        appearance: crate::domain::appearance::Appearance,
        expected: u64,
    ) -> Result<(), String> {
        if self.revision.get() != expected {
            return Err("导入期间外观已编辑或切换，请重新导入；已保留当前草稿".into());
        }
        appearance.validate()?;
        let mut draft = self.draft.borrow_mut();
        if let Some(index) = self.selected.get().checked_sub(1) {
            draft.boxes[index].value = Some(appearance.clone());
        } else {
            draft.global = appearance.clone();
        }
        drop(draft);
        self.controls.write(&appearance);
        self.mark_changed();
        Ok(())
    }
}

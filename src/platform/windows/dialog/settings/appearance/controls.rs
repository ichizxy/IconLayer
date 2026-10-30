use super::*;
use crate::domain::appearance::{Appearance, Rgb};
pub(super) struct Controls {
    fields: [HWND; 10],
    original_alpha: Cell<[u8; 2]>,
    edited_alpha: Cell<[bool; 2]>,
    updating: Cell<bool>,
    background: RefCell<Option<crate::domain::background::Background>>,
}
impl Controls {
    pub fn create(window: &Window<'_>, handles: &mut Vec<HWND>) -> AppResult<Self> {
        let mut fields = [null_mut(); 10];
        for (id, label, x, y, width) in [
            (0, "标题颜色", 194, 104, 190),
            (1, "内容颜色", 194, 136, 190),
            (2, "标题文字", 194, 168, 190),
            (3, "内容文字", 444, 168, 248),
            (4, "主题色", 194, 200, 190),
            (5, "标题强度 %", 404, 104, 288),
            (6, "内容强度 %", 404, 136, 288),
            (7, "圆角", 444, 200, 248),
        ] {
            handles.push(window.control("STATIC", label, 0, 0, [x, y + 4, 104, 24])?);
            fields[id] = window.control(
                "EDIT",
                "",
                WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                1800 + id,
                [x + 104, y, width - 104, 26],
            )?;
            handles.push(fields[id]);
            unsafe {
                SendMessageW(fields[id], EM_SETLIMITTEXT, if id <= 4 { 7 } else { 3 }, 0);
            }
        }
        for (id, label, x) in [(8, "显示标题栏", 194), (9, "显示状态栏", 444)] {
            fields[id] = window.control(
                "BUTTON",
                label,
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                1800 + id,
                [x, 240, 248, 28],
            )?;
            handles.push(fields[id]);
        }
        Ok(Self {
            fields,
            original_alpha: Cell::new([255, 255]),
            edited_alpha: Cell::new([false, false]),
            updating: Cell::new(false),
            background: RefCell::new(None),
        })
    }
    pub fn title_changed(&self) {
        unsafe {
            EnableWindow(self.fields[9], checked(self.fields[8]) as i32);
        }
    }
    pub fn write(&self, value: &Appearance) {
        *self.background.borrow_mut() = value.background.clone();
        self.updating.set(true);
        self.edited_alpha.set([false, false]);
        for (id, color) in [
            (0, value.title.color),
            (1, value.body.color),
            (2, value.title_text),
            (3, value.text),
            (4, value.accent),
        ] {
            unsafe {
                SetWindowTextW(self.fields[id], wide(&color.hex()).as_ptr());
            }
        }
        self.original_alpha
            .set([value.title.opacity, value.body.opacity]);
        for (id, number) in [
            (5, (u32::from(value.title.opacity) * 100 + 127) / 255),
            (6, (u32::from(value.body.opacity) * 100 + 127) / 255),
            (7, u32::from(value.corner_radius)),
        ] {
            unsafe {
                SetWindowTextW(self.fields[id], wide(&number.to_string()).as_ptr());
            }
        }
        set_checked(self.fields[8], value.title_visible);
        set_checked(self.fields[9], value.status_visible);
        self.title_changed();
        self.updating.set(false);
    }
    pub fn changed(&self, id: usize) {
        if !self.updating.get() && (1805..=1806).contains(&id) {
            let mut edited = self.edited_alpha.get();
            edited[id - 1805] = true;
            self.edited_alpha.set(edited);
        }
    }
    pub fn read(&self) -> Result<Appearance, String> {
        let number = |id: usize| {
            window::text(self.fields[id])
                .parse::<u16>()
                .map_err(|_| "强度和圆角需要整数".to_string())
        };
        let alpha = |id: usize, original: u8| -> Result<u8, String> {
            let number = number(id)?;
            if number > 100 {
                return Err("底色强度需为 0–100%".into());
            }
            Ok(
                if !self.edited_alpha.get()[id - 5]
                    && u32::from(number) == (u32::from(original) * 100 + 127) / 255
                {
                    original
                } else {
                    ((u32::from(number) * 255 + 50) / 100) as u8
                },
            )
        };
        let mut value = Appearance {
            background: self.background.borrow().clone(),
            ..Default::default()
        };
        value.title.color = Rgb::parse(&window::text(self.fields[0]))?;
        value.body.color = Rgb::parse(&window::text(self.fields[1]))?;
        value.title_text = Rgb::parse(&window::text(self.fields[2]))?;
        value.text = Rgb::parse(&window::text(self.fields[3]))?;
        value.accent = Rgb::parse(&window::text(self.fields[4]))?;
        let previous = self.original_alpha.get();
        value.title.opacity = alpha(5, previous[0])?;
        value.body.opacity = alpha(6, previous[1])?;
        value.corner_radius = u8::try_from(number(7)?).map_err(|_| "圆角需为 0–48")?;
        value.title_visible = checked(self.fields[8]);
        value.status_visible = checked(self.fields[9]);
        value.validate()?;
        Ok(value)
    }
}

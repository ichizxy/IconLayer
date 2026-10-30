use super::*;
use crate::domain::dock::{DockAnchor, DockDirection, DockOptions};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
pub(in crate::platform::windows::dialog) const ENABLE: usize = 1600;
pub(in crate::platform::windows::dialog) struct Controls {
    fields: [HWND; 17],
    original_opacity: Cell<u8>,
    opacity_edited: Cell<bool>,
    updating: Cell<bool>,
}
fn checked(window: HWND) -> bool {
    unsafe { SendMessageW(window, BM_GETCHECK, 0, 0) != 0 }
}
impl Controls {
    pub fn create(
        window: &window::Window<'_>,
        x: i32,
        y: i32,
        width: i32,
        handles: &mut Vec<HWND>,
    ) -> AppResult<Self> {
        let mut fields = [null_mut(); 17];
        let half = (width - 16) / 2;
        for (index, label, col, row) in [
            (0, "启用 Dock", 0, 0),
            (1, "固定位置与大小", 1, 0),
            (8, "显示图标名称", 0, 4),
            (9, "悬停显示名称与路径", 1, 4),
            (10, "单击打开", 0, 5),
            (11, "空白区域穿透", 1, 5),
            (12, "悬停放大", 0, 6),
        ] {
            fields[index] = window.control(
                "BUTTON",
                label,
                BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
                ENABLE + index,
                [x + col * (half + 16), y + row * 32, half, 26],
            )?;
            handles.push(fields[index]);
        }
        for (index, label, col, row) in [
            (2, "停靠", 0, 1),
            (3, "方向", 1, 1),
            (4, "图标", 0, 2),
            (5, "间距", 1, 2),
            (6, "最大长度", 0, 3),
            (7, "不透明度 %", 1, 3),
            (13, "放大 %", 1, 6),
            (14, "影响范围", 0, 7),
            (15, "过渡 ms", 1, 7),
            (16, "名称字号", 0, 8),
        ] {
            let left = x + col * (half + 16);
            let top = y + row * 32;
            handles.push(window.control("STATIC", label, 0, 0, [left, top + 3, 96, 24])?);
            fields[index] = if index <= 3 {
                window.control(
                    "COMBOBOX",
                    "",
                    CBS_DROPDOWNLIST as u32 | WS_TABSTOP | WS_VSCROLL,
                    ENABLE + index,
                    [left + 96, top, half - 96, 180],
                )?
            } else {
                window.control(
                    "EDIT",
                    "",
                    WS_BORDER | WS_TABSTOP | ES_NUMBER as u32 | ES_AUTOHSCROLL as u32,
                    ENABLE + index,
                    [left + 96, top, half - 96, 26],
                )?
            };
            handles.push(fields[index]);
            if index > 3 {
                unsafe {
                    SendMessageW(fields[index], EM_SETLIMITTEXT, 4, 0);
                }
            }
        }
        for anchor in DockAnchor::ALL {
            unsafe {
                SendMessageW(
                    fields[2],
                    CB_ADDSTRING,
                    0,
                    wide(anchor.label()).as_ptr() as isize,
                );
            }
        }
        for label in ["水平", "垂直"] {
            unsafe {
                SendMessageW(fields[3], CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
            }
        }
        Ok(Self {
            fields,
            original_opacity: Cell::new(130),
            opacity_edited: Cell::new(false),
            updating: Cell::new(false),
        })
    }
    pub fn enable(&self) {
        let enabled = checked(self.fields[0]);
        for field in &self.fields[1..] {
            unsafe {
                EnableWindow(*field, enabled as i32);
            }
        }
    }
    pub fn write(&self, draft: &DockDraft) {
        self.updating.set(true);
        self.opacity_edited.set(false);
        self.original_opacity.set(draft.opacity);
        let options = draft.options.clone().unwrap_or_default();
        for (index, value) in [
            (0, draft.options.is_some()),
            (1, draft.locked),
            (8, options.show_names),
            (9, options.tooltips),
            (10, options.single_click),
            (11, draft.pass_blank),
            (12, options.zoom),
        ] {
            unsafe {
                SendMessageW(self.fields[index], BM_SETCHECK, value as usize, 0);
            }
        }
        unsafe {
            SendMessageW(
                self.fields[2],
                CB_SETCURSEL,
                DockAnchor::ALL
                    .iter()
                    .position(|v| *v == options.anchor)
                    .unwrap_or(0),
                0,
            );
            SendMessageW(
                self.fields[3],
                CB_SETCURSEL,
                (options.direction == DockDirection::Vertical) as usize,
                0,
            );
        }
        for (index, value) in [
            (4, u32::from(options.icon_size)),
            (5, u32::from(options.gap)),
            (6, u32::from(options.max_length)),
            (7, (u32::from(draft.opacity) * 100 + 127) / 255),
            (13, u32::from(options.zoom_percent)),
            (14, u32::from(options.influence_radius)),
            (15, u32::from(options.transition_ms)),
            (16, u32::from(options.name_size)),
        ] {
            unsafe {
                SetWindowTextW(self.fields[index], wide(&value.to_string()).as_ptr());
            }
        }
        self.enable();
        self.updating.set(false);
    }
    pub fn opacity_changed(&self) {
        if !self.updating.get() {
            self.opacity_edited.set(true);
        }
    }
    pub fn read(&self) -> Result<DockDraft, String> {
        let number = |index: usize, label: &str| {
            window::text(self.fields[index])
                .parse::<u16>()
                .map_err(|_| format!("{label}需要整数"))
        };
        let percent = number(7, "不透明度")?;
        if percent > 100 {
            return Err("不透明度需为 0–100%".into());
        }
        let options = if checked(self.fields[0]) {
            let anchor = unsafe { SendMessageW(self.fields[2], CB_GETCURSEL, 0, 0) };
            let direction = unsafe { SendMessageW(self.fields[3], CB_GETCURSEL, 0, 0) };
            if !(0..=1).contains(&direction) {
                return Err("请选择 Dock 方向".into());
            }
            let options = DockOptions {
                anchor: *DockAnchor::ALL
                    .get(anchor as usize)
                    .ok_or("请选择停靠位置")?,
                direction: if direction == 0 {
                    DockDirection::Horizontal
                } else {
                    DockDirection::Vertical
                },
                icon_size: number(4, "图标大小")?,
                gap: number(5, "图标间距")?,
                max_length: number(6, "最大长度")?,
                show_names: checked(self.fields[8]),
                tooltips: checked(self.fields[9]),
                single_click: checked(self.fields[10]),
                zoom: checked(self.fields[12]),
                zoom_percent: number(13, "放大倍率")?,
                influence_radius: number(14, "影响范围")?,
                transition_ms: number(15, "过渡时间")?,
                name_size: number(16, "名称字号")?,
            };
            options.validate()?;
            Some(options)
        } else {
            None
        };
        Ok(DockDraft {
            options,
            locked: checked(self.fields[1]),
            opacity: if !self.opacity_edited.get()
                && u32::from(percent) == (u32::from(self.original_opacity.get()) * 100 + 127) / 255
            {
                self.original_opacity.get()
            } else {
                ((u32::from(percent) * 255 + 50) / 100) as u8
            },
            pass_blank: checked(self.fields[11]),
        })
    }
}

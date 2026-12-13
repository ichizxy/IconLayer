//! A single GDI catalog per editor. Native dropdowns keep type-ahead,
//! keyboard navigation and accessibility, and never accept arbitrary paths.
use super::*;
use crate::{
    pixels::Dib,
    text::{LabelFont, MAX_LABEL_PT, MIN_LABEL_PT},
};

pub(super) struct Families {
    names: Vec<String>,
    missing: Option<usize>,
}

// Put common Chinese and Latin families first, but only if installed.
const FIRST: &[&str] = &[
    "微软雅黑",
    "Microsoft YaHei",
    "Microsoft YaHei UI",
    "等线",
    "DengXian",
    "宋体",
    "SimSun",
    "黑体",
    "SimHei",
    "楷体",
    "KaiTi",
    "仿宋",
    "FangSong",
    "Segoe UI",
    "Arial",
    "Calibri",
    "Consolas",
    "Times New Roman",
];

unsafe extern "system" fn collect(
    font: *const LOGFONTW,
    _: *const TEXTMETRICW,
    kind: u32,
    param: LPARAM,
) -> i32 {
    let font = unsafe { &*font };
    if kind & TRUETYPE_FONTTYPE == 0 || font.lfCharSet == SYMBOL_CHARSET {
        return 1;
    }
    let raw = &font.lfFaceName;
    let n = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    let spec = LabelFont {
        family: String::from_utf16(&raw[..n]).ok(),
        points: None,
    };
    if spec.validate().is_ok()
        && let Some(name) = spec.family
        // Some Windows icon fonts advertise a normal Unicode charset.
        && !matches!(name.as_str(), "Segoe Fluent Icons" | "Segoe MDL2 Assets" | "Segoe UI Symbol" | "Segoe UI Emoji")
        && !name.ends_with("Symbols")
    {
        unsafe { &mut *(param.0 as *mut Vec<String>) }.push(name);
    }
    1
}

impl Families {
    pub fn load(saved: Option<&str>) -> AppResult<Self> {
        let dib = Dib::new(1, 1)?;
        let filter = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        let mut names: Vec<String> = vec![];
        // The callback is synchronous and never retains this pointer.
        unsafe {
            EnumFontFamiliesExW(
                dib.dc,
                &filter,
                Some(collect),
                LPARAM((&raw mut names) as isize),
                0,
            );
        }
        names.sort_by_cached_key(|name| {
            let rank = FIRST.iter().position(|f| name == f).unwrap_or(FIRST.len());
            (rank, name.to_lowercase())
        });
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        // Keep the original family when another option is edited while a
        // font is uninstalled. Index 0 explicitly clears the preference.
        let missing = saved
            .filter(|s| !names.iter().any(|n| n.eq_ignore_ascii_case(s)))
            .map(|name| {
                names.push(name.to_owned());
                names.len() - 1
            });
        Ok(Self { names, missing })
    }
}

impl Dialog {
    pub(super) fn font_combo(&self, id: i32, spec: &LabelFont) -> AppResult<()> {
        let combo = self.add(
            WC_COMBOBOX,
            id,
            WS_GROUP | WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        )?;
        let add = |text: &str| -> AppResult<()> {
            let text = HSTRING::from(text);
            if send(combo, CB_ADDSTRING, 0, text.as_ptr() as isize) < 0 {
                return Err("无法创建桌面文字选项".into());
            }
            Ok(())
        };
        add("跟随系统")?;
        let mut selected = 0;
        if id == FAMILY {
            for (i, name) in self.fonts.names.iter().enumerate() {
                if self.fonts.missing == Some(i) {
                    // Put the fallback first: long family names can be
                    // clipped in the closed field on a narrow work area.
                    add(&format!("不可用，跟随系统 · {name}"))?;
                } else {
                    add(name)?;
                }
                if spec
                    .family
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
                {
                    selected = i + 1;
                }
            }
        } else {
            for pt in MIN_LABEL_PT..=MAX_LABEL_PT {
                add(&format!("{pt} pt"))?;
                if spec.points == Some(pt) {
                    selected = usize::from(pt - MIN_LABEL_PT) + 1;
                }
            }
        }
        send(combo, CB_SETCURSEL, selected, 0);
        Ok(())
    }

    pub(super) fn enable_labels(&self, visible: bool) {
        for id in (FAMILY..=PLATE_TITLE).chain(PLAIN..=DARK) {
            let ctrl = child(self.hwnd, id);
            unsafe {
                let _ = EnableWindow(ctrl, visible);
            }
            invalidate(ctrl);
        }
        invalidate(self.hwnd);
    }

    pub(super) fn font_changed(&self, id: i32) -> AppResult<()> {
        let index = send(child(self.hwnd, id), CB_GETCURSEL, 0, 0);
        if index < 0 {
            return Ok(());
        }
        let mut draft = self.draft.borrow_mut();
        let mut next = draft.label_font.clone();
        if id == FAMILY {
            next.family = (index > 0).then(|| self.fonts.names[index as usize - 1].clone());
        } else {
            next.points = (index > 0).then(|| MIN_LABEL_PT + index as u8 - 1);
        }
        if next != draft.label_font {
            self.look.borrow_mut().set_label_font(&next)?;
            draft.label_font = next;
            invalidate(self.hwnd);
        }
        Ok(())
    }
}

//! Native, keyboard-accessible review for an arbitrary number of full paths.
//! A read-only EDIT wraps and scrolls; the default action is always cancel.
use super::*;
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::HSTRING,
};

const DETAILS: i32 = 100;

#[derive(PartialEq, Eq, Debug)]
pub(super) enum Choice {
    Accept,
    Skip,
    Cancel,
}

pub(super) struct Question<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub accept: Option<&'a str>,
    pub skip: bool,
}

// Standard DLGTEMPLATE. The items start on DWORD boundaries, use dialog
// units and inherit the dialog font. No paths go into a template or label.
fn template(q: &Question<'_>) -> Vec<u32> {
    let style =
        (WS_POPUP | WS_CAPTION | WS_SYSMENU).0 | (DS_MODALFRAME | DS_SETFONT | DS_CENTER) as u32;
    let width = 332u16;
    let lines = q
        .text
        .lines()
        .map(|s| s.encode_utf16().count().max(1).div_ceil(45))
        .sum::<usize>();
    let height = 48 + 10 * lines.clamp(4, 17) as u16;
    let mut words = vec![
        style as u16,
        (style >> 16) as u16,
        0,
        0,
        2 + u16::from(q.accept.is_some()) + u16::from(q.skip),
        0,
        0,
        width,
        height,
        0,
        0,
    ];
    words.extend(q.title.encode_utf16().chain([0, 10]));
    words.extend("Segoe UI".encode_utf16().chain([0]));
    let mut item = |class, id, x, y, w, h, extra: i32, caption: &str| {
        if words.len() % 2 != 0 {
            words.push(0);
        }
        let style = (WS_CHILD | WS_VISIBLE | WS_TABSTOP).0 | extra as u32;
        words.extend([
            style as u16,
            (style >> 16) as u16,
            0,
            0,
            x,
            y,
            w,
            h,
            id,
            0xffff,
            class,
        ]);
        words.extend(caption.encode_utf16().chain([0, 0]));
    };
    let y = height - 25;
    item(
        0x80,
        IDCANCEL.0 as u16,
        width - 72,
        y,
        62,
        17,
        BS_DEFPUSHBUTTON,
        if q.accept.is_some() {
            "取消"
        } else {
            "关闭"
        },
    );
    item(
        0x81,
        DETAILS as u16,
        10,
        9,
        width - 20,
        y - 17,
        ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | (WS_VSCROLL | WS_BORDER).0 as i32,
        "",
    );
    if let Some(label) = q.accept {
        item(
            0x80,
            IDYES.0 as u16,
            if q.skip { width - 216 } else { width - 148 },
            y,
            70,
            17,
            BS_PUSHBUTTON,
            label,
        );
    }
    if q.skip {
        item(
            0x80,
            IDNO.0 as u16,
            width - 140,
            y,
            62,
            17,
            BS_PUSHBUTTON,
            "跳过重名项",
        );
    }
    words
        .chunks(2)
        .map(|v| v[0] as u32 | (v.get(1).copied().unwrap_or(0) as u32) << 16)
        .collect()
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                // A failed or truncated list must never turn into consent.
                let text = &*(l.0 as *const HSTRING);
                if SetDlgItemTextW(hwnd, DETAILS, text).is_err()
                    || !GetDlgItem(Some(hwnd), DETAILS)
                        .is_ok_and(|edit| GetWindowTextLengthW(edit) as usize == text.len())
                {
                    let _ = EndDialog(hwnd, -1);
                }
                1
            }
            WM_COMMAND if [IDYES.0, IDNO.0, IDCANCEL.0].contains(&(w.0 as i32)) => {
                let _ = EndDialog(hwnd, w.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

pub(super) fn show(owner: HWND, question: Question<'_>) -> AppResult<Choice> {
    let text = HSTRING::from(question.text);
    let ui = template(&question);
    let result = unsafe {
        DialogBoxIndirectParamW(
            None,
            ui.as_ptr().cast(),
            Some(owner),
            Some(procedure),
            LPARAM((&raw const text) as isize),
        )
    };
    match MESSAGEBOX_RESULT(result as i32) {
        IDYES if question.accept.is_some() => Ok(Choice::Accept),
        IDNO if question.skip => Ok(Choice::Skip),
        IDCANCEL => Ok(Choice::Cancel),
        _ => Err("无法完整显示操作范围".into()),
    }
}

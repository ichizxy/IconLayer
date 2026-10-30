use super::wide;
mod background;
mod backup;
mod checks;
mod dock;
pub(super) use backup::choose as choose_backup;
pub(super) use dock::edit as edit_dock;
mod rules;
mod settings;
mod theme_files;
mod window;
use crate::application::AppResult;
pub(super) use checks::{preview, probe};
pub(super) use rules::edit_rules;
pub(super) use settings::edit_settings;
use std::{
    cell::{Cell, RefCell},
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{
        Controls::{EM_SETLIMITTEXT, EM_SETSEL},
        Input::KeyboardAndMouse::SetFocus,
        Shell::*,
        WindowsAndMessaging::*,
    },
};

struct TextDialog {
    edit: Cell<HWND>,
    result: RefCell<Option<String>>,
    done: Cell<bool>,
}

/// A short modal editor. Its nested loop continues dispatching background worker
/// notifications. State and native controls are destroyed together on this thread.
pub fn text(title: &str, label: &str, initial: &str, limit: usize) -> AppResult<Option<String>> {
    edit_text(title, label, initial, limit, false)
}
pub(super) fn filename(initial: &str, directory: bool) -> AppResult<(Option<String>, bool)> {
    edit_text_selected(
        "重命名文件或目录",
        "完整名称（包含扩展名）：",
        initial,
        255,
        false,
        Some(crate::domain::filename::selection_end(initial, directory)),
    )
}
fn edit_text(
    title: &str,
    label: &str,
    initial: &str,
    limit: usize,
    check: bool,
) -> AppResult<Option<String>> {
    edit_text_selected(title, label, initial, limit, check, None).map(|(text, _)| text)
}
fn edit_text_selected(
    title: &str,
    label: &str,
    initial: &str,
    limit: usize,
    check: bool,
    selection_end: Option<usize>,
) -> AppResult<(Option<String>, bool)> {
    let data = TextDialog {
        edit: Cell::new(null_mut()),
        result: RefCell::new(None),
        done: Cell::new(false),
    };
    let return_focus;
    {
        let window = window::Window::new(
            &data,
            "DesktopOrganizer.TextDialog.v1",
            title,
            440,
            140,
            Some(proc),
        )?;
        window.control("STATIC", label, 0, 3, [16, 12, 406, 24])?;
        let edit = window.control(
            "EDIT",
            initial,
            WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            4,
            [16, 42, 406, 28],
        )?;
        window.control(
            "BUTTON",
            "确定",
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            IDOK as usize,
            [248, 88, 82, 30],
        )?;
        window.control(
            "BUTTON",
            "取消",
            WS_TABSTOP,
            IDCANCEL as usize,
            [340, 88, 82, 30],
        )?;
        data.edit.set(edit);
        unsafe {
            SendMessageW(edit, EM_SETLIMITTEXT, limit, 0);
            SendMessageW(
                edit,
                EM_SETSEL,
                0,
                selection_end.map_or(-1, |end| end as isize),
            );
        }
        if check {
            window.verify_layout()?;
        } else {
            window.run(&data.done, edit)?;
        }
        // Do not reactivate the origin if the user switched to another app.
        return_focus = !check && unsafe { GetForegroundWindow() == window.handle };
    }
    Ok((data.result.into_inner(), return_focus))
}
unsafe extern "system" fn proc(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            SetWindowLongPtrW(
                window,
                GWLP_USERDATA,
                (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
        }
        if message == WM_NCDESTROY {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            return DefWindowProcW(window, message, w, l);
        }
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const TextDialog;
        if pointer.is_null() {
            return DefWindowProcW(window, message, w, l);
        }
        let data = &*pointer;
        match message {
            WM_COMMAND if w as u16 == IDOK as u16 => {
                let mut value =
                    vec![0u16; GetWindowTextLengthW(data.edit.get()).max(0) as usize + 1];
                let length =
                    GetWindowTextW(data.edit.get(), value.as_mut_ptr(), value.len() as i32);
                *data.result.borrow_mut() =
                    Some(String::from_utf16_lossy(&value[..length.max(0) as usize]));
                data.done.set(true);
                return 0;
            }
            WM_COMMAND if w as u16 == IDCANCEL as u16 => {
                data.done.set(true);
                return 0;
            }
            WM_CLOSE => {
                data.done.set(true);
                return 0;
            }
            DM_GETDEFID => return ((DC_HASDEFID as usize) << 16 | IDOK as usize) as isize,
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}

pub fn folder() -> AppResult<Option<PathBuf>> {
    let _context = window::DpiContext::per_monitor();
    // SHBrowseForFolder requires an STA and returns a task-allocator PIDL.
    unsafe {
        let result = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        if result < 0 {
            return Err(format!("目录选择器 COM 初始化失败：{result:#x}").into());
        }
        let title = wide("选择要映射的本地目录（不移动或复制文件）");
        let mut display = [0u16; 260];
        let info = BROWSEINFOW {
            pszDisplayName: display.as_mut_ptr(),
            lpszTitle: title.as_ptr(),
            ulFlags: BIF_RETURNONLYFSDIRS
                | BIF_NEWDIALOGSTYLE
                | BIF_EDITBOX
                | BIF_NONEWFOLDERBUTTON,
            ..zeroed()
        };
        let pidl = SHBrowseForFolderW(&info);
        let answer = if pidl.is_null() {
            Ok(None)
        } else {
            let mut path = vec![0u16; 32768];
            let ok = SHGetPathFromIDListEx(pidl, path.as_mut_ptr(), path.len() as u32, 0);
            CoTaskMemFree(pidl.cast());
            if ok == 0 {
                Err("请选择本地文件系统目录".into())
            } else {
                let length = path.iter().position(|&v| v == 0).unwrap_or(path.len());
                use std::os::windows::ffi::OsStringExt;
                Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
                    &path[..length],
                ))))
            }
        };
        CoUninitialize();
        answer
    }
}

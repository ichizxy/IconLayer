use super::*;
use crate::ui::dock::DockDraft;
pub(super) mod controls;
struct Editor {
    controls: RefCell<Option<controls::Controls>>,
    done: Cell<bool>,
    accepted: Cell<bool>,
    error: Cell<HWND>,
}
pub(in crate::platform::windows) fn edit(
    title: &str,
    draft: DockDraft,
) -> AppResult<Option<DockDraft>> {
    run(title, draft, false)
}
pub(super) fn probe() -> AppResult<()> {
    run(
        "Dock 界面验证",
        DockDraft {
            options: Some(crate::domain::dock::DockOptions {
                zoom: true,
                zoom_percent: 260,
                influence_radius: 225,
                transition_ms: 340,
                name_size: 29,
                ..Default::default()
            }),
            ..Default::default()
        },
        true,
    )
    .map(|_| ())
}
fn run(title: &str, draft: DockDraft, check: bool) -> AppResult<Option<DockDraft>> {
    let editor = Editor {
        controls: RefCell::new(None),
        done: Cell::new(false),
        accepted: Cell::new(false),
        error: Cell::new(null_mut()),
    };
    let window = window::Window::new(
        &editor,
        "DesktopOrganizer.DockSettings.v1",
        title,
        560,
        470,
        Some(procedure),
    )?;
    window.control("STATIC", "Dock", 0, 0, [18, 16, 510, 28])?;
    let controls = controls::Controls::create(&window, 18, 56, 522, &mut Vec::new())?;
    controls.write(&draft);
    *editor.controls.borrow_mut() = Some(controls);
    window.control(
        "STATIC",
        "大小、范围及字号单位为逻辑像素。滚轮浏览超出部分。",
        0,
        0,
        [18, 350, 522, 30],
    )?;
    editor
        .error
        .set(window.control("STATIC", "", 0, 0, [18, 390, 522, 26])?);
    for (id, label, x) in [
        (20, "恢复默认", 18),
        (IDOK as usize, "保存", 350),
        (IDCANCEL as usize, "取消", 446),
    ] {
        window.control(
            "BUTTON",
            label,
            WS_TABSTOP
                | if id == IDOK as usize {
                    BS_DEFPUSHBUTTON as u32
                } else {
                    0
                },
            id,
            [x, 428, 94, 28],
        )?;
    }
    if check {
        // 51% is the nearest integral percentage for the legacy default 130/255.
        let before = editor.controls.borrow().as_ref().unwrap().read()?;
        window.verify_layout()?;
        if editor.controls.borrow().as_ref().unwrap().read() != Ok(before) {
            return Err("Dock DPI 改变了草稿".into());
        }
        let precise = DockDraft {
            options: Some(Default::default()),
            opacity: 1,
            ..Default::default()
        };
        editor.controls.borrow().as_ref().unwrap().write(&precise);
        if editor.controls.borrow().as_ref().unwrap().read() != Ok(precise) {
            return Err("Dock 不透明度未保留原精度".into());
        }
        unsafe {
            SetWindowTextW(
                GetDlgItem(window.handle, controls::ENABLE as i32 + 7),
                wide("0").as_ptr(),
            );
        }
        if editor.controls.borrow().as_ref().unwrap().read()?.opacity != 0 {
            return Err("Dock 显式零不透明度仍保留旧精度".into());
        }
        unsafe {
            SetWindowTextW(
                GetDlgItem(window.handle, controls::ENABLE as i32 + 4),
                wide("0").as_ptr(),
            );
            SendMessageW(window.handle, WM_COMMAND, IDOK as usize, 0);
        }
        if editor.done.get() || editor.accepted.get() || window::text(editor.error.get()).is_empty()
        {
            return Err("Dock 非法设置被保存或没有原因".into());
        }
        unsafe {
            SendMessageW(window.handle, WM_COMMAND, 20, 0);
        }
        if editor.controls.borrow().as_ref().unwrap().read()?.options != Some(Default::default()) {
            return Err("Dock 恢复默认未生效".into());
        }
        unsafe {
            SendMessageW(window.handle, WM_COMMAND, IDCANCEL as usize, 0);
        }
    } else {
        window.run(&editor.done, unsafe {
            GetDlgItem(window.handle, controls::ENABLE as i32)
        })?;
    }
    if editor.accepted.get() {
        Ok(Some(
            editor
                .controls
                .borrow()
                .as_ref()
                .ok_or("Dock 控件未就绪")?
                .read()?,
        ))
    } else {
        Ok(None)
    }
}
unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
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
        let pointer = GetWindowLongPtrW(window, GWLP_USERDATA) as *const Editor;
        if let Some(editor) = pointer.as_ref() {
            if message == WM_CLOSE {
                editor.done.set(true);
                return 0;
            }
            if message == WM_COMMAND {
                if w & 0xffff == controls::ENABLE + 7 && w >> 16 == EN_CHANGE as usize {
                    if let Some(c) = editor.controls.borrow().as_ref() {
                        c.opacity_changed();
                    }
                    return 0;
                }
                match w & 0xffff {
                    id if id == IDCANCEL as usize => {
                        editor.done.set(true);
                        return 0;
                    }
                    id if id == IDOK as usize => {
                        match editor
                            .controls
                            .borrow()
                            .as_ref()
                            .ok_or_else(|| "Dock 控件未就绪".to_string())
                            .and_then(|c| c.read())
                        {
                            Ok(_) => {
                                editor.accepted.set(true);
                                editor.done.set(true);
                            }
                            Err(error) => {
                                SetWindowTextW(editor.error.get(), wide(&error).as_ptr());
                            }
                        }
                        return 0;
                    }
                    controls::ENABLE => {
                        if let Some(c) = editor.controls.borrow().as_ref() {
                            c.enable();
                        }
                        return 0;
                    }
                    20 => {
                        if let Some(c) = editor.controls.borrow().as_ref() {
                            c.write(&DockDraft {
                                options: Some(Default::default()),
                                ..Default::default()
                            });
                        }
                        return 0;
                    }
                    _ => {}
                }
            }
        }
        DefWindowProcW(window, message, w, l)
    }
}

//! Image editor owns its draft and notification; closing it never waits for IO.
use super::*;
use crate::{
    application::{
        background_job::BackgroundJob,
        images::{ImageLibrary, RasterImage},
    },
    domain::background::{Background, ImageFit, ImageId},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
const READY: u32 = WM_APP + 23;
mod checks;
struct Editor {
    value: RefCell<Option<Background>>,
    library: Option<ImageLibrary>,
    job: RefCell<Option<BackgroundJob<(ImageId, RasterImage)>>>,
    fields: Cell<[HWND; 4]>,
    opacity: Cell<u8>,
    edited: Cell<bool>,
    done: Cell<bool>,
    accepted: Cell<bool>,
}
struct Parent(HWND, bool);
impl Drop for Parent {
    fn drop(&mut self) {
        if self.1 {
            unsafe {
                EnableWindow(self.0, 1);
            }
        }
    }
}
impl Editor {
    fn message(&self, value: &str) {
        unsafe {
            SetWindowTextW(self.fields.get()[3], wide(value).as_ptr());
        }
    }
    fn read(&self) -> Result<Option<Background>, String> {
        let Some(mut value) = self.value.borrow().clone() else {
            return Ok(None);
        };
        let fields = self.fields.get();
        let number: u32 = window::text(fields[1])
            .parse()
            .map_err(|_| "图片强度需要整数")?;
        if number > 100 {
            return Err("图片强度需为 0–100%".into());
        }
        value.opacity = if self.edited.get() {
            ((number * 255 + 50) / 100) as u8
        } else {
            self.opacity.get()
        };
        value.fit = match unsafe { SendMessageW(fields[0], CB_GETCURSEL, 0, 0) } {
            0 => ImageFit::Cover,
            1 => ImageFit::Contain,
            2 => ImageFit::Stretch,
            _ => return Err("请选择图片显示方式".into()),
        };
        value.auto_theme = super::settings::checked(fields[2]);
        Ok(Some(value))
    }
    fn busy(&self, window: HWND, busy: bool) {
        for id in [201, 202, IDOK] {
            unsafe {
                EnableWindow(GetDlgItem(window, id), (!busy) as i32);
            }
        }
        if self.library.is_none() {
            unsafe {
                EnableWindow(GetDlgItem(window, 201), 0);
            }
        }
    }
    fn start(&self, window: HWND, path: PathBuf) -> AppResult<()> {
        if self.job.borrow().is_some() {
            return Err("图片仍在加载".into());
        }
        let target = window as usize;
        let job =
            self.library
                .as_ref()
                .ok_or("预览模式不导入图片")?
                .import(path, move || unsafe {
                    PostMessageW(target as HWND, READY, 0, 0);
                })?;
        *self.job.borrow_mut() = Some(job);
        self.busy(window, true);
        self.message("正在后台读取、缩放并保存图片…");
        Ok(())
    }
    fn complete(&self, window: HWND) {
        let result = self.job.borrow().as_ref().and_then(|job| job.take_result());
        let Some(result) = result else {
            return;
        };
        self.job.borrow_mut().take();
        self.busy(window, false);
        match result {
            Ok((asset, image)) => {
                let mut value = self.value.borrow_mut();
                if let Some(value) = value.as_mut() {
                    value.asset = asset;
                } else {
                    *value = Some(Background {
                        asset,
                        fit: ImageFit::Cover,
                        opacity: 255,
                        auto_theme: false,
                    });
                }
                self.message(&format!(
                    "已载入 {}×{}；点击确定后返回外观草稿。",
                    image.width, image.height
                ));
            }
            Err(e) => self.message(&format!("加载失败，已保留原设置：{e}")),
        }
    }
}
pub(super) fn edit(
    owner: HWND,
    value: Option<Background>,
    library: Option<ImageLibrary>,
) -> AppResult<Option<Option<Background>>> {
    let enabled = !owner.is_null() && unsafe { IsWindowEnabled(owner) } != 0;
    let _parent = Parent(owner, enabled);
    if enabled {
        unsafe {
            EnableWindow(owner, 0);
        }
    }
    run(value, library, None)
}
pub(super) fn probe() -> AppResult<()> {
    let fixture = checks::Fixture::new()?;
    run(
        Some(Background {
            asset: ImageId::try_from("0".repeat(48))?,
            fit: ImageFit::Contain,
            opacity: 1,
            auto_theme: true,
        }),
        Some(fixture.library.clone()),
        Some(&fixture),
    )
    .map(|_| ())
}
fn run(
    value: Option<Background>,
    library: Option<ImageLibrary>,
    check: Option<&checks::Fixture>,
) -> AppResult<Option<Option<Background>>> {
    let opacity = value.as_ref().map_or(255, |b| b.opacity);
    let fit = value.as_ref().map_or(ImageFit::Cover, |b| b.fit);
    let auto = value.as_ref().is_some_and(|b| b.auto_theme);
    let editor = Editor {
        value: RefCell::new(value.clone()),
        library,
        job: RefCell::new(None),
        fields: Cell::new([null_mut(); 4]),
        opacity: Cell::new(opacity),
        edited: Cell::new(false),
        done: Cell::new(false),
        accepted: Cell::new(false),
    };
    let window = window::Window::new(
        &editor,
        "DesktopOrganizer.Background.v1",
        "背景图片",
        540,
        330,
        Some(procedure),
    )?;
    window.control("BUTTON", "选择图片…", WS_TABSTOP, 201, [18, 18, 122, 30])?;
    window.control("BUTTON", "移除图片", WS_TABSTOP, 202, [152, 18, 112, 30])?;
    window.control("STATIC", "显示方式", 0, 0, [18, 70, 100, 26])?;
    let choose = window.control(
        "COMBOBOX",
        "",
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP,
        203,
        [126, 66, 390, 160],
    )?;
    for label in ["填充（居中裁剪）", "完整显示（保留底色）", "拉伸"] {
        unsafe {
            SendMessageW(choose, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
        }
    }
    unsafe {
        SendMessageW(
            choose,
            CB_SETCURSEL,
            match fit {
                ImageFit::Cover => 0,
                ImageFit::Contain => 1,
                ImageFit::Stretch => 2,
            },
            0,
        );
    }
    window.control("STATIC", "图片强度 %", 0, 0, [18, 108, 100, 26])?;
    let alpha = window.control(
        "EDIT",
        &((u32::from(opacity) * 100 + 127) / 255).to_string(),
        WS_TABSTOP | WS_BORDER | ES_NUMBER as u32,
        204,
        [126, 104, 90, 26],
    )?;
    let auto_control = window.control(
        "BUTTON",
        "根据图片选择底色、文字和主题色",
        BS_AUTOCHECKBOX as u32 | WS_TABSTOP,
        205,
        [18, 146, 498, 28],
    )?;
    super::settings::set_checked(auto_control, auto);
    window.control("STATIC","PNG / JPEG / BMP，最大 16 MiB。复制到程序资源库，原文件保持不变。\r\n图片覆盖内容区；穿透规则单独设置。自动取色依据图片。",0,0,[18,184,498,56])?;
    let status = window.control(
        "STATIC",
        if value.is_some() {
            "已设置图片"
        } else {
            "未设置图片"
        },
        0,
        0,
        [18, 244, 498, 40],
    )?;
    editor.fields.set([choose, alpha, auto_control, status]);
    // Creating an EDIT with initial text can send EN_CHANGE synchronously.
    // Initialization must not turn a rounded percentage into a user edit.
    editor.edited.set(false);
    for (id, label, x) in [(IDOK, "确定", 324), (IDCANCEL, "取消", 426)] {
        window.control(
            "BUTTON",
            label,
            WS_TABSTOP
                | if id == IDOK {
                    BS_DEFPUSHBUTTON as u32
                } else {
                    0
                },
            id as usize,
            [x, 290, 90, 28],
        )?;
    }
    editor.busy(window.handle, false);
    let running = if let Some(fixture) = check {
        checks::run(&window, &editor, value, fixture)
    } else {
        window.run(&editor.done, choose)
    };
    editor.job.borrow_mut().take();
    running?;
    if editor.accepted.get() {
        Ok(Some(editor.read()?))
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
        if let Some(editor) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Editor).as_ref() {
            if message == READY {
                editor.complete(window);
                return 0;
            }
            if message == WM_CLOSE {
                editor.done.set(true);
                return 0;
            }
            if message == WM_COMMAND {
                match (w & 0xffff) as i32 {
                    201 => {
                        match super::theme_files::image(window)
                            .and_then(|p| p.map_or(Ok(()), |p| editor.start(window, p)))
                        {
                            Ok(()) => {}
                            Err(e) => editor.message(&e.to_string()),
                        };
                        return 0;
                    }
                    202 => {
                        editor.value.borrow_mut().take();
                        editor.message("图片已移除，确定后返回草稿。");
                        return 0;
                    }
                    204 if w >> 16 == EN_CHANGE as usize => {
                        editor.edited.set(true);
                        return 0;
                    }
                    IDOK => {
                        if editor.job.borrow().is_some() {
                            editor.message("图片仍在加载，可取消关闭。");
                        } else {
                            match editor.read() {
                                Ok(_) => {
                                    editor.accepted.set(true);
                                    editor.done.set(true);
                                }
                                Err(e) => editor.message(&e),
                            }
                        }
                        return 0;
                    }
                    IDCANCEL => {
                        editor.done.set(true);
                        return 0;
                    }
                    _ => {}
                }
            }
        }
        DefWindowProcW(window, message, w, l)
    }
}

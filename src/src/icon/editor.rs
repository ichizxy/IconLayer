//! Modal icon cropper on the surface STA. The tray owner stays enabled and
//! the full thread queue is pumped throughout; only explicit actions commit.
use super::{Change, Pending, SIDE, codec};
use crate::{AppResult, pixels::Image, shell::error, text::Font};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::IFileOpenDialog,
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

mod crop;
mod layout;
mod paint;
mod picker;
#[cfg(test)]
mod tests;

use crop::{Crop, Drag};
use layout::{Layout, rect};

const CLASS: PCWSTR = w!("RustIconLayer.IconEditor");
const CANVAS: PCWSTR = w!("RustIconLayer.IconEditor.Crop");
const SAVE: i32 = IDOK.0;
const CANCEL: i32 = IDCANCEL.0;
const SELECT: i32 = 10;
const STAGE: i32 = 11;
const ZOOM: i32 = 12;
const RESET: i32 = 13;
const RESTORE: i32 = 14;
const CLEAN: i32 = 15;
const CONFIRM: i32 = 16;
const NOTICE: i32 = 17;
const CONTROLS: [i32; 10] = [
    SELECT, STAGE, ZOOM, RESET, RESTORE, CLEAN, NOTICE, CONFIRM, SAVE, CANCEL,
];
const PREVIEW: i32 = 20;
const PERCENT: i32 = 21;
const FOOTER: i32 = 22;
// commctrl.h defines TBM_GETPOS as plain WM_USER (not emitted in windows-rs).
const TBM_GETPOS: u32 = WM_USER;

fn invalidate(hwnd: HWND) {
    if !hwnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

fn send(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

struct Dialog<'a> {
    hwnd: HWND,
    check: &'a dyn Fn() -> AppResult<()>,
    layout: Cell<Layout>,
    font: RefCell<Font>,
    customized: bool,
    count: usize,
    prompt: Cell<Option<Prompt>>,
    picked: Cell<bool>,
    restore: Cell<bool>,
    image: RefCell<Image>,
    crop: Cell<Crop>,
    drag: Cell<Option<Drag>>,
    wheel: Cell<i32>,
    picker: RefCell<Option<IFileOpenDialog>>,
    result: RefCell<Option<AppResult<Option<Change>>>>,
}

#[derive(Clone, Copy)]
enum Prompt {
    Manual,
    Full,
}

pub(crate) struct Options<'a> {
    pub custom: bool,
    pub count: usize,
    pub prepare: &'a dyn Fn(Change) -> AppResult<Pending>,
}

#[cfg(test)]
thread_local! {
    static FIXTURE: Cell<Option<(HWND, std::path::PathBuf)>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn choose_fixture(hwnd: HWND, path: std::path::PathBuf) -> AppResult<()> {
    if !crate::check::isolated() || hwnd.is_invalid() {
        return Err("仅隔离检查可预选样本".into());
    }
    FIXTURE.set(Some((hwnd, path)));
    Ok(())
}

pub(crate) fn edit(
    owner: HWND,
    anchor: POINT,
    dpi: u32,
    title: &str,
    current: &Image,
    options: Options<'_>,
    check: &dyn Fn() -> AppResult<()>,
) -> AppResult<Option<(Pending, bool)>> {
    check()?;
    let layout = Layout::monitor(dpi, anchor, None)?;
    let dialog = Dialog::open(
        owner,
        layout,
        title,
        current,
        options.custom,
        options.count,
        check,
    )?;
    // Retain the exact crop while offering cleanup. Neither the edit nor
    // the removal reaches the store until both can be committed together.
    let mut retry = None;
    while let Some(change) = dialog.run(owner)? {
        if matches!(change, Change::Clean) {
            let pending = match dialog.prompt.get() {
                Some(Prompt::Full) => retry.take().ok_or("没有待保存的图标")?,
                Some(Prompt::Manual) => (options.prepare)(change)?,
                None => return Err("清理未确认".into()),
            };
            return Ok(Some((pending, true)));
        }
        let pending = (options.prepare)(change)?;
        if options.count == 0 || !pending.full() {
            return Ok(Some((pending, false)));
        }
        retry = Some(pending);
        dialog.show_prompt(Some(Prompt::Full))?;
    }
    Ok(None)
}

fn font(layout: Layout) -> AppResult<Font> {
    let font = unsafe {
        CreateFontW(
            -layout.px(14),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            w!("Microsoft YaHei UI"),
        )
    };
    if font.is_invalid() {
        return Err("无法创建图标编辑器字体".into());
    }
    Ok(Font(font))
}

impl<'a> Dialog<'a> {
    fn open(
        owner: HWND,
        layout: Layout,
        title: &str,
        current: &Image,
        customized: bool,
        count: usize,
        check: &'a dyn Fn() -> AppResult<()>,
    ) -> AppResult<Box<Self>> {
        if current.w.min(current.h) <= 0
            || current.w.checked_mul(current.h) != Some(current.data.len() as i32)
        {
            return Err("图标预览不可用".into());
        }
        let font = font(layout)?;
        let r = layout.area;
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
            })
            .ok()
            .map_err(error)?;
            let instance = GetModuleHandleW(None).map_err(error)?.into();
            let mut class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: CLASS,
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpfnWndProc: Some(dialog_proc),
                ..Default::default()
            };
            for stage in [false, true] {
                if stage {
                    class.lpszClassName = CANVAS;
                    class.lpfnWndProc = Some(crop::stage_proc);
                    class.hCursor = LoadCursorW(None, IDC_SIZEALL).map_err(error)?;
                }
                if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(error(windows::core::Error::from_thread()));
                }
            }
            let hwnd = CreateWindowExW(
                layout::EXTRA,
                CLASS,
                &HSTRING::from(format!("更改图标 — {title}")),
                layout::STYLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(owner),
                None,
                Some(instance),
                None,
            )
            .map_err(error)?;
            let dialog = Box::new(Self {
                hwnd,
                check,
                customized,
                count,
                prompt: Cell::default(),
                layout: Cell::new(layout),
                font: RefCell::new(font),
                image: RefCell::new(current.clone()),
                crop: Cell::new(Crop::centered(current)),
                picked: Cell::default(),
                restore: Cell::default(),
                drag: Cell::default(),
                wheel: Cell::default(),
                picker: RefCell::default(),
                result: RefCell::default(),
            });
            // Stable until Drop detaches the pointer, including nested Show.
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*dialog as *const Self) as isize);
            for id in CONTROLS {
                let (class, text, style) = match id {
                    SELECT => (WC_BUTTON, w!("选择图片…"), 0),
                    STAGE => (CANVAS, w!("裁剪区域，方向键移动，加减键缩放"), 0),
                    ZOOM => (
                        TRACKBAR_CLASSW,
                        w!("缩放"),
                        TBS_NOTICKS | TBS_TRANSPARENTBKGND,
                    ),
                    RESET => (WC_BUTTON, w!("重置裁剪"), 0),
                    RESTORE => (WC_BUTTON, w!("恢复原图"), 0),
                    CLEAN => (WC_BUTTON, w!("清理旧图标"), 0),
                    CONFIRM => (WC_BUTTON, w!("清理"), 0),
                    NOTICE => (WC_STATIC, w!(""), 0),
                    SAVE => (WC_BUTTON, w!("保存"), BS_DEFPUSHBUTTON as u32),
                    _ => (WC_BUTTON, w!("取消"), 0),
                };
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class,
                    text,
                    WS_CHILD
                        | WS_VISIBLE
                        | if id == NOTICE {
                            WINDOW_STYLE(0)
                        } else {
                            WS_TABSTOP
                        }
                        | WINDOW_STYLE(style),
                    0,
                    0,
                    0,
                    0,
                    Some(hwnd),
                    Some(HMENU(id as _)),
                    Some(instance),
                    None,
                )
                .map_err(error)?;
            }
            send(dialog.child(ZOOM), TBM_SETRANGEMAX, 1, 1000);
            send(dialog.child(ZOOM), TBM_SETPAGESIZE, 0, 30);
            dialog.show_prompt(None)?;
            if SetTimer(Some(hwnd), 1, 250, None) == 0 {
                return Err("无法启动图标编辑器".into());
            }
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            }
            if !crate::check::isolated() {
                let _ = SetForegroundWindow(hwnd);
            }
            let _ = SetFocus(Some(dialog.child(SELECT)));
            let _ = UpdateWindow(hwnd);
            Ok(dialog)
        }
    }

    fn child(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(Some(self.hwnd), id) }.unwrap_or_default()
    }

    fn arrange(&self) -> AppResult<()> {
        let layout = self.layout.get();
        let font = self.font.borrow().0;
        for id in CONTROLS {
            let r = layout.control(id, self.prompt.get(), self.customized);
            let hwnd = self.child(id);
            send(hwnd, WM_SETFONT, font.0 as usize, 0);
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            }
            .map_err(error)?;
        }
        invalidate(self.hwnd);
        invalidate(self.child(STAGE));
        Ok(())
    }

    fn dpi_changed(&self, dpi: u32, suggested: RECT) -> AppResult<()> {
        self.end_drag();
        let layout = Layout::monitor(dpi, POINT::default(), Some(suggested))?;
        let old = self.font.replace(font(layout)?);
        self.layout.set(layout);
        let r = layout.area;
        unsafe {
            SetWindowPos(
                self.hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .map_err(error)?;
        self.arrange()?;
        drop(old);
        Ok(())
    }

    // A system preview may already include a shortcut badge. Never bake it
    // into a new custom image. A previously saved crop is a clean source.
    fn editable(&self) -> bool {
        self.prompt.get().is_none() && !self.restore.get() && (self.customized || self.picked.get())
    }

    fn update(&self, crop: Crop) {
        let tick = crop.slider(&self.image.borrow());
        send(self.child(ZOOM), TBM_SETPOS, 1, tick as isize);
        self.reflect(crop);
    }

    // Leave the trackbar thumb alone during its own scroll notifications.
    // Several ticks share one source pixel at high zoom or for small icons.
    fn reflect(&self, crop: Crop) {
        self.crop.set(crop);
        let dirty = crop != Crop::centered(&self.image.borrow());
        let editing = self.editable();
        let save = self.restore.get() || editing && (self.picked.get() || dirty);
        unsafe {
            let _ = EnableWindow(self.child(STAGE), editing);
            let _ = EnableWindow(self.child(ZOOM), editing);
            let _ = EnableWindow(self.child(RESET), editing && dirty);
            let _ = EnableWindow(self.child(SAVE), save);
            let _ = EnableWindow(self.child(CLEAN), !save);
        }
        invalidate(self.child(STAGE));
        invalidate(self.hwnd);
    }

    fn reset(&self) {
        self.end_drag();
        self.wheel.set(0);
        let next = Crop::centered(&self.image.borrow());
        self.update(next);
    }

    fn restore_mode(&self, restore: bool) -> AppResult<()> {
        self.end_drag();
        self.restore.set(restore);
        unsafe {
            let _ = ShowWindow(
                self.child(CLEAN),
                if self.count > 0 && !restore {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
            let _ = ShowWindow(
                self.child(RESTORE),
                if self.customized && !restore {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
            let _ = EnableWindow(self.child(SELECT), !restore);
            SetWindowTextW(
                self.child(SAVE),
                if restore { w!("恢复") } else { w!("保存") },
            )
            .map_err(error)?;
            SetWindowTextW(
                self.child(CANCEL),
                if restore { w!("返回") } else { w!("取消") },
            )
            .map_err(error)?;
            self.update(self.crop.get());
            if IsWindowVisible(self.hwnd).as_bool() {
                let _ = SetFocus(Some(self.child(if restore { CANCEL } else { RESTORE })));
            }
        }
        Ok(())
    }

    fn show_prompt(&self, prompt: Option<Prompt>) -> AppResult<()> {
        self.end_drag();
        self.prompt.set(prompt);
        self.arrange()?;
        unsafe {
            for id in CONTROLS {
                let visible = if prompt.is_some() {
                    matches!(id, NOTICE | CONFIRM | CANCEL)
                } else {
                    !matches!(id, NOTICE | CONFIRM)
                };
                let _ = ShowWindow(self.child(id), if visible { SW_SHOWNA } else { SW_HIDE });
            }
            if let Some(reason) = prompt {
                let (prefix, action) = match reason {
                    Prompt::Manual => ("", w!("清理")),
                    Prompt::Full => ("自定义图标空间已满。\r\n\r\n", w!("清理并保存")),
                };
                let notice = format!(
                    "{prefix}清理已移出桌面的 {} 个自定义图标？\r\n\r\n不删除文件。移回桌面后将使用默认图标。",
                    self.count
                );
                SetWindowTextW(self.child(NOTICE), &HSTRING::from(notice)).map_err(error)?;
                SetWindowTextW(self.child(CONFIRM), action).map_err(error)?;
                SetWindowTextW(self.child(CANCEL), w!("返回")).map_err(error)?;
                let _ = SetFocus(Some(self.child(CANCEL)));
            } else {
                self.restore_mode(self.restore.get())?;
                if !self.restore.get() && IsWindowVisible(self.hwnd).as_bool() {
                    let _ = SetFocus(Some(self.child(if self.editable() {
                        STAGE
                    } else {
                        SELECT
                    })));
                }
            }
        }
        invalidate(self.hwnd);
        Ok(())
    }

    fn command(&self, id: i32) -> AppResult<()> {
        if self.done() || self.picker.borrow().is_some() {
            return Ok(());
        }
        if self.prompt.get().is_some() {
            match id {
                CANCEL => self.show_prompt(None)?,
                CONFIRM => self.finish(Ok(Some(Change::Clean))),
                _ => {}
            }
            return Ok(());
        }
        match id {
            CLEAN
                if self.count > 0
                    && !self.restore.get()
                    && unsafe { IsWindowEnabled(self.child(CLEAN)) }.as_bool() =>
            {
                self.show_prompt(Some(Prompt::Manual))?
            }
            CANCEL if self.restore.get() => self.restore_mode(false)?,
            CANCEL => self.finish(Ok(None)),
            RESTORE if self.customized => self.restore_mode(true)?,
            SAVE if self.restore.get() => self.finish(Ok(Some(Change::Restore))),
            SAVE if self.editable() && unsafe { IsWindowEnabled(self.child(SAVE)) }.as_bool() => {
                let Crop { left, top, side } = self.crop.get();
                let image = codec::crop(&self.image.borrow(), left, top, side, SIDE)?;
                self.finish(Ok(Some(Change::Replace(image))));
            }
            SELECT if !self.restore.get() => {
                self.end_drag();
                match self.choose() {
                    Ok(Some(image)) => {
                        self.image.replace(image);
                        self.picked.set(true);
                        invalidate(self.child(SELECT));
                        self.reset();
                        unsafe {
                            let _ = SetFocus(Some(self.child(STAGE)));
                        }
                    }
                    Err(e) if !self.done() => unsafe {
                        MessageBoxW(
                            Some(self.hwnd),
                            &HSTRING::from(e),
                            w!("无法使用这张图片"),
                            MB_ICONWARNING | MB_OK,
                        );
                    },
                    _ => {}
                }
            }
            RESET if self.editable() => {
                self.reset();
                unsafe {
                    let _ = SetFocus(Some(self.child(STAGE)));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn done(&self) -> bool {
        self.result.borrow().is_some()
    }

    fn finish(&self, result: AppResult<Option<Change>>) {
        if self.done() {
            return;
        }
        self.result.replace(Some(result));
        unsafe {
            if let Some(picker) = self.picker.take() {
                let _ = picker.Close(ERROR_CANCELLED.to_hresult());
            }
            // A synchronous close can arrive inside GetMessageW.
            let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    fn run(&self, owner: HWND) -> AppResult<Option<Change>> {
        unsafe {
            let mut msg = MSG::default();
            while !self.done() && IsWindow(Some(owner)).as_bool() {
                match GetMessageW(&mut msg, None, 0, 0).0 {
                    -1 => return Err(error(windows::core::Error::from_thread())),
                    0 => {
                        PostQuitMessage(msg.wParam.0 as i32);
                        return Ok(None);
                    }
                    _ => {}
                }
                if msg.hwnd == self.hwnd || IsChild(self.hwnd, msg.hwnd).as_bool() {
                    if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
                        self.command(CANCEL)?;
                        continue;
                    }
                    if msg.message == WM_KEYDOWN
                        && msg.wParam.0 == VK_RETURN.0 as usize
                        && (msg.hwnd == self.child(STAGE) || msg.hwnd == self.child(ZOOM))
                    {
                        self.command(SAVE)?;
                        continue;
                    }
                    if IsDialogMessageW(self.hwnd, &msg).as_bool() {
                        continue;
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if !IsWindow(Some(owner)).as_bool() {
                return Ok(None);
            }
        }
        let result = self.result.take().unwrap_or(Ok(None))?;
        if result.is_some() {
            (self.check)()?;
        }
        Ok(result)
    }
}

impl Drop for Dialog<'_> {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (self as *const Self) as isize {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

// Only called on the owner STA for an HWND created by Dialog::open.
unsafe fn dialog<'a>(hwnd: HWND) -> Option<&'a Dialog<'a>> {
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Dialog<'a>).as_ref() }
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if let Some(d) = dialog(hwnd) {
            let action = match msg {
                WM_CLOSE => {
                    d.finish(Ok(None));
                    Ok(())
                }
                WM_NCDESTROY => {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    d.finish(Ok(None));
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                WM_TIMER if w.0 == 1 => (d.check)(),
                WM_DPICHANGED if l.0 != 0 => {
                    d.dpi_changed((w.0 & 0xffff) as u32, *(l.0 as *const RECT))
                }
                WM_COMMAND if w.0 >> 16 == BN_CLICKED as usize => d.command((w.0 & 0xffff) as i32),
                WM_NOTIFY if l.0 != 0 => {
                    let hdr = &*(l.0 as *const NMHDR);
                    if hdr.code == NM_CUSTOMDRAW && d.button(&*(l.0 as *const NMCUSTOMDRAW)) {
                        return LRESULT(CDRF_SKIPDEFAULT as isize);
                    }
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                WM_MOUSEWHEEL => {
                    d.wheel(w);
                    Ok(())
                }
                WM_HSCROLL if HWND(l.0 as _) == d.child(ZOOM) && d.editable() => {
                    d.end_drag();
                    let tick = send(d.child(ZOOM), TBM_GETPOS, 0, 0) as i32;
                    let next = d.crop.get().at_slider(&d.image.borrow(), tick);
                    d.reflect(next);
                    Ok(())
                }
                WM_ERASEBKGND => return LRESULT(1),
                WM_CTLCOLORSTATIC if HWND(l.0 as _) == d.child(NOTICE) => {
                    SetBkColor(HDC(w.0 as _), COLORREF(GetSysColor(COLOR_WINDOW)));
                    SetTextColor(HDC(w.0 as _), COLORREF(GetSysColor(COLOR_WINDOWTEXT)));
                    return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize);
                }
                WM_PAINT | WM_PRINTCLIENT => return d.paint(hwnd, msg, w),
                _ => return DefWindowProcW(hwnd, msg, w, l),
            };
            if let Err(e) = action {
                d.finish(Err(e));
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

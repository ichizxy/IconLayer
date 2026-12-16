//! A small, ordinary HWND. There is no desktop host, file session, tray,
//! system drop target or persistence behind the sample Desktop.
mod input;
pub(crate) mod lens;
mod rail;
pub(crate) mod sample;
#[cfg(test)]
mod tests;

use crate::{
    AppResult,
    animation::{Spring, motion_enabled},
    model::Point,
    settings::{Design, Preferences, Session, frame, theme},
    shelf::PanelId,
    shell::error,
};
use sample::Stage;
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const FOLD: usize = 2;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(frame::STYLE.0 | WS_MINIMIZEBOX.0);

pub(crate) fn requested(args: &[OsString]) -> AppResult<bool> {
    if !args.iter().any(|arg| arg == "--preview-motion") {
        Ok(false)
    } else if args.len() == 1 {
        Ok(true)
    } else {
        Err("--preview-motion 仅可独立运行".into())
    }
}

pub(crate) fn run() -> AppResult<()> {
    events(Preview::open()?)
}

fn events(window: Box<Preview>) -> AppResult<()> {
    let mut msg = MSG::default();
    unsafe {
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => return Err(error(windows::core::Error::from_thread())),
                0 => return window.failure.take().map_or(Ok(()), Err),
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

struct Preview {
    hwnd: HWND,
    lens: Option<lens::Lens>,
    stage: RefCell<Stage>,
    settings: Session,
    panel: Cell<PanelId>,
    captured: Cell<bool>,
    unpainted_move: Cell<Option<Instant>>,
    wheel: Cell<i32>,
    rail: rail::Rail,
    last: Cell<Option<Instant>>,
    fold: Cell<bool>,
    failure: RefCell<Option<String>>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (self as *const Self) as isize {
                self.stop();
                if let Some(lens) = &self.lens {
                    lens.stop(self.hwnd);
                }
                self.rail.motion.stop();
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn work_area(monitor: HMONITOR) -> AppResult<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as _,
        ..Default::default()
    };
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .ok()
        .map_err(error)?;
    Ok(info.rcWork)
}

fn fit(work: RECT, dpi: u32, suggested: Option<RECT>) -> (RECT, u32) {
    let (w, h) = (work.right - work.left, work.bottom - work.top);
    let scale = (dpi as i32)
        .min(w * 96 / sample::WIDTH)
        .min(h * 96 / (sample::HEIGHT + frame::HEADER))
        .max(36);
    let width = sample::WIDTH * scale / 96;
    let height = sample::HEIGHT * scale / 96 + rail::height(scale as u32);
    // Leave a clear side for the live editor when both windows fit.
    let room = if w >= 2 * width + scale / 4 {
        2 * width + scale / 4
    } else {
        width
    };
    let x = suggested
        .map_or(work.left + (w - room) / 2, |r| r.left)
        .clamp(work.left, (work.right - width).max(work.left));
    let y = suggested
        .map_or(work.top + (h - height) / 2, |r| r.top)
        .clamp(work.top, (work.bottom - height).max(work.top));
    (
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        scale as u32,
    )
}

impl Preview {
    fn open() -> AppResult<Box<Self>> {
        let work =
            work_area(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })?;
        let (r, dpi) = fit(work, unsafe { GetDpiForSystem() }, None);
        Self::create(r, dpi, false)
    }

    fn create(r: RECT, dpi: u32, layered: bool) -> AppResult<Box<Self>> {
        unsafe {
            let class = WNDCLASSW {
                hInstance: GetModuleHandleW(None).map_err(error)?.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).map_err(error)?,
                lpszClassName: w!("RustIconLayer.MotionPreview"),
                lpfnWndProc: Some(preview_proc),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(error(windows::core::Error::from_thread()));
            }
            let stage = Stage::build(dpi, motion_enabled(), layered)?;
            let font = rail::font(dpi)?;
            let panel = Cell::new(stage.desktop.board.frames()[0].id);
            let hwnd = CreateWindowExW(
                if layered {
                    frame::EXTRA | WS_EX_LAYERED
                } else {
                    frame::EXTRA
                },
                class.lpszClassName,
                if layered {
                    w!("壁纸试镜")
                } else {
                    w!("动效预览")
                },
                STYLE,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                None,
                None,
                Some(class.hInstance),
                None,
            )
            .map_err(error)?;
            let window = Box::new(Self {
                hwnd,
                lens: layered.then(|| lens::Lens::new(hwnd)),
                rail: rail::Rail::new(hwnd, &stage, font),
                stage: RefCell::new(stage),
                settings: Session::new(false, false),
                panel,
                captured: Cell::new(false),
                unpainted_move: Cell::default(),
                wheel: Cell::new(0),
                last: Cell::default(),
                fold: Cell::new(false),
                failure: RefCell::default(),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*window as *const Self) as isize);
            if !layered {
                window.rail.create()?;
            }
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
            if layered {
                window.invalidate();
            }
            let _ = UpdateWindow(hwnd);
            Ok(window)
        }
    }

    fn cancel_fold(&self) {
        if self.fold.take() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FOLD);
            }
        }
    }

    fn stop(&self) {
        // A selector may still be moving on the same one-shot clock.
        self.cancel_fold();
        self.last.set(None);
    }

    fn schedule(&self) {
        let delay = if self.rail.changing() {
            Some(Duration::ZERO)
        } else {
            self.stage.borrow().desktop.board.frame_delay()
        };
        let Some(delay) = delay.filter(|_| unsafe {
            IsWindowVisible(self.hwnd).as_bool() && !IsIconic(self.hwnd).as_bool()
        }) else {
            self.rail.settle();
            self.stop();
            return;
        };
        if self.last.get().is_none() {
            self.last.set(Some(Instant::now()));
        }
        if delay.is_zero() {
            self.cancel_fold();
            if self.rail.motion.request() {
                return;
            }
        } else {
            // Deferred auto-fold sleeps rather than continuously sampling.
            let ms = delay.as_millis().max(1) as u32;
            if unsafe { SetTimer(Some(self.hwnd), FOLD, ms, None) } != 0 {
                self.fold.set(true);
                return;
            }
        }
        self.stop();
        self.rail.settle();
        {
            let mut stage = self.stage.borrow_mut();
            stage.desktop.board.set_motion(false);
            stage.desktop.sync_board();
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        unsafe {
            let mut r = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut r);
            r.top = self.rail.height();
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
        }
    }

    // Account for the old target's elapsed time before a reversal. In
    // particular a pending auto-fold must not age a brand new transition.
    fn advance(&self) {
        if let Some(last) = self.last.get() {
            let now = Instant::now();
            self.last.set(Some(now));
            let light = self.rail.advance(now);
            let mut stage = self.stage.borrow_mut();
            let moving = stage.desktop.board.tick(now - last);
            if moving {
                stage.desktop.sync_board();
            }
            if light || moving {
                drop(stage);
                self.invalidate();
            }
        }
    }

    fn paint(&self, dc: HDC) -> AppResult<()> {
        self.rail.paint(dc);
        let mut stage = self.stage.borrow_mut();
        stage.draw(unsafe { GetFocus() } == self.hwnd, self.rail.daylight())?;
        let dib = &stage.canvas.dib;
        unsafe {
            BitBlt(
                dc,
                0,
                self.rail.height(),
                dib.w,
                dib.h,
                Some(dib.dc),
                0,
                0,
                SRCCOPY,
            )
        }
        .map_err(error)
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> AppResult<Option<LRESULT>> {
        unsafe {
            if let Some(lens) = &self.lens
                && let Some(result) = lens.message(self, msg, w, l)?
            {
                return Ok(Some(result));
            }
            if self.rail.motion.message(msg, w) {
                self.advance();
                self.schedule();
                return Ok(Some(LRESULT(0)));
            }
            match msg {
                WM_NCHITTEST => return Ok(Some(self.rail.hit(l))),
                WM_ERASEBKGND => return Ok(Some(LRESULT(1))),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(self.hwnd, &mut ps);
                    self.unpainted_move.set(None);
                    let result = match &self.lens {
                        Some(lens) => lens.paint(self),
                        None => self.paint(dc),
                    };
                    let _ = EndPaint(self.hwnd, &ps);
                    if let Some(lens) = &self.lens {
                        lens.painted();
                    }
                    result?;
                }
                WM_PRINTCLIENT => self.paint(HDC(w.0 as _))?,
                WM_TIMER if w.0 == FOLD && self.fold.get() => {
                    self.advance();
                    self.schedule();
                }
                WM_NOTIFY if l.0 != 0 && (*(l.0 as *const NMHDR)).code == NM_CUSTOMDRAW => {
                    let d = &*(l.0 as *const NMCUSTOMDRAW);
                    if d.dwDrawStage == CDDS_PREPAINT && self.rail.button(d) {
                        return Ok(Some(LRESULT(CDRF_SKIPDEFAULT as _)));
                    }
                    return Ok(None);
                }
                WM_COMMAND if w.0 >> 16 == BN_CLICKED as usize && l.0 != 0 => {
                    self.command((w.0 & 0xffff) as i32, HWND(l.0 as _))?;
                }
                WM_SHOWWINDOW if w.0 == 0 => {
                    self.rail.settle();
                    self.stop();
                }
                WM_SIZE | WM_SHOWWINDOW => {
                    self.schedule();
                    self.invalidate();
                }
                WM_DPICHANGED | WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_SYSCOLORCHANGE
                | WM_THEMECHANGED => {
                    crate::settings::theme::refresh_system_theme();
                    let (dpi, suggested) = if msg == WM_DPICHANGED && l.0 != 0 {
                        ((w.0 & 0xffff) as u32, *(l.0 as *const RECT))
                    } else {
                        let mut r = RECT::default();
                        GetWindowRect(self.hwnd, &mut r).map_err(error)?;
                        (GetDpiForWindow(self.hwnd), r)
                    };
                    let work = work_area(MonitorFromRect(&suggested, MONITOR_DEFAULTTONEAREST))?;
                    let (r, scale) = fit(work, dpi, Some(suggested));
                    self.release();
                    self.stage.borrow_mut().reflow(
                        scale,
                        motion_enabled(),
                        &self.settings.current(),
                        self.lens.is_some(),
                    )?;
                    let contrast = self.stage.borrow().canvas.contrast.is_some();
                    if self.lens.is_some() {
                        self.rail.refresh(scale, contrast)?;
                    } else {
                        self.rail.reflow(scale, contrast)?;
                    }
                    if !IsIconic(self.hwnd).as_bool() {
                        // Keep the grip under the pointer while straddling
                        // two monitors. Clamp only after a display change.
                        let (x, y) = if self.lens.is_some() && msg == WM_DPICHANGED {
                            (suggested.left, suggested.top)
                        } else {
                            (r.left, r.top)
                        };
                        SetWindowPos(
                            self.hwnd,
                            None,
                            x,
                            y,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                        .map_err(error)?;
                    }
                    self.invalidate();
                    self.schedule();
                }
                WM_NCDESTROY => {
                    self.stop();
                    SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                    PostQuitMessage(0);
                    return Ok(None);
                }
                _ => return self.input(msg, w, l),
            }
        }
        Ok(Some(LRESULT(0)))
    }
}

unsafe extern "system" fn preview_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Preview;
        if let Some(window) = ptr.as_ref() {
            match window.message(msg, w, l) {
                Ok(Some(result)) => return result,
                Ok(None) => {}
                Err(e) => {
                    window.failure.replace(Some(e));
                    let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
            }
        }
        DefWindowProcW(hwnd, msg, w, l)
    }
}

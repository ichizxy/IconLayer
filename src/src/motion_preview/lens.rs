//! A floating, session-only projection. No desktop attachment or sampling
//! of the application underneath: only Feed supplies the filtered light.
use super::*;
use crate::{
    model::{Rect, board::Part},
    pixels::Dib,
    render::Wallpaper,
    wallpaper::{Feed, READY},
};
use std::sync::Arc;

mod strip;
use strip::Button;
#[cfg(test)]
mod tests;

const WAIT: usize = 3;

pub(crate) fn requested(args: &[OsString]) -> AppResult<bool> {
    if !args.iter().any(|arg| arg == "--preview-wallpaper") {
        Ok(false)
    } else if args.len() == 1 {
        Ok(true)
    } else {
        Err("--preview-wallpaper 仅可独立运行".into())
    }
}

fn permitted() -> bool {
    !cfg!(test) && !crate::check::isolated() && std::env::var_os("ICON_LAYER_TEST_ROOT").is_none()
}

pub(crate) fn run() -> AppResult<()> {
    if !permitted() {
        return Err("隔离模式下不能启动壁纸试镜".into());
    }
    let work = work_area(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) })?;
    let (r, dpi) = fit(work, unsafe { GetDpiForSystem() }, None);
    events(Preview::create(r, dpi, true)?)
}

fn desktop_bounds() -> Option<Rect> {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        (w > 0 && h > 0).then_some(Rect {
            left,
            top,
            right: left.checked_add(w)?,
            bottom: top.checked_add(h)?,
        })
    }
}

fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Contrast,
    Off,
    Waiting,
    Missing,
    Connected,
    Live,
    Opaque,
}

pub(super) struct Lens {
    enabled: Cell<bool>,
    missing: Cell<bool>,
    feed: Feed,
    frame: RefCell<Option<Arc<Wallpaper>>>,
    region: Cell<Option<Rect>>,
    changed: Cell<Option<Instant>>,
    output: RefCell<Option<Dib>>,
    pressed: Cell<Option<Button>>,
}

impl Lens {
    pub(super) fn new(hwnd: HWND) -> Self {
        Self {
            enabled: Cell::new(true),
            missing: Cell::default(),
            feed: Feed::new(hwnd),
            frame: RefCell::default(),
            region: Cell::default(),
            changed: Cell::default(),
            output: RefCell::default(),
            pressed: Cell::default(),
        }
    }

    pub(super) fn stop(&self, hwnd: HWND) {
        self.feed.sync(None);
        // The watchdog can outlive a failed worker startup.
        unsafe {
            let _ = KillTimer(Some(hwnd), WAIT);
        }
        self.frame.take();
        self.region.set(None);
        self.changed.set(None);
        self.missing.set(false);
    }

    fn connect(&self, hwnd: HWND, watchdog: usize, start: impl FnOnce()) {
        // Never request a frame we cannot withdraw if the provider hangs.
        if watchdog != 0 {
            start();
            if self.feed.active() {
                self.missing.set(false);
                return;
            }
        }
        self.stop(hwnd);
        self.missing.set(true);
    }

    fn receive(&self, frame: Option<Arc<Wallpaper>>, now: Instant) -> bool {
        // Retain even a remote-only update for the next cross-monitor drag.
        let previous = self.frame.replace(frame);
        let current = self.frame.borrow();
        self.missing.set(current.is_none());
        if let (Some(old), Some(new)) = (previous, current.as_ref()) {
            if !self.region.get().is_some_and(|r| new.changed_in(&old, r)) {
                return false;
            }
            self.changed.set(Some(now));
        } else {
            self.changed.set(None);
        }
        true
    }

    fn expire(&self, now: Instant) -> bool {
        if self
            .changed
            .get()
            .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(2))
        {
            self.changed.set(None);
            return true;
        }
        false
    }

    fn toggle(&self, window: &Preview) {
        if window.stage.borrow().canvas.contrast.is_none() {
            if self.enabled.replace(!self.enabled.get()) {
                self.stop(window.hwnd);
            }
            window.invalidate();
        }
    }

    pub(super) fn message(
        &self,
        window: &Preview,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> AppResult<Option<LRESULT>> {
        let hwnd = window.hwnd;
        let dpi = || window.stage.borrow().dpi;
        match msg {
            READY => {
                // Drop the probe borrow before receive replaces the frame.
                let available = self.frame.try_borrow_mut().is_ok();
                if let Some(frame) = self.feed.take(available) {
                    if self.receive(frame, Instant::now()) {
                        window.invalidate();
                    } else {
                        // No WM_PAINT will release this delivery.
                        self.painted();
                    }
                }
            }
            WM_TIMER if w.0 == WAIT => {
                self.feed.retry();
                if self.expire(Instant::now())
                    || self.feed.active()
                        && self.frame.borrow().is_none()
                        && !self.missing.replace(true)
                {
                    window.invalidate();
                }
            }
            WM_MOVE => {
                if self.frame.borrow().is_some() {
                    window.invalidate();
                }
                return Ok(None);
            }
            WM_SHOWWINDOW if w.0 == 0 => {
                self.stop(hwnd);
                return Ok(None);
            }
            WM_SIZE if w.0 == SIZE_MINIMIZED as usize => {
                self.stop(hwnd);
                return Ok(None);
            }
            WM_NCDESTROY | WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                self.stop(hwnd);
                return Ok(None);
            }
            // The layered strip is painted into the submitted DIB. Never
            // forward a print request through the opaque preview path.
            WM_PRINTCLIENT | WM_COMMAND | WM_NOTIFY => {}
            WM_NCHITTEST => {
                let p = input::local(hwnd, l)?;
                let drag = if p.y < window.rail.height() {
                    strip::button(p, dpi()).is_none()
                } else {
                    window
                        .stage
                        .borrow()
                        .desktop
                        .board
                        .hit(window.rail.local(p))
                        .is_some_and(|hit| matches!(hit.part, Part::Grip | Part::Body))
                };
                return Ok(Some(LRESULT(if drag { HTCAPTION } else { HTCLIENT } as _)));
            }
            WM_KEYDOWN if w.0 == VK_SPACE.0 as usize => {
                if l.0 & (1 << 30) == 0 && unsafe { IsWindowEnabled(hwnd) }.as_bool() {
                    self.toggle(window);
                }
            }
            WM_LBUTTONDOWN if let Some(b) = strip::button(input::point(l), dpi()) => {
                self.pressed.set(Some(b));
                unsafe {
                    SetCapture(hwnd);
                }
                window.invalidate();
            }
            WM_LBUTTONUP if let Some(b) = self.pressed.take() => {
                unsafe {
                    let _ = ReleaseCapture();
                }
                if Some(b) == strip::button(input::point(l), dpi()) {
                    match b {
                        Button::Toggle => self.toggle(window),
                        Button::Close => unsafe {
                            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))
                                .map_err(error)?;
                        },
                    }
                }
                window.invalidate();
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_KILLFOCUS => {
                if self.pressed.take().is_some() {
                    window.invalidate();
                }
                return Ok(None);
            }
            _ => return Ok(None),
        }
        Ok(Some(LRESULT(0)))
    }

    pub(super) fn painted(&self) {
        self.feed.painted();
    }

    pub(super) fn paint(&self, window: &Preview) -> AppResult<()> {
        let hwnd = window.hwnd;
        if !visible(hwnd) {
            self.stop(hwnd);
            return Ok(());
        }
        let mut at = POINT {
            x: 0,
            y: window.rail.height(),
        };
        unsafe { ClientToScreen(hwnd, &mut at) }
            .ok()
            .map_err(error)?;
        let mut stage = window.stage.borrow_mut();
        let focused = unsafe { GetFocus() } == hwnd;
        // Resolve panel styles before connecting, including edits that turn
        // the last sampling pane solid or make it transparent.
        stage.draw(focused, 0)?;
        let wants = self.enabled.get() && stage.canvas.wallpaper_bounds().is_some();
        if !wants || !permitted() {
            self.stop(hwnd);
        } else if !self.feed.active() {
            let watchdog = unsafe { SetTimer(Some(hwnd), WAIT, 2000, None) };
            self.connect(hwnd, watchdog, || {
                self.feed.sync(desktop_bounds());
            });
        }
        let state = self.project(&mut stage, at, focused)?;
        let mut buffer = self.output.take();
        let dib = self.compose(window, &mut stage, &mut buffer, state)?;
        let size = SIZE {
            cx: dib.w,
            cy: dib.h,
        };
        drop(stage);
        let blend = BLENDFUNCTION {
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(dib.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
        .map_err(error)?;
        self.output.replace(buffer);
        Ok(())
    }

    fn project(&self, stage: &mut Stage, at: POINT, focused: bool) -> AppResult<State> {
        let available = stage.canvas.wallpaper_bounds();
        let region = available.filter(|_| self.enabled.get()).and_then(|area| {
            Some(Rect {
                left: at.x,
                top: at.y,
                right: at.x.checked_add(area.right)?,
                bottom: at.y.checked_add(area.bottom)?,
            })
        });
        if self.region.replace(region) != region {
            self.changed.set(None);
        }
        let view = region.and_then(|r| self.frame.borrow().as_ref()?.viewport(r));
        let state = if stage.canvas.contrast.is_some() {
            State::Contrast
        } else if !self.enabled.get() {
            State::Off
        } else if available.is_none() {
            State::Opaque
        } else if view.is_some() {
            if self.changed.get().is_some() {
                State::Live
            } else {
                State::Connected
            }
        } else if self.missing.get() {
            State::Missing
        } else {
            State::Waiting
        };
        if stage.canvas.set_wallpaper(view) {
            stage.draw(focused, 0)?;
        }
        Ok(state)
    }

    fn compose<'a>(
        &self,
        window: &Preview,
        stage: &mut Stage,
        output: &'a mut Option<Dib>,
        state: State,
    ) -> AppResult<&'a mut Dib> {
        let src = &mut stage.canvas.dib;
        let h = window.rail.height();
        if output
            .as_ref()
            .is_none_or(|old| old.w != src.w || old.h != src.h + h)
        {
            *output = Some(Dib::new(src.w, src.h + h)?);
        }
        let dib = output.as_mut().unwrap();
        strip::paint(
            dib,
            &window.rail.face.borrow(),
            stage.dpi,
            state,
            self.pressed.get(),
        );
        let offset = (src.w * h) as usize;
        // Only real material should intercept a click. Canvas otherwise
        // reserves alpha=1 for desktop marquee selection on blank pixels.
        for (d, &s) in dib.pixels()[offset..].iter_mut().zip(src.pixels().iter()) {
            *d = if s == 0x01000000 { 0 } else { s };
        }
        Ok(dib)
    }
}

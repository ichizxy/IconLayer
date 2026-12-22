use super::*;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::HSTRING,
};

/// Only the STA handles the owner, its operation lease and the Shell UI.
/// Latch cancellation even if the underlying lease subsequently recovers.
pub(in crate::operations) struct Progress<'a> {
    pub owner: Option<HWND>,
    check: &'a dyn Fn() -> HostResult<()>,
    stopped: Cell<bool>,
    started: Instant,
    last: Cell<Instant>,
    dialog: RefCell<Option<IProgressDialog>>,
}

impl<'a> Progress<'a> {
    pub fn new(owner: Option<HWND>, check: &'a dyn Fn() -> HostResult<()>) -> Self {
        let started = Instant::now();
        Self {
            owner,
            check,
            stopped: Cell::new(false),
            started,
            last: Cell::new(started),
            dialog: RefCell::new(None),
        }
    }

    pub fn stopped(&self) -> bool {
        self.stopped.get()
    }

    pub fn check(&self) -> HostResult<()> {
        if self.stopped()
            || self
                .dialog
                .borrow()
                .as_ref()
                .is_some_and(|ui| unsafe { ui.HasUserCancelled() }.as_bool())
        {
            self.stopped.set(true);
            return Err("操作已取消".into());
        }
        (self.check)().inspect_err(|_| self.stopped.set(true))
    }

    pub fn pause(&self) {
        if let Some(ui) = self.dialog.take() {
            let _ = unsafe { ui.StopProgressDialog() };
        }
    }

    pub fn tick(&self, phase: &str, name: &Path, done: u64, total: u64) -> AppResult<()> {
        self.update(phase, name, done, total)
            .inspect_err(|_| self.stopped.set(true))
    }

    fn update(&self, phase: &str, name: &Path, done: u64, total: u64) -> AppResult<()> {
        if self.last.get().elapsed() < Duration::from_millis(65) {
            return Ok(());
        }
        self.last.set(Instant::now());
        if let Some(owner) = self.owner {
            unsafe {
                // Continue servicing the guard, quit and clipboard-change
                // notifications while scanning or waiting for CopyFileEx.
                for _ in 0..32 {
                    let mut msg = MSG::default();
                    if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        break;
                    }
                    if msg.message == WM_QUIT {
                        PostQuitMessage(msg.wParam.0 as i32);
                        self.stopped.set(true);
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                self.check()?;
                if self.started.elapsed() >= Duration::from_millis(250) {
                    if self.dialog.borrow().is_none() {
                        let ui: IProgressDialog =
                            CoCreateInstance(&CLSID_ProgressDialog, None, CLSCTX_INPROC_SERVER)
                                .map_err(crate::shell::error)?;
                        ui.StartProgressDialog(
                            Some(owner),
                            None,
                            PROGDLG_MODAL | PROGDLG_NOTIME,
                            None,
                        )
                        .map_err(crate::shell::error)?;
                        self.dialog.replace(Some(ui));
                    }
                    let ui = self.dialog.borrow();
                    let ui = ui.as_ref().unwrap();
                    ui.SetTitle(&HSTRING::from("粘贴"))
                        .map_err(crate::shell::error)?;
                    let line = if total == 0 {
                        format!("{phase} · {done} 项")
                    } else {
                        phase.to_string()
                    };
                    ui.SetLine(1, &HSTRING::from(line), false, None)
                        .map_err(crate::shell::error)?;
                    ui.SetLine(2, &HSTRING::from(name.as_os_str()), true, None)
                        .map_err(crate::shell::error)?;
                    ui.SetProgress64(if total > 0 { done } else { 0 }, total.max(1))
                        .map_err(crate::shell::error)?;
                }
            }
        }
        self.check().map_err(Into::into)
    }
}

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        self.pause();
    }
}

#[test]
fn native_cancel_latches() -> AppResult<()> {
    use windows::{
        Win32::System::{Ole::IOleWindow, Threading::GetCurrentProcessId},
        core::Interface,
    };
    crate::check::menus::process::private_test(|| {
        let job = Progress::new(Some(HWND::default()), &|| Ok(()));
        std::thread::sleep(Duration::from_millis(275));
        job.tick("正在复制", Path::new("sample"), 16, 32)?;
        let dialog: IOleWindow = job
            .dialog
            .borrow()
            .as_ref()
            .unwrap()
            .cast()
            .map_err(crate::shell::error)?;
        unsafe {
            let hwnd = dialog.GetWindow().map_err(crate::shell::error)?;
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            assert_eq!(pid, GetCurrentProcessId());
            // The Shell may implement Cancel as a DirectUI element, not
            // an IDCANCEL child HWND. Close only our own progress window.
            SendMessageW(hwnd, WM_CLOSE, None, None);
        }
        for _ in 0..50 {
            if job.check().is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(job.check().is_err());
        job.pause();
        assert!(job.stopped() && job.check().is_err());
        Ok(())
    })
}

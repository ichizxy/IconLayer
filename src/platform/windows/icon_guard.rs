//! A separate, idle-blocking process owns the recovery obligation. Its private
//! stdin pipe closes even when the organizer is terminated without running Drop.
//! All cross-process ShowWindow calls execute here, never on the box UI thread.
use super::{desktop_icons::SystemIcons, instance::Instance};
use crate::application::{AppResult, ports::DesktopIcons};
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    time::Duration,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
mod checks;
pub(super) use checks::{probe, probe_parent};

const HIDE_ORIGINALLY_HIDDEN: u8 = 0;
const HIDE_ORIGINALLY_VISIBLE: u8 = 1;
const RESTORE: u8 = 2;
const VISIBLE: u8 = 3;
const RESTORE_HIDDEN: u8 = 4;
const RESTORE_VISIBLE: u8 = 5;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

struct Request {
    command: u8,
    reply: SyncSender<Result<bool, String>>,
}

pub(super) struct GuardedIcons {
    requests: Option<SyncSender<Request>>,
    failed: Arc<AtomicBool>,
    finished: mpsc::Receiver<()>,
    process_id: u32,
}
impl GuardedIcons {
    pub(super) fn start() -> AppResult<Self> {
        Self::start_with(None)
    }
    pub(super) fn start_restore(original: bool) -> AppResult<Self> {
        Self::start_with(Some(original))
    }
    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    fn start_with(original: Option<bool>) -> AppResult<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .args(match original {
                Some(true) => vec!["--internal-icon-guard-restore", "visible"],
                Some(false) => vec!["--internal-icon-guard-restore", "hidden"],
                None => vec!["--internal-icon-guard"],
            })
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let mut input = child.stdin.take().ok_or("图标恢复管道创建失败")?;
        let mut output = child.stdout.take().ok_or("图标恢复管道创建失败")?;
        let process_id = child.id();
        let (requests, receiver) = mpsc::sync_channel::<Request>(1);
        let (ready, wait_ready) = mpsc::sync_channel(1);
        let (finished, wait_finished) = mpsc::sync_channel(1);
        let failed = Arc::new(AtomicBool::new(false));
        let stopped = failed.clone();
        std::thread::Builder::new()
            .name("desktop-icon-bridge".into())
            .spawn(move || {
                // This thread alone owns the pipe ends and child process handle.
                // Never join it from the UI: Explorer might be hung in ShowWindow.
                let initial = response(&mut output);
                let connected = matches!(initial, Ok(Some(true)));
                let _ = ready.send(initial);
                if connected {
                    while let Ok(request) = receiver.recv() {
                        if stopped.load(Ordering::Acquire) {
                            break;
                        }
                        let result = input
                            .write_all(&[request.command])
                            .map_err(|e| e.to_string())
                            .and_then(|()| response(&mut output));
                        let disconnected = result.is_err();
                        let result = result.and_then(|value| {
                            value.ok_or_else(|| "系统图标操作未完成，Explorer 可能暂不可用".into())
                        });
                        let _ = request.reply.send(result);
                        if disconnected || stopped.load(Ordering::Acquire) {
                            break;
                        }
                    }
                }
                // EOF requests recovery even when normal restoration was interrupted.
                drop(input);
                drop(output);
                let _ = child.wait();
                stopped.store(true, Ordering::Release);
                let _ = finished.send(());
            })?;
        let guard = Self {
            requests: Some(requests),
            failed,
            finished: wait_finished,
            process_id,
        };
        match wait_ready.recv_timeout(RESPONSE_TIMEOUT) {
            Ok(Ok(Some(true))) => Ok(guard),
            Ok(Err(error)) => Err(error.into()),
            Ok(_) => Err("图标恢复进程握手无效".into()),
            Err(_) => Err("图标恢复进程启动超时；未启用整理".into()),
        }
    }

    fn request(&self, command: u8) -> AppResult<bool> {
        if self.failed.load(Ordering::Acquire) {
            return Err("图标恢复连接不可用，请退出后重试".into());
        }
        let (reply, result) = mpsc::sync_channel(1);
        self.requests
            .as_ref()
            .ok_or("图标恢复服务已关闭")?
            .try_send(Request { command, reply })
            .map_err(|_| "图标恢复服务忙或已关闭")?;
        match result.recv_timeout(RESPONSE_TIMEOUT) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(error.into()),
            Err(_) => {
                // Once a call times out, never accept another hide. The bridge
                // closes its pipe as soon as that call returns, causing recovery.
                self.failed.store(true, Ordering::Release);
                Err("图标操作超时，已停止启用整理；恢复进程会在 Explorer 响应后恢复原图标".into())
            }
        }
    }
}
impl DesktopIcons for GuardedIcons {
    fn healthy(&self) -> bool {
        !self.failed()
    }
    fn visible(&self) -> AppResult<bool> {
        self.request(VISIBLE)
    }
    fn hide(&mut self, original: bool) -> AppResult<()> {
        self.request(if original {
            HIDE_ORIGINALLY_VISIBLE
        } else {
            HIDE_ORIGINALLY_HIDDEN
        })?;
        Ok(())
    }
    fn restore(&mut self, original: bool) -> AppResult<()> {
        self.request(if original {
            RESTORE_VISIBLE
        } else {
            RESTORE_HIDDEN
        })?;
        Ok(())
    }
}
impl Drop for GuardedIcons {
    fn drop(&mut self) {
        self.failed.store(true, Ordering::Release);
        // Normal exit waits briefly for the process handle/mutex to be released.
        // A hung Explorer must never turn this into an unbounded UI-thread join.
        self.requests.take();
        let _ = self.finished.recv_timeout(RESPONSE_TIMEOUT);
    }
}

fn response(reader: &mut impl Read) -> Result<Option<bool>, String> {
    let mut bytes = [0; 2];
    reader
        .read_exact(&mut bytes)
        .map_err(|e| format!("图标恢复管道：{e}"))?;
    match bytes {
        [0, value @ 0..=1] => Ok(Some(value != 0)),
        [1, 0] => Ok(None),
        _ => Err("图标恢复协议响应无效".into()),
    }
}

#[derive(Default)]
struct RecoveryState {
    original: Option<bool>,
}
impl RecoveryState {
    fn execute(&mut self, command: u8, icons: &mut dyn DesktopIcons) -> AppResult<bool> {
        match command {
            RESTORE_HIDDEN | RESTORE_VISIBLE => {
                let original = command == RESTORE_VISIBLE;
                if self.original.is_some_and(|value| value != original) {
                    return Err("恢复状态与已捕获原值不一致".into());
                }
                self.original = Some(original);
                self.restore(icons)?;
                Ok(original)
            }
            HIDE_ORIGINALLY_HIDDEN | HIDE_ORIGINALLY_VISIBLE => {
                let original = command == HIDE_ORIGINALLY_VISIBLE;
                if self.original.is_some_and(|saved| saved != original) {
                    return Err("恢复区间尚未结束，不能覆盖原图标状态".into());
                }
                // Record before attempting the change, including a partially
                // completed or failed native call.
                self.original = Some(original);
                icons.hide(original)?;
                Ok(false)
            }
            RESTORE => {
                self.restore(icons)?;
                Ok(false)
            }
            VISIBLE => icons.visible(),
            _ => Err("图标恢复命令无效".into()),
        }
    }
    fn restore(&mut self, icons: &mut dyn DesktopIcons) -> AppResult<()> {
        if let Some(original) = self.original {
            icons.restore(original)?;
            self.original = None;
        }
        Ok(())
    }
}

/// Only the private child mode enters here. Holding the existing instance mutex
/// until restoration finishes prevents a replacement organizer racing recovery.
pub(super) fn run() -> AppResult<()> {
    run_with(None)
}
pub(super) fn run_restore(original: bool) -> AppResult<()> {
    run_with(Some(original))
}
fn run_with(original: Option<bool>) -> AppResult<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    // Accidental direct command-line use must not retain the instance lock.
    // Only anonymous-pipe I/O created by the launcher is supported here.
    if unsafe { GetFileType(std::io::stdin().as_raw_handle()) } != FILE_TYPE_PIPE
        || unsafe { GetFileType(std::io::stdout().as_raw_handle()) } != FILE_TYPE_PIPE
    {
        return Err("图标恢复辅助模式需要专用管道".into());
    }
    let _instance = Instance::retain()?;
    let mut state = RecoveryState { original };
    let mut icons = SystemIcons;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let result = (|| -> AppResult<()> {
        output.write_all(&[0, 1])?;
        output.flush()?;
        loop {
            let mut command = [0];
            match input.read_exact(&mut command) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(error) => return Err(error.into()),
            }
            let reply = match state.execute(command[0], &mut icons) {
                Ok(value) => [0, u8::from(value)],
                Err(error) => {
                    // The parent's console may already be gone. A diagnostic
                    // write failure must not panic before restoration runs.
                    let _ = writeln!(std::io::stderr(), "图标恢复辅助进程：{error}");
                    [1, 0]
                }
            };
            output.write_all(&reply)?;
            output.flush()?;
        }
        Ok(())
    })();
    // A short recovery-only retry window handles a temporarily missing desktop.
    // There are no retries or timers while the parent is running normally.
    let mut restored = state.restore(&mut icons);
    for _ in 0..20 {
        if restored.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
        restored = state.restore(&mut icons);
    }
    restored?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Icons {
        shown: bool,
        fail: bool,
    }
    impl DesktopIcons for Icons {
        fn visible(&self) -> AppResult<bool> {
            Ok(self.shown)
        }
        fn hide(&mut self, _: bool) -> AppResult<()> {
            self.shown = false;
            Ok(())
        }
        fn restore(&mut self, original: bool) -> AppResult<()> {
            if self.fail {
                return Err("unavailable".into());
            }
            self.shown = original;
            Ok(())
        }
    }
    #[test]
    fn recovery_preserves_original_across_repeated_hide_and_retries() {
        for original in [false, true] {
            let mut icons = Icons {
                shown: original,
                fail: false,
            };
            let mut state = RecoveryState::default();
            state.execute(u8::from(original), &mut icons).unwrap();
            icons.shown = true; // host recreated
            state.execute(u8::from(original), &mut icons).unwrap();
            assert!(!icons.shown);
            assert!(state.execute(u8::from(!original), &mut icons).is_err());
            icons.fail = true;
            assert!(state.restore(&mut icons).is_err());
            assert_eq!(state.original, Some(original));
            icons.fail = false;
            state.restore(&mut icons).unwrap();
            assert_eq!(icons.shown, original);
            icons.shown = !original; // user changes preference after disabling
            state.restore(&mut icons).unwrap();
            assert_eq!(icons.shown, !original); // disarmed, never overwrite it
        }
    }
    #[test]
    fn explicit_restore_rejects_mismatch_and_preserves_obligation_after_failure() {
        for original in [false, true] {
            let mut icons = Icons {
                shown: original,
                fail: false,
            };
            let mut state = RecoveryState::default();
            state.execute(u8::from(original), &mut icons).unwrap();
            let restore = if original {
                RESTORE_VISIBLE
            } else {
                RESTORE_HIDDEN
            };
            let opposite = if original {
                RESTORE_HIDDEN
            } else {
                RESTORE_VISIBLE
            };
            assert!(state.execute(opposite, &mut icons).is_err());
            assert!(!icons.shown);
            assert_eq!(state.original, Some(original));
            icons.fail = true;
            assert!(state.execute(restore, &mut icons).is_err());
            assert_eq!(state.original, Some(original));
            icons.fail = false;
            state.execute(restore, &mut icons).unwrap();
            assert_eq!(icons.shown, original);
            assert_eq!(state.original, None);
        }
    }
    #[test]
    fn fresh_restore_bridge_is_armed_before_commands_or_parent_disconnect() {
        for original in [false, true] {
            let mut icons = Icons {
                shown: !original,
                fail: false,
            };
            let mut state = RecoveryState {
                original: Some(original),
            };
            state.restore(&mut icons).unwrap();
            assert_eq!(icons.shown, original);
            assert_eq!(state.original, None);
            icons.shown = !original;
            state
                .execute(
                    if original {
                        RESTORE_VISIBLE
                    } else {
                        RESTORE_HIDDEN
                    },
                    &mut icons,
                )
                .unwrap();
            assert_eq!(icons.shown, original);
        }
    }
    #[test]
    fn read_only_and_invalid_commands_never_arm_or_change_icons() {
        let mut icons = Icons {
            shown: true,
            fail: false,
        };
        let mut state = RecoveryState::default();
        assert!(state.execute(VISIBLE, &mut icons).unwrap());
        assert!(state.execute(255, &mut icons).is_err());
        state.restore(&mut icons).unwrap();
        assert!(icons.shown);
        assert!(state.original.is_none());
        assert!(response(&mut &[0, 2][..]).is_err());
        assert!(response(&mut &[0][..]).is_err());
    }
}

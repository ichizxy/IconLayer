//! Explicit native diagnostics. Only terminates child processes created here;
//! does not restart Explorer, change registry preferences or touch desktop files.
use super::*;
use crate::application::desktop_session::DesktopSession;
use std::{os::windows::io::AsRawHandle, process::Child};
use windows_sys::Win32::{Foundation::*, System::Threading::*};

pub(in crate::platform::windows) fn probe_parent() -> AppResult<()> {
    let _instance = Instance::retain()?; // diagnostic coordinator holds it
    let icons = GuardedIcons::start()?;
    let process_id = icons.process_id;
    let mut session = DesktopSession::new(Some(Box::new(icons)));
    session.enable()?;
    let mut output = std::io::stdout().lock();
    output.write_all(&process_id.to_le_bytes())?;
    output.flush()?;
    let mut input = std::io::stdin().lock();
    let mut command = [0];
    input.read_exact(&mut command)?;
    if command[0] == 1 {
        session.disable()?;
        output.write_all(&[1])?;
        output.flush()?;
        input.read_exact(&mut command)?;
    }
    Ok(())
}

struct ProcessHandle(HANDLE);
impl ProcessHandle {
    fn open(id: u32) -> AppResult<Self> {
        // SAFETY: read-only synchronization access to a reported owned child PID.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, id) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(handle))
    }
    fn wait(&self) -> AppResult<()> {
        wait(self.0)
    }
}
impl Drop for ProcessHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn wait(handle: HANDLE) -> AppResult<()> {
    // SAFETY: borrowed, valid owned process handle; bounded diagnostic wait.
    if unsafe { WaitForSingleObject(handle, 5000) } != WAIT_OBJECT_0 {
        return Err("测试进程未按时退出".into());
    }
    Ok(())
}
struct ProbeParent {
    child: Child,
    guard: Option<ProcessHandle>,
}
impl Drop for ProbeParent {
    fn drop(&mut self) {
        // This object only owns a process spawned below, never an existing app.
        let _ = self.child.kill();
        let _ = wait(self.child.as_raw_handle());
        let _ = self.child.wait();
        if let Some(guard) = &self.guard {
            let _ = guard.wait();
        }
    }
}
struct Restore(bool);
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = SystemIcons.set_visible(self.0);
    }
}

pub(in crate::platform::windows) fn probe() -> AppResult<serde_json::Value> {
    let _instance = Instance::acquire()?;
    let original = SystemIcons.visible()?;
    let restore = Restore(original);
    let mut records = Vec::new();
    for initial in [true, false] {
        for scenario in [
            "normal_exit",
            "terminated_parent",
            "terminated_after_disable",
        ] {
            SystemIcons.set_visible(initial)?;
            let child = Command::new(std::env::current_exe()?)
                .arg("--internal-icon-guard-probe-parent")
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()?;
            let mut parent = ProbeParent { child, guard: None };
            let mut output = parent.child.stdout.take().ok_or("测试输出管道不可用")?;
            let (ready, incoming) = mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let mut bytes = [0; 4];
                let result = output
                    .read_exact(&mut bytes)
                    .map(|()| (u32::from_le_bytes(bytes), output));
                let _ = ready.send(result);
            });
            let (guard_id, mut output) = incoming.recv_timeout(Duration::from_secs(5))??;
            parent.guard = Some(ProcessHandle::open(guard_id)?);
            if SystemIcons.visible()? {
                return Err("测试启用后系统图标未隐藏".into());
            }
            let expected = if scenario == "terminated_after_disable" {
                parent.child.stdin.as_mut().unwrap().write_all(&[1])?;
                let mut reply = [0];
                output.read_exact(&mut reply)?;
                if reply != [1] || SystemIcons.visible()? != initial {
                    return Err("测试停用未恢复原状态".into());
                }
                // Simulate a subsequent visibility choice while disarmed.
                SystemIcons.set_visible(!initial)?;
                !initial
            } else {
                initial
            };
            if scenario == "normal_exit" {
                parent.child.stdin.as_mut().unwrap().write_all(&[0])?;
            } else {
                parent.child.kill()?;
            }
            wait(parent.child.as_raw_handle())?;
            let status = parent.child.wait()?;
            if scenario == "normal_exit" && !status.success() {
                return Err("图标保护正常退出测试失败".into());
            }
            parent.guard.as_ref().unwrap().wait()?;
            let actual = SystemIcons.visible()?;
            if actual != expected {
                return Err("异常退出后的图标状态不匹配".into());
            }
            records.push(serde_json::json!({"scenario":scenario,"initial_visible":initial,"expected_visible":expected,"actual_visible":actual}));
        }
    }
    drop(restore);
    let final_visible = SystemIcons.visible()?;
    if final_visible != original {
        return Err("诊断结束后未恢复进入前状态".into());
    }
    Ok(
        serde_json::json!({"icon_guard":"passed","cases":records,"original_visible":original,"final_visible":final_visible,"explorer_restarted":false,"files_changed":false}),
    )
}

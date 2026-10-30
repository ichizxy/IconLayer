use super::desktop;
use crate::application::{AppResult, ports::DesktopIcons};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub(super) struct SystemIcons;
impl DesktopIcons for SystemIcons {
    fn visible(&self) -> AppResult<bool> {
        let host = desktop::find_host()
            .filter(|h| !h.icons.is_null())
            .ok_or("系统桌面图标窗口暂不可用")?;
        // Inspect this window's style, not ancestor visibility during Win+D.
        Ok(unsafe { GetWindowLongPtrW(host.icons, GWL_STYLE) as u32 & WS_VISIBLE != 0 })
    }
    fn hide(&mut self, _: bool) -> AppResult<()> {
        self.set_visible(false)
    }
    fn restore(&mut self, original: bool) -> AppResult<()> {
        self.set_visible(original)
    }
}
impl SystemIcons {
    pub(super) fn set_visible(&mut self, visible: bool) -> AppResult<()> {
        let host = desktop::find_host()
            .filter(|h| !h.icons.is_null())
            .ok_or("系统桌面图标窗口暂不可用")?;
        unsafe {
            let current = GetWindowLongPtrW(host.icons, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            if current != visible {
                if IsHungAppWindow(host.parent) != 0 {
                    return Err("Explorer 暂无响应，桌面图标状态未更改".into());
                }
                // Complete this transition before another enable/disable can run.
                // ShowWindowAsync only queues a request: a queued hide can otherwise
                // overtake an exit that already observed the original visible style.
                // ShowWindow returns the *previous* state, not a success flag.
                ShowWindow(
                    host.icons,
                    if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
                if (GetWindowLongPtrW(host.icons, GWL_STYLE) as u32 & WS_VISIBLE != 0) != visible {
                    return Err("系统桌面图标状态未成功更改".into());
                }
            }
        }
        Ok(())
    }
}

/// Explicit short native test. Restores the captured state even on a failed
/// assertion; never changes Explorer's persisted icon preference or any file.
pub(super) fn probe() -> AppResult<serde_json::Value> {
    use crate::application::desktop_session::DesktopSession;
    let original = SystemIcons.visible()?;
    for _ in 0..6 {
        let mut session = DesktopSession::new(Some(Box::new(SystemIcons)));
        session.enable()?;
        if SystemIcons.visible()? {
            return Err("启用后系统图标仍可见".into());
        }
        session.toggle_boxes();
        if SystemIcons.visible()? {
            return Err("临时隐藏意外恢复系统图标".into());
        }
        session.disable()?;
        if SystemIcons.visible()? != original {
            return Err("停用未恢复原图标状态".into());
        }
        session.enable()?;
        drop(session);
        if SystemIcons.visible()? != original {
            return Err("退出守卫未恢复原图标状态".into());
        }
    }
    Ok(
        serde_json::json!({"desktop_icon_roundtrip":"passed","cycles":6,"original_visible":original,"final_visible":SystemIcons.visible()?,"explorer_restarted":false}),
    )
}

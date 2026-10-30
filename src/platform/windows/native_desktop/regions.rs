//! MSAA supplies native icon+label bounds without reading/writing Explorer
//! memory. At most one preflight per workspace can remain in an OS call.
use crate::{application::AppResult, domain::layout::Rect};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::{
            Com::IDispatch,
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::{
            AccessibleChildren, AccessibleObjectFromWindow, IAccessible, ROLE_SYSTEM_CHECKBUTTON,
            ROLE_SYSTEM_LISTITEM,
        },
    },
    core::Interface,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::Gdi::ScreenToClient,
    UI::{Controls::LVM_GETITEMCOUNT, HiDpi::*, WindowsAndMessaging::*},
};

#[derive(Clone, Default)]
pub(in crate::platform::windows) struct Reader(Arc<AtomicBool>);
struct Lease(Arc<AtomicBool>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
impl Reader {
    pub fn busy(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn read(&self) -> AppResult<Vec<Rect>> {
        self.read_with(snapshot, std::time::Duration::from_millis(300))
    }
    fn read_with(
        &self,
        provider: impl FnOnce() -> AppResult<Vec<Rect>> + Send + 'static,
        timeout: std::time::Duration,
    ) -> AppResult<Vec<Rect>> {
        if self.0.swap(true, Ordering::AcqRel) {
            return Err("原生桌面仍在响应上次定位检查，请稍后重试".into());
        }
        let lease = Lease(self.0.clone());
        let (send, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("native-desktop-bounds".into())
            .spawn(move || {
                let _lease = lease;
                let result = provider().map_err(|e| e.to_string());
                let _ = send.send(result);
            })?;
        // A slow accessibility provider keeps its apartment/interfaces alive on
        // that one worker, without late callbacks or unbounded thread creation.
        receive
            .recv_timeout(timeout)
            .map_err(|_| "原生桌面响应较慢，已取消本次拖动，请稍后重试")?
            .map_err(Into::into)
    }
}

fn snapshot() -> AppResult<Vec<Rect>> {
    let _sta = super::super::shell::WindowsShell::create()?;
    let host = super::super::desktop::find_host().ok_or("原生桌面暂不可用")?;
    unsafe {
        if GetWindowLongPtrW(host.icons, GWL_STYLE) as u32 & WS_VISIBLE == 0 {
            return Ok(Vec::new());
        }
        // The worker ends after this job; its DPI context is never shared with
        // the UI or Explorer. Accessibility locations use screen coordinates.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(
            HWND(host.icons),
            OBJID_CLIENT as u32,
            &IAccessible::IID,
            &mut raw,
        )?;
        let accessible = IAccessible::from_raw(raw);
        let count = accessible.accChildCount()?;
        if !(0..=32768).contains(&count) {
            return Err("原生桌面项目数量无效".into());
        }
        let mut native_count = 0;
        if SendMessageTimeoutW(
            host.icons,
            LVM_GETITEMCOUNT,
            0,
            0,
            SMTO_ABORTIFHUNG,
            100,
            &mut native_count,
        ) == 0
        {
            return Err(format!(
                "原生桌面项目边界不一致（MSAA {count} / ListView {native_count}），已取消拖动"
            )
            .into());
        }
        let mut children: Vec<_> = (0..count).map(|_| VARIANT::default()).collect();
        let mut obtained = 0;
        AccessibleChildren(&accessible, 0, &mut children, &mut obtained)?;
        if obtained != count {
            return Err("原生桌面可访问项目正在变化".into());
        }
        let mut rectangles = Vec::with_capacity(count as usize);
        let mut roles = std::collections::BTreeMap::<i32, usize>::new();
        for child in children {
            // A ListView can expose a header object as well as simple item IDs.
            // Explorer's checkbox mode exposes items as CHECKBUTTON instead of
            // LISTITEM. Preserve the complete native item bounds in either mode.
            let (target, argument) = if child.Anonymous.Anonymous.vt == VT_I4 {
                (accessible.clone(), child)
            } else {
                (
                    IDispatch::try_from(&child)?.cast::<IAccessible>()?,
                    VARIANT::from(0i32),
                )
            };
            let role = i32::try_from(&target.get_accRole(&argument)?)?;
            *roles.entry(role).or_default() += 1;
            if role != ROLE_SYSTEM_LISTITEM as i32 && role != ROLE_SYSTEM_CHECKBUTTON as i32 {
                continue;
            }
            let (mut x, mut y, mut width, mut height) = (0, 0, 0, 0);
            target.accLocation(&mut x, &mut y, &mut width, &mut height, &argument)?;
            if width <= 0 || height <= 0 {
                return Err("原生图标边界暂不可用，已取消拖动".into());
            }
            rectangles.push(Rect {
                x,
                y,
                width,
                height,
            });
        }
        let mut after = 0;
        if SendMessageTimeoutW(
            host.icons,
            LVM_GETITEMCOUNT,
            0,
            0,
            SMTO_ABORTIFHUNG,
            100,
            &mut after,
        ) == 0
            || after != native_count
            || rectangles.len() != native_count
        {
            return Err(format!("原生边界不一致（图标 {} / 列表 {native_count} → {after}，角色 {roles:?}），已取消拖动", rectangles.len()).into());
        }
        Ok(rectangles)
    }
}

/// Convert physical screen bounds to an owned receiver's exact client space.
pub(in crate::platform::windows) fn local(
    window: windows_sys::Win32::Foundation::HWND,
    rectangles: &[Rect],
) -> AppResult<Vec<Rect>> {
    let previous = unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window)) };
    let result: AppResult<Vec<Rect>> = {
        rectangles
            .iter()
            .map(|rect| {
                let mut origin = POINT {
                    x: rect.x,
                    y: rect.y,
                };
                if unsafe { ScreenToClient(window, &mut origin) } == 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                Ok(Rect {
                    x: origin.x,
                    y: origin.y,
                    ..*rect
                })
            })
            .collect()
    };
    if !previous.is_null() {
        unsafe { SetThreadDpiAwarenessContext(previous) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slow_provider_times_out_without_extra_workers_or_late_ui_callbacks() {
        let reader = Reader::default();
        let (release, wait) = mpsc::channel();
        let (done, finished) = mpsc::channel();
        let instant = std::time::Instant::now();
        assert!(
            reader
                .read_with(
                    move || {
                        wait.recv()?;
                        done.send(())?;
                        Ok(Vec::new())
                    },
                    std::time::Duration::from_millis(20)
                )
                .is_err()
        );
        assert!(instant.elapsed() < std::time::Duration::from_secs(1));
        assert!(
            reader
                .read_with(
                    || panic!("busy reader must not spawn another worker"),
                    std::time::Duration::from_secs(1)
                )
                .is_err()
        );
        release.send(()).unwrap();
        finished
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while reader.0.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(
            reader
                .read_with(|| Ok(Vec::new()), std::time::Duration::from_secs(1))
                .is_ok()
        );
    }
}

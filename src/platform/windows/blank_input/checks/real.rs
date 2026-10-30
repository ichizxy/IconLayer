//! Explicitly requested diagnostic, separate from the default native suite.
use super::*;
use crate::{
    application::{desktop_toggle::Phase, ports::DesktopIcons},
    platform::windows::{desktop, desktop_icons::SystemIcons, native_desktop},
};
pub(in crate::platform::windows) fn run() -> AppResult<serde_json::Value> {
    let controller = Window::new()?;
    let before = native_desktop::appearance()?;
    let original = SystemIcons.visible()?;
    let wallpaper_processes = scope::HiddenScope::prepare().wallpaper_count();
    let mut cases = Vec::new();
    for scenario in [
        "show",
        "disable",
        "host_changed",
        "normal_drop",
        "pending_cancel",
    ] {
        let mut feature = Feature::default();
        feature.bind(controller.0);
        feature.hide(controller.0)?;
        if scenario == "pending_cancel" {
            feature.show()?;
        }
        wait(|| {
            feature.completed(true, controller.0)?;
            Ok(if scenario == "pending_cancel" {
                feature.phase() == Phase::Visible
            } else {
                feature.phase() == Phase::Hidden(original)
            })
        })?;
        if scenario != "pending_cancel" {
            if SystemIcons.visible()? {
                return Err("真实隐藏后系统图标仍可见".into());
            }
            let host = desktop::find_host().ok_or("检查期间桌面宿主失效")?;
            let mut window = null_mut();
            let mut count = 0;
            loop {
                window = unsafe {
                    FindWindowExW(
                        host.parent,
                        window,
                        super::super::super::wide("DesktopOrganizer.HiddenDesktopRestore.v1")
                            .as_ptr(),
                        std::ptr::null(),
                    )
                };
                if window.is_null() {
                    break;
                }
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(window, &mut pid);
                }
                if pid != std::process::id()
                    || unsafe { IsWindowVisible(window) } == 0
                    || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0
                {
                    return Err("真实恢复入口状态不正确".into());
                }
                count += 1;
            }
            if count != desktop::monitors().len() {
                return Err("恢复入口没有覆盖所有屏幕".into());
            }
            match scenario {
                "show" => feature.show()?,
                "disable" => feature.disable()?,
                "host_changed" => feature.host_changed()?,
                "normal_drop" => {}
                _ => unreachable!(),
            }
            if scenario != "normal_drop" {
                wait(|| {
                    feature.completed(false, controller.0)?;
                    Ok(feature.phase() == Phase::Visible)
                })?;
            }
        }
        drop(feature);
        pump();
        if SystemIcons.visible()? != original || native_desktop::appearance()? != before {
            return Err("真实显隐未恢复原桌面属性".into());
        }
        cases.push(scenario);
    }
    Ok(
        serde_json::json!({"native_desktop_toggle":"passed","cases":cases,
        "original_visible":original,"final_visible":SystemIcons.visible()?,
        "appearance_restored_each_case":true,"monitor_restore_surfaces":desktop::monitors().len(),
        "physical_mouse_double_click_tested":false,"files_changed":false,
        "prepared_wallpaper_processes":wallpaper_processes,
        "explorer_or_wallpaper_restarted":false}),
    )
}

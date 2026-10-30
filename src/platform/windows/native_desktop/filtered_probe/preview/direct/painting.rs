//! Native control style investigation. Every mutation targets this process's
//! disposable view, never Explorer; WM_PRINT does not prove DWM transparency.
use super::*;
use windows_sys::Win32::UI::Controls::*;
fn scalar(window: HWND, message: u32) -> u32 {
    unsafe { SendMessageW(window, message, None, None).0 as u32 }
}
pub(super) fn compare(parent: HWND, view: &IFolderView) -> AppResult<serde_json::Value> {
    let shell: IShellView = view.cast()?;
    let list = unsafe {
        FindWindowExW(
            Some(shell.GetWindow()?),
            None,
            windows::core::w!("SysListView32"),
            None,
        )?
    };
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(list, Some(&mut process));
    }
    if process != std::process::id() {
        return Err("样式试验拒绝修改非自有控件".into());
    }
    let real = crate::platform::windows::native_desktop::appearance()?;
    let reference = real["list_style"].as_u64().ok_or("缺少原桌面列表样式")? as u32;
    let original = scalar(list, LVM_GETEXTENDEDLISTVIEWSTYLE);
    let mut output = Vec::new();
    for (label, style, background) in [
        ("original", original, 0xffffffffu32),
        ("native-style-black", reference, 0),
        ("native-style-none", reference, 0xffffffffu32),
        (
            "no-parent-paint",
            original & !LVS_EX_TRANSPARENTBKGND,
            0xffffffffu32,
        ),
        (
            "no-double-buffer",
            reference & !LVS_EX_DOUBLEBUFFER,
            0xffffffffu32,
        ),
        (
            "no-shadow",
            reference & !LVS_EX_TRANSPARENTSHADOWTEXT,
            0xffffffffu32,
        ),
    ] {
        unsafe {
            SendMessageW(
                list,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                Some(WPARAM(u32::MAX as usize)),
                Some(LPARAM(style as isize)),
            );
            SendMessageW(
                list,
                LVM_SETBKCOLOR,
                None,
                Some(LPARAM(background as isize)),
            );
            SendMessageW(
                list,
                LVM_SETTEXTBKCOLOR,
                None,
                Some(LPARAM(background as isize)),
            );
            windows::Win32::Graphics::Gdi::InvalidateRect(Some(list), None, true).ok()?;
            windows::Win32::Graphics::Gdi::UpdateWindow(list).ok()?;
        }
        pump();
        let capture = paint::capture(parent, view, &format!("style-{label}"))?;
        output.push(serde_json::json!({"case":label,"requested_list_style":style,"observed_list_style":scalar(list,LVM_GETEXTENDEDLISTVIEWSTYLE),"background":scalar(list,LVM_GETBKCOLOR),"print_probe":capture}));
    }
    Ok(
        serde_json::json!({"cases":output,"source":"actual read-only Explorer style observation; own native controls only","real_desktop_modified":false,"dwm_wallpaper_verification":"pending"}),
    )
}

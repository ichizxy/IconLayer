//! Disposable DWM hosts; this only configures our own HWND and never captures
//! the desktop. Successful DWM calls are not a visual compatibility result.
use super::*;
use windows_sys::Win32::{
    Graphics::{
        Dwm::*,
        Gdi::{CreateRectRgn, DeleteObject},
    },
    UI::Controls::MARGINS,
};
pub(super) fn configure(window: HWND) -> AppResult<serde_json::Value> {
    let mut process = 0;
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut process));
    }
    if process != std::process::id() {
        return Err("DWM 试验拒绝修改外部窗口".into());
    }
    let region = unsafe { CreateRectRgn(0, 0, -1, -1) };
    if region.is_null() {
        return Err("DWM 区域分配失败".into());
    }
    let mut enabled = 0;
    // SAFETY: owned window/stack structs stay valid; DWM copies the region.
    // The caller destroys this disposable window after the short diagnostic.
    let (composition, extend, blur) = unsafe {
        let composition = DwmIsCompositionEnabled(&mut enabled);
        let extend = DwmExtendFrameIntoClientArea(
            window.0,
            &MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            },
        );
        let blur = DwmEnableBlurBehindWindow(
            window.0,
            &DWM_BLURBEHIND {
                dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                fEnable: 1,
                hRgnBlur: region,
                fTransitionOnMaximized: 0,
            },
        );
        DeleteObject(region);
        (composition, extend, blur)
    };
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    Ok(
        serde_json::json!({"composition_hresult":format!("{composition:#010x}"),"composition_enabled":enabled!=0,"extend_hresult":format!("{extend:#010x}"),"blur_hresult":format!("{blur:#010x}"),"glass_api_succeeded":composition>=0&&extend>=0&&blur>=0&&enabled!=0,"top_level":style&WS_CHILD.0==0,"topmost":ex_style&WS_EX_TOPMOST.0!=0,"input_disabled":style&WS_DISABLED.0!=0,"native_host_only":true,"actual_composited_wallpaper":"not captured or verified"}),
    )
}

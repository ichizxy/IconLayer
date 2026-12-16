use super::*;
use crate::settings::private_session;
use windows::core::w;

#[test]
fn both_caption_attributes_revert_on_contrast_or_partial_failure() {
    let a = Palette::DARK;
    let paper = (DWMWA_CAPTION_COLOR, rgb(a.paper));
    let ink = (DWMWA_TEXT_COLOR, rgb(a.ink));
    let reset_bg = (DWMWA_CAPTION_COLOR, COLORREF(DWMWA_COLOR_DEFAULT));
    let reset_fg = (DWMWA_TEXT_COLOR, COLORREF(DWMWA_COLOR_DEFAULT));
    let calls = |contrast, failing| {
        let mut writes = vec![];
        Palette { contrast, ..a }.caption_with(|attr, value| {
            writes.push((attr, value));
            Some(attr) != failing
        });
        writes
    };
    assert_eq!(calls(false, None), [paper, ink]);
    assert_eq!(calls(true, None), [reset_bg, reset_fg]);
    assert_eq!(
        calls(false, Some(DWMWA_CAPTION_COLOR)),
        [paper, reset_bg, reset_fg]
    );
    assert_eq!(
        calls(false, Some(DWMWA_TEXT_COLOR)),
        [paper, ink, reset_bg, reset_fg]
    );
}

#[test]
fn native_caption_keeps_style_and_window_bounds() -> AppResult<()> {
    private_session(|owner| unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WC_STATIC,
            w!("外观"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            0,
            0,
            320,
            160,
            Some(owner),
            None,
            None,
            None,
        )
        .map_err(error)?;
        let frame = || -> AppResult<_> {
            let mut r = RECT::default();
            GetWindowRect(hwnd, &mut r).map_err(error)?;
            Ok((GetWindowLongW(hwnd, GWL_STYLE), r))
        };
        let before = frame()?;
        for (dark, contrast) in [(true, false), (false, false), (false, true)] {
            Palette::styled(Design::Native, dark, contrast).caption(hwnd);
            assert_eq!(frame()?, before);
        }
        DestroyWindow(hwnd).map_err(error)
    })
}

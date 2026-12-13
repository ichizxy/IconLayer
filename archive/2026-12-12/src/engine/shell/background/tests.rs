use super::*;
use windows::{
    Win32::{
        System::{Com::*, Ole::*, Variant::VARIANT},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::Interface,
};

struct Popup(HMENU);
impl Popup {
    fn new() -> Result<Self> {
        Ok(Self(unsafe { CreatePopupMenu()? }))
    }
}
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

#[test]
fn background_refresh_is_outside_the_shell_offset_range() -> Result<()> {
    let menu = Popup::new()?;
    unsafe { AppendMenuW(menu.0, MF_STRING | MF_GRAYED, 32, w!("Shell disabled"))? };
    let id = install(menu.0, 32, 1, |_| false)?;
    assert!(id > super::super::LAST_COMMAND);
    unsafe {
        assert_eq!(GetMenuItemID(menu.0, 1), id);
        assert_ne!(GetMenuState(menu.0, 32, MF_BYCOMMAND) & MF_GRAYED.0, 0);
        assert_eq!(GetMenuState(menu.0, id, MF_BYCOMMAND), 0);
    }
    Ok(())
}

#[test]
fn existing_shell_refresh_is_reused_without_enabling_it() -> Result<()> {
    let menu = Popup::new()?;
    unsafe {
        AppendMenuW(menu.0, MF_STRING, 34, w!("其他命令"))?;
        AppendMenuW(menu.0, MF_STRING | MF_GRAYED, 35, w!("Localized title"))?;
    }
    let id = install(menu.0, 34, 2, |offset| offset == 1)?;
    assert_eq!(id, 35);
    unsafe {
        assert_eq!(GetMenuItemCount(Some(menu.0)), 2);
        assert_ne!(GetMenuState(menu.0, 35, MF_BYCOMMAND) & MF_GRAYED.0, 0);
    }
    Ok(())
}

#[test]
fn background_refresh_posts_only_to_the_owned_controller() -> Result<()> {
    assert!(request_refresh(HWND::default()).is_err());
    unsafe {
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )?;
        struct Window(HWND);
        impl Drop for Window {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let window = Window(window);
        request_refresh(window.0)?;
        let mut message = MSG::default();
        assert!(
            PeekMessageW(
                &mut message,
                Some(window.0),
                REFRESH_MESSAGE,
                REFRESH_MESSAGE,
                PM_REMOVE
            )
            .as_bool()
        );
        assert_eq!(message.hwnd, window.0);
    }
    Ok(())
}

#[test]
#[ignore = "read-only metadata check against the current Windows Explorer"]
fn inspect_desktop_background_providers_without_invoking_commands() -> Result<()> {
    unsafe { OleInitialize(None)? };
    struct Ole;
    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe {
                OleUninitialize();
            }
        }
    }
    let _ole = Ole;
    let desktop_view = unsafe {
        let open: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let dispatch = open.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut 0, SWFO_NEEDDISPATCH)?;
        let provider: IServiceProvider = dispatch.cast()?;
        let browser: IShellBrowser = provider.QueryService(&SID_STopLevelBrowser)?;
        browser.QueryActiveShellView()?
    };
    let native = crate::desktop::NativeView::connect()?;
    assert_eq!(unsafe { desktop_view.GetWindow()? }, native.handles()?.0);

    let active = unsafe { desktop_view.GetItemObject::<IContextMenu>(SVGIO_BACKGROUND) };
    match active {
        Ok(context) => inspect_popup("explorer_view", &context, false)?,
        Err(error) => println!(
            "explorer_view: GetItemObject failed {:#010x}",
            error.code().0 as u32
        ),
    }
    let namespace = unsafe { SHGetDesktopFolder()?.CreateViewObject(HWND::default())? };
    inspect_popup("desktop_namespace", &namespace, true)?;
    println!("desktop_menu_policy_allowed={}", menu_allowed());
    Ok(())
}

fn inspect_popup(name: &str, context: &IContextMenu, adding_refresh: bool) -> Result<()> {
    let menu = Popup::new()?;
    let first = super::super::FIRST_COMMAND;
    let hr = unsafe {
        context.QueryContextMenu(menu.0, 0, first, super::super::LAST_COMMAND, CMF_NORMAL)
    };
    hr.ok()?;
    let count = hr.0 as u32 & 0xffff;
    let before = unsafe { GetMenuItemCount(Some(menu.0)) };
    let refresh = adding_refresh
        .then(|| install_refresh(menu.0, context, first, count))
        .transpose()?;
    let after = unsafe { GetMenuItemCount(Some(menu.0)) };
    println!("{name}: shell_offset_count={count}, shell_rows={before}, with_refresh={after}");
    for pos in 0..after {
        let mut text = [0u16; 256];
        let (length, id, state) = unsafe {
            (
                GetMenuStringW(menu.0, pos as u32, Some(&mut text), MF_BYPOSITION).max(0) as usize,
                GetMenuItemID(menu.0, pos),
                GetMenuState(menu.0, pos as u32, MF_BYPOSITION),
            )
        };
        println!(
            "  id={id} shell_disabled={} refresh={} text={}",
            state & MFS_DISABLED.0 != 0,
            Some(id) == refresh,
            String::from_utf16_lossy(&text[..length]),
        );
    }
    Ok(())
}
